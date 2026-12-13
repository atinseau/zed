//! Only publish an explicitly reviewed resolution. The editor owns worktree
//! edits and saves. No checkout, reset or implicit "add all" on this path.
use super::*;
use git2::RepositoryState;
use std::os::unix::fs::OpenOptionsExt;

pub fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub fn has_markers(text: &str) -> bool {
    text.split(['\n', '\r']).any(|line| {
        let bytes = line.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        if !matches!(first, b'<' | b'>' | b'|' | b'=') {
            return false;
        }
        let width = bytes.iter().take_while(|&&b| b == first).count();
        width >= 7 && bytes.get(width).is_none_or(u8::is_ascii_whitespace)
    })
}

pub(super) fn fingerprint(
    repo: &Repository,
    index: &git2::Index,
    report: &mut Report,
    hash: &mut Sha256,
) -> Result<()> {
    if repo.state() != RepositoryState::Merge && !index.has_conflicts() {
        return Ok(());
    }
    hash.update(b"duo-conflict-v1");
    // Include the complete index, even paths with no worktree diff and the
    // stages of other conflicts. A hunk staged elsewhere invalidates review.
    for entry in index.iter() {
        hash.update(entry.mode.to_be_bytes());
        hash.update(entry.flags.to_be_bytes());
        hash.update(entry.id.as_bytes());
        hash.update((entry.path.len() as u64).to_be_bytes());
        hash.update(&entry.path);
    }
    if repo.state() == RepositoryState::Merge {
        let file = repo.path().join("MERGE_HEAD");
        ensure!(
            fs::metadata(&file)?.len() <= 4096,
            "Fusion complexe à terminer sur ordinateur"
        );
        let value = fs::read_to_string(file)?;
        hash.update(value.as_bytes());
        let id = value.trim();
        if id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            report.merge_head = Some(id.to_owned());
        }
    }
    Ok(())
}

pub(super) fn resolve(
    repo: &Repository,
    report: &Report,
    name: &str,
    expected: &str,
) -> Result<()> {
    ensure!(
        report
            .files
            .iter()
            .any(|entry| entry.path == name && entry.kind == "!"),
        "Ce fichier n’est plus en conflit"
    );
    let path = Path::new(name);
    let absolute = repo
        .workdir()
        .context("Projet Git sans dossier")?
        .join(path);
    index_edit::publish(repo, &report.revision, true, |pending| {
        for stage in 1..=3 {
            if let Some(item) = pending.get_path(path, stage) {
                ensure!(
                    matches!(item.mode, 0o100644 | 0o100755),
                    "Résolution réservée aux fichiers ordinaires"
                );
            }
        }
        let verify = || -> Result<()> {
            let info = fs::symlink_metadata(&absolute)?;
            ensure!(
                info.is_file() && info.len() <= LIMIT,
                "Fichier absent ou supérieur à 2 Mio"
            );
            let text = fs::read_to_string(&absolute)?;
            ensure!(
                !text.contains('\0') && digest(&text) == expected,
                "Fichier modifié. Rouvrez la version enregistrée."
            );
            ensure!(!has_markers(&text), "Des marqueurs de conflit subsistent");
            Ok(())
        };
        verify()?;
        // Use the repository's normal clean filters and executable mode.
        let mut source = repo.index()?;
        source.add_path(path)?;
        let entry = source
            .get_path(path, 0)
            .context("Fichier à indexer introuvable")?;
        ensure!(
            matches!(entry.mode, 0o100644 | 0o100755),
            "Type de fichier modifié"
        );
        verify()?;
        pending.remove_path(path)?;
        pending.add(&entry)?;
        ensure!(
            (1..=3).all(|stage| pending.get_path(path, stage).is_none()),
            "Conflit encore présent dans l’index"
        );
        Ok(())
    })
}

pub(super) fn finish(repo: &Repository, report: &Report, message: &str) -> Result<()> {
    ensure!(
        !message.trim().is_empty() && message.len() <= 1024,
        "Message requis (1 024 octets maximum)"
    );
    let other = report
        .merge_head
        .as_ref()
        .context("Une fusion à deux parents est requise")?;
    let lock = repo.path().join("index.lock");
    let guard = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&lock)
        .context("Index Git verrouillé ou inaccessible")?;
    let result = (|| -> Result<()> {
        let mut index = repo.index()?;
        index.read(true)?;
        ensure!(
            !repo.head_detached()?
                && repo.state() == RepositoryState::Merge
                && !index.has_conflicts(),
            "Résolvez tous les conflits avant le commit"
        );
        for name in [
            "MERGE_AUTOSTASH",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
        ] {
            ensure!(
                !repo.path().join(name).try_exists()?,
                "Opération composée à terminer sur ordinateur"
            );
        }
        // Git's ort strategy records the pre-resolution tree. Some versions
        // of libgit2 leave this pseudoref behind after cleanup_state.
        let auto_merge = match repo.find_reference("AUTO_MERGE") {
            Ok(reference) => {
                let tree = reference.target().context("AUTO_MERGE indirect")?;
                repo.find_tree(tree)
                    .context("Arbre AUTO_MERGE introuvable")?;
                Some(reference)
            }
            Err(error) if error.code() == git2::ErrorCode::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let first = repo.find_commit(report.head.context("Branche sans commit")?)?;
        let second = repo.find_commit(git2::Oid::from_str(other)?)?;
        ensure!(first.id() != second.id(), "Parents identiques");
        let tree = repo.find_tree(index.write_tree()?)?;
        let author = signature(repo)?;
        ensure!(
            snapshot(repo)?.revision == report.revision,
            "Le dépôt a changé. Actualisez Git."
        );
        repo.commit(
            Some("HEAD"),
            &author,
            &author,
            message.trim(),
            &tree,
            &[&first, &second],
        )?;
        repo.cleanup_state()
            .context("Commit créé. Terminez le nettoyage Git sur ordinateur.")?;
        // Delete through the captured direct reference so a concurrent
        // replacement cannot be removed as part of this merge.
        if let Some(mut reference) = auto_merge
            && let Err(error) = reference.delete()
            && error.code() != git2::ErrorCode::NotFound
        {
            return Err(error).context("Commit créé. Vérifiez AUTO_MERGE sur ordinateur.");
        }
        Ok(())
    })();
    drop(guard);
    fs::remove_file(lock)?;
    result
}
