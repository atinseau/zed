use super::*;
use git2::{BranchType, Oid};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    All,
    Local,
    Remote,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Query {
    pub scope: Scope,
    pub filter: String,
    #[serde(default)]
    pub compare: bool,
    pub page: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Page {
    pub query: Query,
    pub entries: Vec<Item>,
    pub more: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub remote: bool,
    pub tip: String,
    pub subject: String,
    pub upstream: Option<String>,
}

pub(super) fn browse(repo: &Repository, active: &str, query: Query) -> Result<Page> {
    const SIZE: usize = 32;
    ensure!(
        query.filter.len() <= 256 && query.page < 1024,
        "Filtre de branches invalide"
    );
    let terms = query.filter.to_lowercase();
    let mut found = Vec::new();
    let scope = match query.scope {
        Scope::All => None,
        Scope::Local => Some(BranchType::Local),
        Scope::Remote => Some(BranchType::Remote),
    };
    for (i, pair) in repo.branches(scope)?.enumerate() {
        ensure!(i < 32768, "Trop de branches");
        let (branch, kind) = pair?;
        let Some(oid) = branch.get().target() else {
            continue;
        };
        let name = branch.name()?.context("Nom de branche non UTF-8")?;
        let lower = name.to_lowercase();
        if terms.split_whitespace().all(|word| lower.contains(word)) {
            found.push((
                kind == BranchType::Remote,
                name != active,
                lower,
                name.to_owned(),
                oid,
            ));
        }
    }
    found.sort_unstable();
    let skip = query.page * SIZE;
    let more = found.len() > skip + SIZE;
    let mut entries = Vec::new();
    for (remote, _, _, name, id) in found.into_iter().skip(skip).take(SIZE) {
        let commit = repo.find_commit(id)?;
        let upstream = if remote {
            None
        } else {
            repo.find_branch(&name, BranchType::Local)?
                .upstream()
                .ok()
                .and_then(|b| b.name().ok().flatten().map(str::to_owned))
        };
        entries.push(Item {
            name,
            remote,
            tip: id.to_string(),
            subject: history::clip(commit.summary_bytes().unwrap_or_default(), 120),
            upstream,
        });
    }
    Ok(Page {
        query,
        entries,
        more,
    })
}

pub(super) fn validate(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 1024
            && !name.starts_with('-')
            && name != "HEAD"
            && !name.contains('\0')
            && git2::Reference::is_valid_name(&format!("refs/heads/{name}")),
        "Nom de branche invalide"
    );
    Ok(())
}

// Use a remote-tracking ref already fetched by this repository. No transport
// or remote credentials are involved. Switching remains a separate action.
pub(super) fn track(repo: &Repository, name: &str, remote: &str, tip: &str) -> Result<()> {
    validate(name)?;
    validate(remote)?;
    ensure!(
        name.len() <= 128 && name != remote,
        "Choisissez un nom local distinct (128 octets maximum)"
    );
    let full = format!("refs/remotes/{remote}");
    let mut txn = repo.transaction()?;
    txn.lock_ref(&full)?;
    let id = Oid::from_str(tip)?;
    ensure!(
        repo.find_reference(&full)?.target() == Some(id),
        "Référence distante modifiée. Actualisez Git."
    );
    repo.branch_remote_name(&full)
        .context("Distant non configuré pour cette branche")?;
    ensure!(
        !repo.path().join("config.lock").try_exists()?,
        "Configuration Git verrouillée"
    );
    ensure!(
        repo.find_branch(remote, BranchType::Local).is_err(),
        "Une branche locale porte le nom de la référence distante"
    );
    let mut branch = repo.branch(name, &repo.find_commit(id)?, false)?;
    branch
        .set_upstream(Some(remote))
        .context("Branche locale créée, suivi non configuré")?;
    ensure!(
        branch.upstream()?.get().name()? == full,
        "Vérifiez la branche de suivi sur ordinateur"
    );
    Ok(())
}

pub(super) fn rename(repo: &Repository, name: &str, tip: &str, new_name: &str) -> Result<()> {
    validate(name)?;
    validate(new_name)?;
    ensure!(
        name != new_name && new_name.len() <= 128,
        "Choisissez un autre nom (128 octets maximum)"
    );
    let mut branch = repo.find_branch(name, BranchType::Local)?;
    ensure!(
        branch.get().target() == Some(Oid::from_str(tip)?),
        "Branche modifiée. Actualisez Git."
    );
    branch.rename(new_name, false)?;
    Ok(())
}

pub(super) fn switch(
    repo: &Repository,
    current: &Report,
    name: &str,
    tip: &str,
    dirty: &[String],
) -> Result<Vec<String>> {
    validate(name)?;
    let from = current.head.context("Créez un premier commit")?;
    ensure!(name != current.branch, "Branche déjà active");
    let target = format!("refs/heads/{name}");
    let old = format!("refs/heads/{}", current.branch);
    let mut txn = repo.transaction()?;
    for reference in ["HEAD", &old, &target] {
        txn.lock_ref(reference)
            .context("Une opération Git est en cours")?;
    }
    ensure!(
        repo.find_reference("HEAD")?.symbolic_target()? == Some(old.as_str())
            && repo.find_reference(&old)?.target() == Some(from),
        "La branche active a changé. Actualisez Git."
    );
    let id = Oid::from_str(tip)?;
    ensure!(
        repo.find_reference(&target)?.target() == Some(id),
        "Branche modifiée. Actualisez Git."
    );
    ensure!(
        !repo.path().join("index.lock").try_exists()?,
        "Index verrouillé"
    );
    ensure!(
        !repo.path().join("worktrees").try_exists()?,
        "Vérifiez les worktrees liés sur ordinateur"
    );
    checkout(repo, current, dirty, txn, from, id, Some((name, &target)))
}

pub(super) fn fast_forward(
    repo: &Repository,
    current: &Report,
    dirty: &[String],
    id: Oid,
) -> Result<Vec<String>> {
    let from = current.head.context("Créez un premier commit")?;
    let old = format!("refs/heads/{}", current.branch);
    let mut txn = repo.transaction()?;
    txn.lock_ref("HEAD")?;
    txn.lock_ref(&old)?;
    ensure!(
        repo.find_reference("HEAD")?.symbolic_target()? == Some(old.as_str())
            && repo.find_reference(&old)?.target() == Some(from),
        "Branche locale modifiée pendant le transfert"
    );
    if id == from || repo.graph_descendant_of(from, id)? {
        return Ok(Vec::new());
    }
    ensure!(
        repo.graph_descendant_of(id, from)?,
        "Branches divergentes. Fusion ou rebase requis."
    );
    ensure!(
        !repo.path().join("index.lock").try_exists()?
            && !repo.path().join("worktrees").try_exists()?,
        "Index verrouillé ou worktree lié"
    );
    checkout(repo, current, dirty, txn, from, id, None)
}

fn checkout(
    repo: &Repository,
    current: &Report,
    dirty: &[String],
    mut txn: git2::Transaction<'_>,
    from: Oid,
    id: Oid,
    switch: Option<(&str, &str)>,
) -> Result<Vec<String>> {
    let tree = repo.find_commit(id)?.tree()?;
    let base = repo.find_commit(from)?.tree()?;
    let diff = repo.diff_tree_to_tree(Some(&base), Some(&tree), None)?;
    let mut paths = Vec::new();
    let root = repo
        .workdir()
        .context("Projet Git sans dossier de travail")?;
    let mut size = 0;
    for delta in diff.deltas() {
        let new = delta.new_file();
        let path = std::str::from_utf8(new.path_bytes().context("Chemin absent")?)?;
        ensure!(history::valid_path(path), "Chemin Git invalide");
        ensure!(
            matches!(
                new.mode(),
                git2::FileMode::Unreadable | git2::FileMode::Blob | git2::FileMode::BlobExecutable
            ),
            "Lien ou sous-module à extraire sur ordinateur"
        );
        ensure!(
            !dirty.iter().any(|d| d == path),
            "Brouillon ouvert dans {path}. Enregistrez avant de changer de branche."
        );
        ensure!(
            !current.files.iter().any(|f| f.path == path),
            "Modifications locales dans {path}. Validez-les avant de changer de branche."
        );
        let mut disk = root.to_path_buf();
        for part in path.split('/') {
            disk.push(part);
            ensure!(!disk.is_symlink(), "Lien local sur le chemin {path}");
        }
        if delta.status() == git2::Delta::Added {
            ensure!(!disk.try_exists()?, "Le fichier local {path} existe déjà");
        }
        size += path.len();
        ensure!(
            paths.len() < 8192 && size < 512 * 1024,
            "Trop de chemins différents entre les branches"
        );
        paths.push(path.to_owned());
    }
    let signature = signature(repo)?;
    if let Some((name, target)) = switch {
        txn.set_symbolic_target(
            "HEAD",
            &target,
            Some(&signature),
            &format!("checkout: moving from {} to {name}", current.branch),
        )?;
    } else {
        txn.set_target(
            &format!("refs/heads/{}", current.branch),
            id,
            Some(&signature),
            "pull: fast-forward",
        )?;
    }
    if !paths.is_empty() {
        let mut checkout = git2::build::CheckoutBuilder::new();
        checkout.safe().overwrite_ignored(false);
        repo.checkout_tree(tree.as_object(), Some(&mut checkout))
            .context("Changement impossible. Vérifiez les modifications locales.")?;
    }
    txn.commit()
        .context("Impossible de mettre à jour HEAD. Vérifiez le dossier de travail.")?;
    Ok(paths)
}
