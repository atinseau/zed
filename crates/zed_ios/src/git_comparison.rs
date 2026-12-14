//! Read-only project diffs shared by the device and the paired Mac helper.
use super::*;
use git2::{BranchType, Delta, Oid};

pub const PAGE: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Base {
    #[default]
    Head,
    Staged,
    Unstaged,
    DefaultBranch,
    Branch {
        name: String,
        remote: bool,
        tip: String,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    pub base: Base,
    pub page: usize,
    pub file: Option<String>,
    // One-shot page-relative selection, resolved against a pinned snapshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
    // Pin both the worktree and the reference while paging. A comparison is
    // never a checkout, and never accepts a free-form revision expression.
    pub snapshot: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Comparison {
    pub query: Query,
    pub label: String,
    pub ancestor: Option<String>,
    pub files: Vec<history::File>,
    pub total: usize,
    pub patch: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neighbors: Vec<(usize, String)>,
}

#[cfg(any(test, target_os = "ios"))]
impl Comparison {
    pub fn selected(&self) -> Option<usize> {
        let path = self.query.file.as_ref()?;
        self.files.iter().position(|f| f.path == *path)
    }

    pub fn select_cached(&mut self, index: usize) -> bool {
        let Some(old) = self.selected() else {
            return false;
        };
        if old == index {
            return true;
        }
        let Some((key, text)) = self.neighbors.iter_mut().find(|(i, _)| *i == index) else {
            return false;
        };
        let (Some(patch), Some(file)) = (&mut self.patch, self.files.get(index)) else {
            return false;
        };
        std::mem::swap(text, patch);
        *key = old;
        self.query.file = Some(file.path.clone());
        true
    }
}

pub(super) fn patch_text(diff: &git2::Diff<'_>, index: usize) -> Result<String> {
    // Use the raw delta index. No pathspec can match sibling files.
    let mut output = PatchText::default();
    if let Some(mut item) = git2::Patch::from_diff(diff, index)? {
        item.print(&mut |_, _, line| {
            output.push(line);
            true
        })?;
    }
    Ok(if output.text.is_empty() {
        "Diff binaire, vide ou indisponible".into()
    } else {
        output.text
    })
}

fn branch_tip(repo: &Repository, name: &str, remote: bool) -> Result<Oid> {
    ensure!(
        name.len() <= 1024
            && !name.chars().any(char::is_control)
            && git2::Reference::is_valid_name(&format!("refs/heads/{name}")),
        "Nom de branche incorrect"
    );
    let branch = repo.find_branch(
        name,
        if remote {
            BranchType::Remote
        } else {
            BranchType::Local
        },
    )?;
    branch
        .get()
        .target()
        .context("Référence de branche indirecte")
}

pub(super) fn default_branch(repo: &Repository) -> Result<Option<(String, Oid)>> {
    // Match RealGitRepository::default_branch(true), including fork remotes.
    for remote in ["upstream", "origin"] {
        if let Ok(reference) = repo.find_reference(&format!("refs/remotes/{remote}/HEAD"))
            && let Some(name) = reference
                .symbolic_target()?
                .and_then(|r| r.strip_prefix("refs/remotes/"))
            && let Ok(tip) = branch_tip(repo, name, true)
        {
            return Ok(Some((name.into(), tip)));
        }
    }
    let configured = repo.config()?.get_string("init.defaultBranch").ok();
    for name in configured.as_deref().into_iter().chain(["main", "master"]) {
        if let Ok(tip) = branch_tip(repo, name, false) {
            return Ok(Some((name.into(), tip)));
        }
    }
    Ok(None)
}

fn resolve(
    repo: &Repository,
    head: Option<Oid>,
    base: &Base,
) -> Result<(String, Option<Oid>, Option<Oid>)> {
    let (label, tip) = match base {
        Base::Head => return Ok(("HEAD".into(), head, head)),
        Base::Staged => return Ok(("Index".into(), head, head)),
        Base::Unstaged => return Ok(("Hors index".into(), head, None)),
        Base::DefaultBranch => default_branch(repo)?
            .context("Branche par défaut introuvable. Choisissez une branche dans Comparer.")?,
        Base::Branch { name, remote, tip } => {
            let current = branch_tip(repo, name, *remote)?;
            ensure!(
                current.to_string() == *tip,
                "La branche a changé. Sélectionnez-la à nouveau."
            );
            (name.clone(), current)
        }
    };
    let ancestor = repo
        .merge_base(
            head.context("Créez un premier commit avant de comparer les branches.")?,
            tip,
        )
        .context("Aucun ancêtre commun disponible")?;
    Ok((label, Some(tip), Some(ancestor)))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BranchPatch {
    pub base: String,
    pub text: String,
}

fn fingerprint(current: &Report, label: &str, tip: Option<Oid>) -> String {
    format!(
        "{}:{label}:{}",
        current.revision,
        tip.map(|id| id.to_string()).unwrap_or_default()
    )
}

pub(super) fn branch_patch(
    repo: &Repository,
    current: &Report,
    query: &Query,
) -> Result<BranchPatch> {
    ensure!(
        matches!(query.base, Base::DefaultBranch | Base::Branch { .. }),
        "Choisissez une branche à comparer."
    );
    let (base, tip, ancestor) = resolve(repo, current.head, &query.base)?;
    let expected = fingerprint(current, &base, tip);
    ensure!(
        query.snapshot.as_ref() == Some(&expected),
        "Comparaison périmée. Actualisez le diff."
    );
    ensure!(
        !repo.index()?.has_conflicts(),
        "Résolvez les conflits avant la revue."
    );
    let tree = repo
        .find_commit(ancestor.context("Ancêtre commun introuvable")?)?
        .tree()?;
    // Like git diff --merge-base, omit untracked files. The panel's cached
    // patches are paginated and shorten long lines, so never concatenate them.
    let mut diff = repo.diff_tree_to_workdir_with_index(Some(&tree), None)?;
    diff.find_similar(Some(git2::DiffFindOptions::new().renames(true)))?;
    let mut bytes = Vec::new();
    let mut overflow = false;
    let printed = diff.print(git2::DiffFormat::Patch, |_, _, line| {
        let prefix = matches!(line.origin(), '+' | '-' | ' ');
        if bytes.len() + usize::from(prefix) + line.content().len() > 32 * 1024 {
            overflow = true;
            return false;
        }
        if prefix {
            bytes.push(line.origin() as u8);
        }
        bytes.extend_from_slice(line.content());
        true
    });
    ensure!(
        !overflow,
        "Diff trop volumineux pour l’Agent (32 Kio). Aucun extrait envoyé."
    );
    printed?;
    let text = String::from_utf8(bytes).context("Diff non UTF-8")?;
    ensure!(
        !text.is_empty(),
        "Aucune modification suivie depuis l’ancêtre commun."
    );
    ensure!(
        resolve(repo, current.head, &query.base)? == (base.clone(), tip, ancestor),
        "Branche modifiée pendant la lecture."
    );
    Ok(BranchPatch { base, text })
}

pub(super) fn browse(
    repo: &Repository,
    current: &Report,
    mut query: Query,
    anchor: Option<String>,
) -> Result<Comparison> {
    let (label, tip, ancestor) = resolve(repo, current.head, &query.base)?;
    let fingerprint = fingerprint(current, &label, tip);
    if let Some(expected) = &query.snapshot {
        ensure!(
            expected == &fingerprint,
            "Comparaison périmée. Actualisez le diff."
        );
    } else {
        ensure!(
            query.page == 0 && query.file.is_none() && query.position.is_none(),
            "Comparaison absente"
        );
    }
    query.snapshot = Some(fingerprint);
    let locate = anchor.is_some();
    if locate {
        query.file = anchor;
    }
    let tree = ancestor
        .map(|id| repo.find_commit(id)?.tree())
        .transpose()?;
    let mut options = git2::DiffOptions::new();
    options
        .ignore_submodules(true)
        .include_untracked(true)
        .show_untracked_content(true)
        .recurse_untracked_dirs(true)
        .max_size(LIMIT as i64);
    let diff = match query.base {
        Base::Staged => repo.diff_tree_to_index(tree.as_ref(), None, Some(&mut options))?,
        Base::Unstaged => repo.diff_index_to_workdir(None, Some(&mut options))?,
        _ => repo.diff_tree_to_workdir_with_index(tree.as_ref(), Some(&mut options))?,
    };
    let mut total = 0;
    let start = query.page.checked_mul(PAGE).context("Page invalide")?;
    let mut files = Vec::new();
    let mut indices = Vec::new();
    let mut selected = None;
    for (index, delta) in diff.deltas().enumerate() {
        let file = if delta.status() == Delta::Deleted {
            delta.old_file()
        } else {
            delta.new_file()
        };
        let path = file
            .path()
            .and_then(Path::to_str)
            .filter(|path| history::valid_path(path))
            .context("Chemin de comparaison invalide")?;
        // libgit2 merges tree→index and index→worktree deltas. A staged
        // change undone on disk can survive that merge as a phantom edit.
        // Materialize only potential cancellations to compare the blob IDs.
        if delta.status() == Delta::Modified
            && delta.old_file().mode() == delta.new_file().mode()
            && current
                .files
                .iter()
                .any(|change| !change.staged && change.path == path)
            && let Some(candidate) = git2::Patch::from_diff(&diff, index)?
        {
            let actual = candidate.delta();
            if actual.old_file().id() == actual.new_file().id() {
                continue;
            }
        }
        // Keep one page while locating a selected status entry. The raw delta
        // index counts phantom edits that were filtered above.
        if locate && selected.is_none() && files.len() == PAGE {
            files.clear();
            indices.clear();
            query.page += 1;
        }
        total += 1;
        if total <= start || files.len() >= PAGE {
            continue;
        }
        let kind = match delta.status() {
            Delta::Added | Delta::Untracked => "A",
            Delta::Deleted => "D",
            Delta::Typechange => "T",
            Delta::Conflicted => "!",
            _ => "M",
        };
        files.push(history::File {
            path: path.to_owned(),
            kind: kind.into(),
        });
        indices.push(index);
        if query.file.as_deref() == Some(path) {
            selected = Some(files.len() - 1);
        }
    }
    ensure!(start == 0 || start < total, "Page de comparaison absente");
    if let Some(position) = query.position.take() {
        ensure!(query.file.is_none(), "Sélection ambiguë");
        let file = files
            .get(position)
            .context("Position absente de cette page")?;
        query.file = Some(file.path.clone());
        selected = Some(position);
    }
    ensure!(
        query.file.is_none() || selected.is_some(),
        "Fichier absent de cette page de comparaison"
    );
    let patch = selected
        .map(|i| patch_text(&diff, indices[i]))
        .transpose()?;
    // Grow a contiguous window around the selected file. A large or
    // unreadable neighbor must never block the requested diff.
    let mut neighbors = Vec::new();
    if let Some(i) = selected {
        let mut bytes = 96 * 1024;
        let mut lines = 800;
        let mut left = (0..i).rev();
        let mut right = i + 1..indices.len();
        let mut previous = left.next();
        let mut next = right.next();
        while previous.is_some() || next.is_some() {
            let mut add = |slot: &mut Option<usize>| {
                let j = slot.take()?;
                let text = patch_text(&diff, indices[j]).ok()?;
                let count = text.lines().count();
                if text.len() > bytes || count > lines {
                    return None;
                }
                lines -= count;
                bytes -= text.len();
                neighbors.push((j, text));
                Some(())
            };
            if add(&mut next).is_some() {
                next = right.next();
            }
            if add(&mut previous).is_some() {
                previous = left.next();
            }
        }
    }
    Ok(Comparison {
        query,
        label,
        ancestor: ancestor.map(|id| id.to_string()),
        files,
        total,
        patch,
        neighbors,
    })
}
