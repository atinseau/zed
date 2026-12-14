//! One locked index update per user operation, including multi-file changes.
use super::*;
use git2::Index;
use std::os::unix::fs::OpenOptionsExt;

fn check(repo: &Repository, revision: &str, resolving: bool) -> Result<()> {
    let state = repo.state();
    ensure!(
        !repo.head_detached()?
            && if resolving {
                matches!(
                    state,
                    git2::RepositoryState::Clean | git2::RepositoryState::Merge
                )
            } else {
                state == git2::RepositoryState::Clean && !repo.index()?.has_conflicts()
            },
        "Terminez l’opération Git sur ordinateur"
    );
    ensure!(
        snapshot(repo)?.revision == revision,
        "Le dépôt a changé. Actualisez Git."
    );
    Ok(())
}

pub(super) fn edit(
    repo: &Repository,
    revision: &str,
    update: impl FnOnce(&mut Index) -> Result<()>,
) -> Result<()> {
    publish(repo, revision, false, update)
}

pub(super) fn publish(
    repo: &Repository,
    revision: &str,
    resolving: bool,
    update: impl FnOnce(&mut Index) -> Result<()>,
) -> Result<()> {
    publish_with(repo, revision, resolving, update, || Ok(()))
}

// A stash changes both the worktree and index. Keep the writer lock through
// the last revision check and the guarded worktree publication.
pub(super) fn publish_with(
    repo: &Repository,
    revision: &str,
    resolving: bool,
    update: impl FnOnce(&mut Index) -> Result<()>,
    before_publish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let path = repo.path().join("index");
    let lock = repo.path().join("index.lock");
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&lock)
        .context("Index Git verrouillé ou inaccessible")?;
    let result = (|| -> Result<()> {
        let mut live = repo.index()?;
        ensure!(
            live.path() == Some(path.as_path()),
            "Index Git non standard"
        );
        live.read(true)?;
        check(repo, revision, resolving)?;
        // An unborn repository can lack an index. Let libgit2 create one in a
        // private directory without ever releasing the standard writer lock.
        let temp = tempfile::Builder::new()
            .prefix("duo-")
            .tempdir_in(repo.path())?;
        let scratch = temp.path().join("index");
        let permissions = if path.try_exists()? {
            let permissions = fs::metadata(&path)?.permissions();
            fs::copy(&path, &scratch)?;
            Some(permissions)
        } else {
            None
        };
        let mut pending = Index::open(&scratch)?;
        update(&mut pending)?;
        pending.write()?;
        std::io::copy(&mut fs::File::open(&scratch)?, &mut output)?;
        if let Some(permissions) = permissions {
            output.set_permissions(permissions)?;
        }
        output.sync_all()?;
        // add_path updates the repository's in-memory cache. Use an independent
        // handle to check the original worktree and index before publication.
        let root = repo
            .workdir()
            .context("Projet Git sans dossier de travail")?;
        let fresh = Repository::open_ext(
            root,
            git2::RepositoryOpenFlags::NO_SEARCH,
            std::iter::empty::<&Path>(),
        )?;
        check(&fresh, revision, resolving)?;
        before_publish()?;
        fs::rename(&lock, &path)?;
        Ok(())
    })();
    if result.is_err()
        && let Err(error) = fs::remove_file(&lock)
    {
        eprintln!("Git index lock: {error}");
    }
    result?;
    repo.index()?.read(true)?;
    Ok(())
}

pub(super) fn files(
    repo: &Repository,
    report: &Report,
    staged: bool,
    only: Option<&str>,
) -> Result<()> {
    let targets: Vec<_> = report
        .files
        .iter()
        .filter(|file| file.staged == staged && only.is_none_or(|name| name == file.path))
        .collect();
    ensure!(
        !targets.is_empty(),
        if staged {
            "Aucun fichier à retirer de l’index"
        } else {
            "Aucune modification à indexer"
        }
    );
    edit(repo, &report.revision, |pending| {
        let root = repo.workdir().context("Dossier Git indisponible")?;
        let mut source = if staged {
            let mut original = Index::new()?;
            if let Some(id) = report.head {
                original.read_tree(&repo.find_commit(id)?.tree()?)?;
            }
            original
        } else {
            repo.index()?
        };
        // Apply deletions first, including file-to-directory transitions.
        for change in &targets {
            let path = Path::new(&change.path);
            let remove = if staged {
                source.get_path(path, 0).is_none()
            } else {
                change.kind == "D"
            };
            if remove {
                pending.remove_path(path)?;
            }
        }
        for change in targets {
            let path = Path::new(&change.path);
            if !staged {
                if change.kind == "D" {
                    continue;
                }
                let meta = fs::symlink_metadata(root.join(path))?;
                ensure!(
                    meta.is_file() && meta.len() <= LIMIT,
                    "Fichier non standard ou supérieur à 2 Mio · {}",
                    change.path
                );
                source.add_path(path)?;
            }
            if let Some(entry) = source.get_path(path, 0) {
                ensure!(
                    matches!(entry.mode, 0o100644 | 0o100755 | 0o120000),
                    "Entrée Git non standard"
                );
                pending.add(&entry)?;
            } else {
                ensure!(staged, "Fichier introuvable · {}", change.path);
            }
        }
        Ok(())
    })
}
