//! Clone into a fresh private directory. Only the storage layer may publish it.
use super::*;
use git2::{Oid, Tree};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use unicode_normalization::UnicodeNormalization;

#[derive(Default)]
pub struct Progress {
    phase: AtomicU8,
    received: AtomicUsize,
    total: AtomicUsize,
}

const CANCELLED: u8 = 1;
const INSTALLING: u8 = 2;
impl Progress {
    pub fn cancel(&self) -> bool {
        self.phase
            .compare_exchange(0, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    pub fn cancelled(&self) -> bool {
        self.phase.load(Ordering::Acquire) == CANCELLED
    }
    fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "Clonage annulé");
        Ok(())
    }
    pub fn finish(&self) -> Result<()> {
        ensure!(
            self.phase
                .compare_exchange(0, INSTALLING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok(),
            "Clonage annulé"
        );
        Ok(())
    }
    pub fn label(&self) -> String {
        let n = self.received.load(Ordering::Relaxed);
        let total = self.total.load(Ordering::Relaxed);
        if self.cancelled() {
            "Annulation…".into()
        } else if total == 0 {
            "Connexion au dépôt…".into()
        } else if n >= total {
            "Vérification du projet…".into()
        } else {
            format!("Clonage · {n} / {total} objets")
        }
    }
}

fn inspect_tree(
    repo: &Repository,
    tree: &Tree,
    path: &str,
    depth: usize,
    remaining: &mut (usize, usize),
    progress: &Progress,
) -> Result<()> {
    ensure!(
        depth <= 48 && tree.len() <= if depth == 0 { 511 } else { 512 },
        "Dossier trop volumineux"
    );
    let mut names = std::collections::BTreeSet::new();
    for entry in tree {
        progress.check()?;
        ensure!(remaining.0 > 0, "Plus de 30 000 entrées");
        remaining.0 -= 1;
        let name = entry.name()?;
        let key = name.nfd().collect::<String>().to_lowercase();
        let full = if path.is_empty() {
            name.to_owned()
        } else {
            format!("{path}/{name}")
        };
        ensure!(
            name.len() <= 200
                && !name.contains('\\')
                && history::valid_path(&full)
                && !key.eq_ignore_ascii_case(".ds_store")
                && names.insert(key),
            "Chemin incompatible avec le stockage de l’iPhone"
        );
        match entry.filemode() {
            0o040000 => inspect_tree(
                repo,
                &repo.find_tree(entry.id())?,
                &full,
                depth + 1,
                remaining,
                progress,
            )?,
            0o100644 | 0o100755 | 0o120000 => {
                let (size, kind) = repo.odb()?.read_header(entry.id())?;
                ensure!(
                    kind == git2::ObjectType::Blob && size <= remaining.1,
                    "Le projet décompressé dépasse 256 Mio"
                );
                remaining.1 -= size;
                if entry.filemode() == 0o120000 {
                    // A link may only name another tracked ordinary file in this directory.
                    ensure!(size <= 200, "Lien non pris en charge");
                    let blob = repo.find_blob(entry.id())?;
                    let target = std::str::from_utf8(blob.content())?;
                    ensure!(
                        !target.contains('/')
                            && !target.contains('\0')
                            && tree
                                .get_name(target)
                                .is_some_and(|e| matches!(e.filemode(), 0o100644 | 0o100755)),
                        "Lien externe ou indirect dans {full}"
                    );
                }
            }
            _ => anyhow::bail!("Sous-module ou entrée spéciale dans {full}"),
        }
    }
    Ok(())
}

pub fn download(path: &Path, url: &str, auth: &str, progress: &Progress) -> Result<String> {
    http::check(url)?;
    progress.check()?;
    fs::create_dir(path).context("Dossier de clonage déjà utilisé")?;
    let repo = open(path, true)?.context("Initialisation Git impossible")?;
    repo.remote("origin", url)?;
    let result = http::with_remote(&repo, url, auth, |remote| {
        let mut callbacks = git2::RemoteCallbacks::new();
        callbacks.transfer_progress(|p| {
            progress.total.store(p.total_objects(), Ordering::Relaxed);
            progress
                .received
                .store(p.received_objects(), Ordering::Relaxed);
            !progress.cancelled()
                && p.total_objects() <= 100000
                && p.received_bytes() <= 64 * 1024 * 1024
        });
        let mut options = git2::FetchOptions::new();
        options
            .remote_callbacks(callbacks)
            .download_tags(git2::AutotagOption::All)
            .update_fetchhead(false);
        remote
            .fetch(
                &[
                    "+refs/heads/*:refs/remotes/origin/*",
                    "refs/tags/*:refs/tags/*",
                ],
                Some(&mut options),
                None,
            )
            .context(
                "Clonage HTTPS impossible. Vérifiez le réseau, l’URL, les accès et la taille.",
            )?;
        let refs = remote.list()?;
        if refs.is_empty() {
            return Ok(None);
        }
        let default = remote
            .default_branch()
            .context("Branche par défaut introuvable")?;
        let reference = default.as_str()?;
        let branch = reference
            .strip_prefix("refs/heads/")
            .context("Branche distante invalide")?;
        branches::validate(branch)?;
        let id = refs
            .iter()
            .find(|r| r.name() == reference)
            .context("Référence manquante")?
            .oid();
        Ok(Some((branch.to_owned(), id)))
    });
    progress.check()?;
    let Some((branch, id)) = result? else {
        return Ok("main".into());
    };
    checkout(&repo, &branch, id, progress)?;
    drop(repo);
    let reopened = open(path, false)?.context("Dépôt cloné introuvable")?;
    let status = snapshot(&reopened)?;
    ensure!(
        status.head == Some(id) && status.files.is_empty() && status.branch == branch,
        "La copie de travail ne correspond pas au commit distant"
    );
    Ok(branch)
}

fn checkout(repo: &Repository, branch: &str, id: Oid, progress: &Progress) -> Result<()> {
    let tracking = format!("origin/{branch}");
    let target = format!("refs/remotes/{tracking}");
    ensure!(
        repo.find_reference(&target)?.target() == Some(id),
        "Référence Git incohérente"
    );
    let commit = repo.find_commit(id)?;
    let tree = commit.tree()?;
    inspect_tree(
        repo,
        &tree,
        "",
        0,
        &mut (30000, 256 * 1024 * 1024),
        progress,
    )?;
    progress.check()?;
    let mut options = git2::build::CheckoutBuilder::new();
    options.safe().overwrite_ignored(false);
    repo.checkout_tree(tree.as_object(), Some(&mut options))?;
    progress.check()?;
    let mut local = repo.branch(branch, &commit, false)?;
    local.set_upstream(Some(&tracking))?;
    repo.set_head(local.get().name()?)?;
    repo.reference_symbolic("refs/remotes/origin/HEAD", &target, false, "clone")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "run with test_git_sync.py --clone and its disposable TLS fixture"]
    fn clone_over_https_matches_git() -> Result<()> {
        http::register()?;
        let url = std::env::var("ZED_DUO_TEST_GIT")?;
        ensure!(url.starts_with("https://127.0.0.1:"));
        let root = tempfile::tempdir()?;
        let dest = root.path().join("mobile");
        let progress = Progress::default();
        assert_eq!(
            download(&dest, &format!("{url}/mobile.git"), "", &progress)?,
            "release/duo"
        );
        assert!(progress.label().contains("Vérification"));
        progress.finish()?;
        assert!(!progress.cancel());
        let git = |args: &[&str]| -> Result<String> {
            let result = Command::new("/usr/bin/git")
                .current_dir(&dest)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", "/var/empty")
                .output()?;
            ensure!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            Ok(String::from_utf8(result.stdout)?.trim().to_owned())
        };
        assert_eq!(git(&["status", "--porcelain"])?, "");
        assert_eq!(git(&["branch", "--show-current"])?, "release/duo");
        assert_eq!(
            git(&["rev-parse", "--abbrev-ref", "@{upstream}"])?,
            "origin/release/duo"
        );
        assert_eq!(
            git(&["symbolic-ref", "refs/remotes/origin/HEAD"])?,
            "refs/remotes/origin/release/duo"
        );
        assert_eq!(
            git(&["rev-parse", "origin/topic"])?,
            git(&["rev-parse", "v1"])?
        );
        assert_eq!(git(&["rev-list", "--count", "HEAD"])?, "2");
        assert_eq!(
            git(&["remote", "get-url", "origin"])?,
            format!("{url}/mobile.git")
        );
        assert_eq!(
            fs::read(dest.join("README.md"))?,
            "Éditeur 🦀\r\n".as_bytes()
        );
        assert!(git(&["ls-files", "-s", "run"])?.starts_with("100755"));
        let private = root.path().join("private");
        assert!(
            download(
                &root.path().join("denied"),
                &format!("{url}/private.git"),
                "invalid:token",
                &Progress::default()
            )
            .is_err()
        );
        download(
            &private,
            &format!("{url}/private.git"),
            "duo:fixture",
            &Progress::default(),
        )?;
        assert!(!fs::read_to_string(private.join(".git/config"))?.contains("fixture"));
        let empty = root.path().join("empty");
        assert_eq!(
            download(
                &empty,
                &format!("{url}/empty.git"),
                "",
                &Progress::default()
            )?,
            "main"
        );
        let empty = Repository::open(empty)?;
        assert!(empty.references()?.next().is_none());
        assert_eq!(
            empty.find_reference("HEAD")?.symbolic_target()?,
            Some("refs/heads/main")
        );
        assert_eq!(
            empty.head().err().context("HEAD must be unborn")?.code(),
            git2::ErrorCode::UnbornBranch
        );
        assert!(empty.find_remote("origin")?.url()?.ends_with("/empty.git"));
        Ok(())
    }

    #[test]
    fn clone_refuses_collisions_and_links() -> Result<()> {
        let root = tempfile::tempdir()?;
        let repo = Repository::init(root.path())?;
        let mut tree = repo.treebuilder(None)?;
        let id = repo.blob(b"ok")?;
        tree.insert("File", id, 0o100644)?;
        tree.insert("file", id, 0o100644)?;
        let validate = |oid| {
            inspect_tree(
                &repo,
                &repo.find_tree(oid)?,
                "",
                0,
                &mut (100, 10000),
                &Progress::default(),
            )
        };
        assert!(validate(tree.write()?).is_err());
        tree.remove("file")?;
        for path in ["../secret", "/tmp/file", ".git", "link"] {
            tree.insert("link", repo.blob(path.as_bytes())?, 0o120000)?;
            assert!(validate(tree.write()?).is_err());
        }
        tree.insert("link", repo.blob(b"File")?, 0o120000)?;
        validate(tree.write()?)?;
        Ok(())
    }

    #[test]
    fn cancelled_clone_never_publishes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dest = root.path().join("cancelled");
        let progress = Progress::default();
        assert!(progress.cancel());
        assert!(download(&dest, "https://example.invalid/repo.git", "", &progress).is_err());
        assert!(!dest.exists() && progress.finish().is_err());
        fs::create_dir(&dest)?;
        assert!(
            download(
                &dest,
                "https://example.invalid/repo.git",
                "",
                &Progress::default()
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(dest)?.count(), 0);
        Ok(())
    }
}
