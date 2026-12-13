use super::*;
use git2::{Delta, FileMode, Index, IndexTime, Patch};
use std::os::unix::fs::OpenOptionsExt;

#[derive(Serialize, Deserialize)]
pub struct Review {
    pub path: String,
    pub staged: bool,
    pub blocks: Vec<Block>,
}

#[derive(Serialize, Deserialize)]
pub struct Block {
    pub token: String,
    pub text: String,
    pub added: usize,
    pub removed: usize,
    // These bytes are reconstructed from libgit2 on the repository host. Never
    // accept a replacement buffer, line range or patch from the client.
    #[serde(skip)]
    edit: Edit,
}

#[derive(Default)]
struct Edit {
    skip_lines: usize,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl Edit {
    fn apply(&self, base: &[u8]) -> Result<Vec<u8>> {
        let start = if self.skip_lines == 0 {
            0
        } else {
            base.iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .nth(self.skip_lines - 1)
                .map(|(index, _)| index + 1)
                .context("Position du bloc invalide")?
        };
        let end = start + self.before.len();
        ensure!(
            base.get(start..end) == Some(self.before.as_slice()),
            "Le bloc a changé. Actualisez Git."
        );
        let mut bytes = base.to_owned();
        bytes.splice(start..end, self.after.iter().copied());
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "Index limité à 2 Mio par fichier"
        );
        Ok(bytes)
    }
}

pub(super) fn review(repo: &Repository, path: &str, staged: bool) -> Result<Option<Review>> {
    let diff = file_diff(repo, path, staged)?;
    let Some(delta) = diff.get_delta(0) else {
        return Ok(None);
    };
    let regular = |file: git2::DiffFile<'_>| {
        file.path_bytes() == Some(path.as_bytes())
            && matches!(file.mode(), FileMode::Blob | FileMode::BlobExecutable)
    };
    if diff.deltas().len() != 1
        || delta.status() != Delta::Modified
        || !regular(delta.old_file())
        || !regular(delta.new_file())
        || delta.old_file().mode() != delta.new_file().mode()
    {
        return Ok(None);
    }
    let Some(mut patch) = Patch::from_diff(&diff, 0)? else {
        return Ok(None);
    };
    if patch.num_hunks() == 0 || patch.size(true, true, true) > 60 * 1024 {
        return Ok(None);
    }
    let raw = patch.to_buf()?;
    let Ok(text) = std::str::from_utf8(&raw) else {
        return Ok(None);
    };
    if text.lines().count() > 400
        || text.lines().any(|line| line.chars().count() > 600)
        || text.contains('\0')
    {
        return Ok(None);
    }
    let entry = repo
        .index()?
        .get_path(Path::new(path), 0)
        .context("Fichier absent de l’index")?;
    let base = repo.find_blob(entry.id)?;
    if base.size() as u64 > LIMIT || std::str::from_utf8(base.content()).is_err() {
        return Ok(None);
    }

    let mut digest = Sha256::new();
    digest.update([u8::from(staged)]);
    digest.update(path.as_bytes());
    digest.update([0]);
    digest.update(entry.id.as_bytes());
    digest.update(&*raw);
    let mut blocks = Vec::new();
    for index in 0..patch.num_hunks() {
        let (hunk, count) = patch.hunk(index)?;
        let (start, lines) = if staged {
            (hunk.new_start(), hunk.new_lines())
        } else {
            (hunk.old_start(), hunk.old_lines())
        };
        // A zero-length range starts *after* its line. Nonempty ranges use
        // one-based coordinates and include the lines of context.
        let mut edit = Edit {
            skip_lines: if lines == 0 {
                start
            } else {
                start.saturating_sub(1)
            } as usize,
            ..Default::default()
        };
        let mut display = std::str::from_utf8(hunk.header())?.to_owned();
        let mut added = 0;
        let mut removed = 0;
        for offset in 0..count {
            let line = patch.line_in_hunk(index, offset)?;
            let bytes = line.content();
            let origin = line.origin();
            match origin {
                '+' => added += 1,
                '-' => removed += 1,
                ' ' => (),
                // libgit2 reports a separate marker for a missing final LF.
                // The preceding line's content is already byte-exact.
                '<' | '>' | '=' => {
                    display.push_str("\n\\ Pas de saut de ligne final\n");
                    continue;
                }
                _ => return Ok(None),
            }
            display.push(origin);
            display.push_str(std::str::from_utf8(bytes)?);
            if origin == ' ' || origin == if staged { '+' } else { '-' } {
                edit.before.extend_from_slice(bytes);
            }
            if origin == ' ' || origin == if staged { '-' } else { '+' } {
                edit.after.extend_from_slice(bytes);
            }
        }
        let mut hash = digest.clone();
        hash.update((index as u64).to_be_bytes());
        blocks.push(Block {
            token: format!("{:x}", hash.finalize()),
            text: display,
            added,
            removed,
            edit,
        });
    }
    Ok(Some(Review {
        path: path.to_owned(),
        staged,
        blocks,
    }))
}

pub(super) fn apply(
    repo: &Repository,
    revision: &str,
    path: &str,
    staged: bool,
    token: &str,
) -> Result<()> {
    // Take Git's standard lock before reloading the index. A concurrent Git
    // writer must either finish before this check or see an existing lock.
    let index_path = repo.path().join("index");
    let lock = repo.path().join("index.lock");
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&lock)
        .context("Index Git verrouillé ou inaccessible")?;
    let result = (|| -> Result<()> {
        let mut source = fs::File::open(&index_path)?;
        let permissions = source.metadata()?.permissions();
        std::io::copy(&mut source, &mut output)?;
        drop(output);
        let mut index = Index::open(&lock)?;
        let mut live = repo.index()?;
        ensure!(
            live.path() == Some(index_path.as_path()),
            "Index Git non standard"
        );
        live.read(true)?;
        ensure!(
            snapshot(repo)?.revision == revision,
            "Le dépôt a changé. Actualisez Git."
        );
        ensure!(
            repo.state() == git2::RepositoryState::Clean
                && !repo.head_detached()?
                && !index.has_conflicts(),
            "Terminez l’opération Git sur ordinateur"
        );
        let review =
            review(repo, path, staged)?.context("Ce diff ne permet pas l’indexation par bloc")?;
        let block = review
            .blocks
            .iter()
            .find(|block| block.token == token)
            .context("Le bloc a changé. Actualisez Git.")?;
        let mut entry = index
            .get_path(Path::new(path), 0)
            .context("Fichier absent de l’index")?;
        let base = repo.find_blob(entry.id)?;
        let updated = block.edit.apply(base.content())?;
        entry.id = repo.blob(&updated)?;
        entry.file_size = updated.len() as u32;
        // A partial blob must not inherit the worktree stat cache, even when
        // all three versions have the same size and timestamp.
        entry.mtime = IndexTime::new(0, 0);
        entry.ctime = IndexTime::new(0, 0);
        index.add(&entry)?;
        index.write()?;
        fs::set_permissions(&lock, permissions)?;
        fs::File::open(&lock)?.sync_all()?;
        fs::rename(&lock, &index_path)?;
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
