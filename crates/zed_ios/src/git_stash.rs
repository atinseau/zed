use super::*;
use git2::{Index, IndexEntry, IndexTime, Oid, Tree};
use std::collections::BTreeSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

const STASH: &str = "refs/stash";
const PAGE: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    Work,
    Index,
    Unstaged,
    Untracked,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    All,
    Tracked,
    Staged,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub index: usize,
    pub id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Operation {
    Save {
        kind: Kind,
        message: String,
    },
    Apply {
        key: Key,
        pop: bool,
        restore_index: bool,
    },
    Drop(Key),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    pub page: usize,
    pub filter: String,
    pub selected: Option<Key>,
    pub scope: Scope,
    pub part: usize,
    pub file: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub key: Key,
    pub message: String,
    pub time: i64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Page {
    pub query: Query,
    pub entries: Vec<Entry>,
    pub more: bool,
    pub files: Vec<history::File>,
    pub total: usize,
    pub untracked: bool,
    pub patch: Option<String>,
    pub notice: String,
}

fn log(repo: &Repository) -> Result<Option<git2::Reflog>> {
    let tip = match repo.refname_to_id(STASH) {
        Ok(id) => id,
        Err(e) if e.code() == git2::ErrorCode::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let log = repo.reflog(STASH)?;
    ensure!(
        log.get(0).is_some_and(|e| e.id_new() == tip),
        "Pile de stash incohérente. Vérifiez le dépôt."
    );
    Ok(Some(log))
}

fn checked(log: &git2::Reflog, key: &Key) -> Result<Oid> {
    let entry = log
        .get(key.index)
        .context("Stash absent. Actualisez la liste.")?;
    ensure!(
        entry.id_new().to_string() == key.id,
        "La pile a changé. Actualisez les stashs."
    );
    Ok(entry.id_new())
}

struct Trees<'repo> {
    base: Tree<'repo>,
    index: Tree<'repo>,
    work: Tree<'repo>,
    extra: Option<Tree<'repo>>,
}

fn trees(repo: &Repository, id: Oid) -> Result<Trees<'_>> {
    let commit = repo.find_commit(id)?;
    ensure!(
        matches!(commit.parent_count(), 2 | 3),
        "Format de stash non reconnu"
    );
    let base = commit.parent(0)?;
    let index = commit.parent(1)?;
    ensure!(
        index.parent_count() == 1 && index.parent_id(0)? == base.id(),
        "Parent d’index invalide"
    );
    Ok(Trees {
        base: base.tree()?,
        index: index.tree()?,
        work: commit.tree()?,
        extra: if commit.parent_count() == 3 {
            Some(commit.parent(2)?.tree()?)
        } else {
            None
        },
    })
}

pub(super) fn browse(repo: &Repository, query: Query) -> Result<Page> {
    ensure!(
        query.filter.len() <= 256 && !query.filter.chars().any(char::is_control),
        "Filtre de stash invalide"
    );
    ensure!(
        query.selected.is_some()
            || (query.file.is_none() && query.part == 0 && query.scope == Scope::Work),
        "Sélection absente"
    );
    let mut page = Page {
        query,
        ..Default::default()
    };
    let q = &page.query;
    let Some(log) = log(repo)? else {
        ensure!(
            q.page == 0 && q.selected.is_none(),
            "Stash absent. Actualisez la liste."
        );
        return Ok(page);
    };
    let needle = q.filter.to_lowercase();
    let mut skip = q.page.checked_mul(PAGE).context("Page invalide")?;
    for (index, entry) in log.iter().enumerate() {
        let message = history::clip(entry.message_bytes().unwrap_or_default(), 512);
        let id = entry.id_new().to_string();
        if !needle.is_empty()
            && !format!("stash@{{{index}}} {id} {message}")
                .to_lowercase()
                .contains(&needle)
        {
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if page.entries.len() == PAGE {
            page.more = true;
            break;
        }
        page.entries.push(Entry {
            key: Key { index, id },
            message,
            time: entry.committer().when().seconds(),
        });
    }
    ensure!(q.page == 0 || !page.entries.is_empty(), "Page absente");
    let Some(key) = &q.selected else {
        return Ok(page);
    };
    let id = checked(&log, key)?;
    ensure!(
        page.entries.iter().any(|e| e.key == *key),
        "Stash absent de cette page"
    );
    let t = trees(repo, id)?;
    page.untracked = t.extra.is_some();
    let (a, b) = match q.scope {
        Scope::Work => (Some(&t.base), &t.work),
        Scope::Index => (Some(&t.base), &t.index),
        Scope::Unstaged => (Some(&t.index), &t.work),
        Scope::Untracked => (None, t.extra.as_ref().context("Aucun fichier non suivi")?),
    };
    let diff = repo.diff_tree_to_tree(a, Some(b), None)?;
    page.total = diff.deltas().len();
    let start = q.part.checked_mul(PAGE).context("Page invalide")?;
    ensure!(start == 0 || start < page.total, "Page de fichiers absente");
    for (i, d) in diff.deltas().enumerate().skip(start).take(PAGE) {
        let file = if d.status() == git2::Delta::Deleted {
            d.old_file()
        } else {
            d.new_file()
        };
        let path = file
            .path()
            .and_then(Path::to_str)
            .filter(|s| history::valid_path(s))
            .context("Chemin de stash invalide")?;
        let kind = match d.status() {
            git2::Delta::Added => "A",
            git2::Delta::Deleted => "D",
            _ => "M",
        };
        page.files.push(history::File {
            path: path.to_owned(),
            kind: kind.into(),
        });
        if q.file.as_deref() == Some(path) {
            page.patch = Some(comparison::patch_text(&diff, i)?);
        }
    }
    ensure!(
        q.file.is_none() || page.patch.is_some(),
        "Fichier absent de ce stash"
    );
    Ok(page)
}

fn remove(mut tx: git2::Transaction<'_>, mut log: git2::Reflog, key: &Key) -> Result<()> {
    checked(&log, key)?;
    log.remove(key.index, true)?;
    let next = log.get(0).map(|e| e.id_new());
    tx.set_reflog(STASH, log)?;
    if let Some(id) = next {
        if key.index == 0 {
            tx.set_target(STASH, id, None, "stash drop")?;
        }
    } else {
        tx.remove(STASH)?;
    }
    tx.commit()?;
    Ok(())
}

fn from_tree(tree: &Tree<'_>) -> Result<Index> {
    let mut result = Index::new()?;
    result.read_tree(tree)?;
    Ok(result)
}

fn put(index: &mut Index, path: &str, entry: Option<IndexEntry>) -> Result<()> {
    if let Some(entry) = entry {
        ensure!(
            matches!(entry.mode, 0o100644 | 0o100755),
            "Lien ou sous-module · {path}"
        );
        index.add(&entry)?;
    } else if index.get_path(Path::new(path), 0).is_some() {
        index.remove_path(Path::new(path))?;
    }
    Ok(())
}

fn validate(root: &Path, path: &str, dirty: &[String]) -> Result<()> {
    ensure!(history::valid_path(path), "Chemin Git invalide");
    ensure!(
        !dirty.iter().any(|p| p == path),
        "Brouillon dans {path}. Enregistrez avant de continuer."
    );
    let mut dest = root.to_path_buf();
    for part in path.split('/') {
        dest.push(part);
        ensure!(!dest.is_symlink(), "Lien local · {path}");
    }
    Ok(())
}

fn disk_entry(repo: &Repository, root: &Path, path: &str) -> Result<Option<IndexEntry>> {
    let dest = root.join(path);
    let meta = match fs::symlink_metadata(&dest) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        meta.is_file() && meta.nlink() == 1 && meta.len() <= LIMIT,
        "Fichier non standard ou supérieur à 2 Mio · {path}"
    );
    let bytes = fs::read(dest)?;
    Ok(Some(IndexEntry {
        id: repo.blob(&bytes)?,
        path: path.as_bytes().to_vec(),
        mode: if meta.mode() & 0o100 != 0 {
            0o100755
        } else {
            0o100644
        },
        file_size: bytes.len() as u32,
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        uid: 0,
        gid: 0,
        flags: 0,
        flags_extended: 0,
    }))
}

fn tree<'a>(repo: &'a Repository, index: &mut Index) -> Result<Tree<'a>> {
    Ok(repo.find_tree(index.write_tree_to(repo)?)?)
}

fn merge(repo: &Repository, base: &Tree<'_>, ours: &Tree<'_>, theirs: &Tree<'_>) -> Result<Index> {
    let mut opts = git2::MergeOptions::new();
    opts.find_renames(false);
    let result = repo.merge_trees(base, ours, theirs, Some(&opts))?;
    ensure!(
        !result.has_conflicts(),
        "Conflit de stash. Fichiers et index conservés."
    );
    Ok(result)
}

fn stamp(index: &Index, path: &str) -> Option<(Oid, u32)> {
    index.get_path(Path::new(path), 0).map(|e| (e.id, e.mode))
}

// Hold the Git index lock until all the corresponding worktree changes are
// visible. Move originals aside on the same volume and never overwrite a file
// that appeared after preflight. Undo earlier writes on an ordinary I/O error.
fn publish(
    repo: &Repository,
    current: &Report,
    paths: &BTreeSet<String>,
    before: &Index,
    after: &Index,
    staged: &Index,
    prepare: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use std::io::Write;
    let root = repo.workdir().context("Projet Git sans dossier")?;
    let temp = tempfile::Builder::new()
        .prefix("duo-stash-")
        .tempdir_in(repo.path())?;
    let mut pending = Vec::new();
    let mut size = 0usize;
    for path in paths {
        let old = stamp(before, path);
        let new = stamp(after, path);
        if old == new {
            continue;
        }
        let output = if let Some((id, mode)) = new {
            ensure!(
                matches!(mode, 0o100644 | 0o100755),
                "Lien ou sous-module · {path}"
            );
            let blob = repo.find_blob(id)?;
            ensure!(
                blob.size() <= LIMIT as usize,
                "Fichier supérieur à 2 Mio · {path}"
            );
            size += blob.size();
            ensure!(size <= 64 * 1024 * 1024, "Plus de 64 Mio à restaurer");
            let mut file = tempfile::NamedTempFile::new_in(temp.path())?;
            file.write_all(blob.content())?;
            let permissions = if old.is_some() {
                fs::symlink_metadata(root.join(path))?.mode() & 0o777
            } else {
                0o600
            };
            let mode = if mode == 0o100755 {
                permissions | 0o100
            } else {
                permissions & !0o111
            };
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))?;
            file.as_file().sync_all()?;
            Some(file)
        } else {
            None
        };
        pending.push((path, old, output));
    }
    let mut backups = Vec::new();
    let mut written = Vec::new();
    let result = index_edit::publish_with(
        repo,
        &current.revision,
        false,
        |index| {
            for path in paths {
                put(index, path, staged.get_path(Path::new(path), 0))?;
            }
            Ok(())
        },
        || {
            prepare()?;
            for (i, (path, old, output)) in pending.into_iter().enumerate() {
                validate(root, path, &[])?;
                let dest = root.join(path);
                if let Some((id, mode)) = old {
                    let backup = temp.path().join(i.to_string());
                    fs::rename(&dest, &backup)?;
                    backups.push((dest.clone(), backup.clone()));
                    let meta = fs::symlink_metadata(&backup)?;
                    ensure!(
                        meta.is_file()
                            && meta.nlink() == 1
                            && (meta.mode() & 0o100) == (mode & 0o100)
                            && git2::Oid::hash_object(git2::ObjectType::Blob, &fs::read(&backup)?)?
                                == id,
                        "Modification concurrente · {path}"
                    );
                }
                if let Some(output) = output {
                    fs::create_dir_all(dest.parent().context("Dossier absent")?)?;
                    let file = output.persist_noclobber(&dest).map_err(|e| e.error)?;
                    written.push((dest, file.metadata()?.ino()));
                }
            }
            Ok(())
        },
    );
    if let Err(error) = result {
        let rollback = (|| -> Result<()> {
            for (file, ino) in written.iter().rev() {
                ensure!(
                    fs::symlink_metadata(file)?.ino() == *ino,
                    "Écriture concurrente"
                );
                fs::remove_file(file)?;
            }
            for (file, backup) in backups.iter().rev() {
                ensure!(
                    !file.try_exists()? && !file.is_symlink(),
                    "Nouvelle version présente"
                );
                fs::rename(backup, file)?;
            }
            Ok(())
        })();
        if let Err(failure) = rollback {
            let folder = temp.keep();
            anyhow::bail!(
                "{error} · Récupération requise dans {} · {failure}",
                folder.display()
            );
        }
        return Err(error);
    }
    Ok(())
}

fn save(
    repo: &Repository,
    current: &Report,
    dirty: &[String],
    kind: Kind,
    message: &str,
) -> Result<Vec<String>> {
    ensure!(
        message.len() <= 1024 && !message.chars().any(char::is_control),
        "Message de stash invalide"
    );
    let head = repo.find_commit(current.head.context("Créez un premier commit")?)?;
    let root = repo.workdir().context("Projet Git sans dossier")?;
    let base = head.tree()?;
    let original = from_tree(&base)?;
    let index = repo.index()?;
    let mut staged = from_tree(&base)?;
    let mut live = from_tree(&base)?;
    let mut tracked = from_tree(&base)?;
    let mut extra = Index::new()?;
    let mut paths = BTreeSet::new();
    for change in &current.files {
        let path = change.path.as_str();
        let name = Path::new(path);
        let existing = original.get_path(name, 0);
        if kind == Kind::Tracked && existing.is_none()
            || kind == Kind::Staged && !change.staged
            || !paths.insert(path.to_owned())
        {
            continue;
        }
        validate(root, path, dirty)?;
        if let Some(e) = &existing {
            ensure!(
                matches!(e.mode, 0o100644 | 0o100755),
                "Lien ou sous-module · {path}"
            );
        }
        let entry = index.get_path(name, 0);
        let untracked = existing.is_none() && entry.is_none();
        let disk = disk_entry(repo, root, path)?;
        ensure!(
            !(existing.is_some() && entry.is_none() && disk.is_some()),
            "Fichier recréé après suppression de l’index · {path}"
        );
        put(&mut staged, path, entry)?;
        put(&mut live, path, disk)?;
        if untracked {
            put(&mut extra, path, live.get_path(name, 0))?;
        } else {
            put(&mut tracked, path, live.get_path(name, 0))?;
        }
    }
    ensure!(!paths.is_empty(), "Aucune modification à mettre de côté");
    let index_tree = tree(repo, &mut staged)?;
    let work_tree = if kind == Kind::Staged {
        repo.find_tree(index_tree.id())?
    } else {
        tree(repo, &mut tracked)?
    };
    // Undo exactly the indexed edits, leaving disjoint worktree hunks in place.
    let remaining = if kind == Kind::Staged {
        merge(repo, &index_tree, &tree(repo, &mut live)?, &base)?
    } else {
        from_tree(&base)?
    };
    let author = signature(repo)?;
    let summary = format!(
        "{}: {:.7} {}",
        current.branch,
        head.id().to_string(),
        head.summary()?.unwrap_or_default()
    );
    let label = if message.trim().is_empty() {
        format!("WIP on {summary}")
    } else {
        format!("On {}: {}", current.branch, message.trim())
    };
    let saved_index = repo.find_commit(repo.commit(
        None,
        &author,
        &author,
        &format!("index on {summary}"),
        &index_tree,
        &[&head],
    )?)?;
    let untracked = if !extra.is_empty() {
        Some(repo.find_commit(repo.commit(
            None,
            &author,
            &author,
            &format!("untracked files on {summary}"),
            &tree(repo, &mut extra)?,
            &[],
        )?)?)
    } else {
        None
    };
    let mut parents = vec![&head, &saved_index];
    if let Some(u) = &untracked {
        parents.push(u);
    }
    let id = repo.commit(None, &author, &author, &label, &work_tree, &parents)?;
    let mut tx = repo.transaction()?;
    tx.lock_ref(STASH)?;
    let mut stack = match log(repo)? {
        Some(log) => log,
        None => {
            let log = repo.reflog(STASH)?;
            ensure!(log.is_empty(), "Journal de stash orphelin");
            log
        }
    };
    stack.append(id, &author, Some(&label))?;
    tx.set_reflog(STASH, stack)?;
    tx.set_target(STASH, id, Some(&author), &label)?;
    // The ref must be durable before removing the first copy from the worktree.
    publish(repo, current, &paths, &live, &remaining, &original, || {
        tx.commit()?;
        Ok(())
    })?;
    Ok(paths.into_iter().collect())
}

fn changes(
    repo: &Repository,
    base: Option<&Tree<'_>>,
    tree: &Tree<'_>,
) -> Result<BTreeSet<String>> {
    let diff = repo.diff_tree_to_tree(base, Some(tree), None)?;
    let mut paths = BTreeSet::new();
    for delta in diff.deltas() {
        let path = delta
            .new_file()
            .path()
            .and_then(Path::to_str)
            .filter(|p| history::valid_path(p))
            .context("Chemin de stash invalide")?;
        ensure!(paths.len() < 512, "Plus de 512 changements Git");
        paths.insert(path.to_owned());
    }
    Ok(paths)
}

fn apply(
    repo: &Repository,
    current: &Report,
    id: Oid,
    dirty: &[String],
    restore_index: bool,
    pop: bool,
) -> Result<Vec<String>> {
    let t = trees(repo, id)?;
    let root = repo.workdir().context("Projet Git sans dossier")?;
    let head = repo
        .find_commit(current.head.context("Créez un premier commit")?)?
        .tree()?;
    let mut paths = changes(repo, Some(&t.base), &t.work)?;
    if restore_index {
        paths.extend(changes(repo, Some(&t.base), &t.index)?);
    } else if pop && t.index.id() != t.base.id() {
        // A stash can contain a unique indexed version even when other
        // changes are present in its worktree. Never pop that version away.
        let indexed = changes(repo, Some(&t.base), &t.index)?;
        let unstaged = changes(repo, Some(&t.index), &t.work)?;
        ensure!(
            indexed.is_disjoint(&unstaged),
            "Version indexée distincte. Activez « Rétablir l’index » ou gardez le stash."
        );
    }
    ensure!(
        restore_index || t.index.id() == t.base.id() || !paths.is_empty(),
        "Le stash contient des changements uniquement dans l’index. Activez sa restauration."
    );
    let mut live = from_tree(&head)?;
    let mut staged = if restore_index {
        merge(repo, &t.base, &head, &t.index)?
    } else {
        from_tree(&head)?
    };
    let mut extra_paths = BTreeSet::new();
    if let Some(extra) = &t.extra {
        extra_paths = changes(repo, None, extra)?;
        ensure!(paths.is_disjoint(&extra_paths), "Chemins de stash ambigus");
    }
    ensure!(
        paths.len() + extra_paths.len() <= 512,
        "Plus de 512 changements Git"
    );
    for path in paths.iter().chain(&extra_paths) {
        validate(root, path, dirty)?;
        let name = Path::new(path);
        ensure!(
            !current.files.iter().any(|f| f.path == *path && f.staged),
            "Modification déjà indexée · {path}"
        );
        let original = live.get_path(name, 0);
        if let Some(entry) = &original {
            ensure!(
                matches!(entry.mode, 0o100644 | 0o100755) && !extra_paths.contains(path),
                "Chemin déjà occupé · {path}"
            );
        } else {
            ensure!(
                !root.join(path).try_exists()?,
                "Fichier local déjà présent · {path}"
            );
        }
        put(&mut live, path, disk_entry(repo, root, path)?)?;
    }
    let mut after = merge(repo, &t.base, &tree(repo, &mut live)?, &t.work)?;
    if !restore_index {
        for path in &paths {
            if staged.get_path(Path::new(path), 0).is_none() {
                put(&mut staged, path, after.get_path(Path::new(path), 0))?;
            }
        }
    }
    if let Some(extra) = &t.extra {
        let untracked = from_tree(extra)?;
        for path in extra_paths {
            put(&mut after, &path, untracked.get_path(Path::new(&path), 0))?;
            paths.insert(path);
        }
    }
    publish(repo, current, &paths, &live, &after, &staged, || Ok(()))?;
    Ok(paths.into_iter().collect())
}

pub(super) fn run(
    repo: &Repository,
    current: &Report,
    operation: Operation,
    dirty: &[String],
) -> Result<Report> {
    ensure!(dirty.len() <= 1024, "Trop de brouillons");
    let (paths, notice) = match operation {
        Operation::Save { kind, message } => (
            save(repo, current, dirty, kind, &message)?,
            "Modifications mises de côté",
        ),
        Operation::Drop(key) => {
            let mut tx = repo.transaction()?;
            tx.lock_ref(STASH)?;
            let stack = log(repo)?.context("Stash absent")?;
            remove(tx, stack, &key)?;
            (Vec::new(), "Stash supprimé")
        }
        Operation::Apply {
            key,
            pop,
            restore_index,
        } => {
            let mut tx = repo.transaction()?;
            tx.lock_ref(STASH)?;
            let stack = log(repo)?.context("Stash absent")?;
            let id = checked(&stack, &key)?;
            let paths = apply(repo, current, id, dirty, restore_index, pop)?;
            if pop {
                remove(tx, stack, &key)
                    .context("Stash appliqué. Vérifiez la pile avant de réessayer.")?;
            }
            (
                paths,
                if pop {
                    "Stash appliqué et retiré"
                } else {
                    "Stash appliqué et conservé"
                },
            )
        }
    };
    let mut report = snapshot(repo)?;
    report.switched_paths = paths;
    let mut page = browse(repo, Query::default())?;
    page.notice = notice.to_owned();
    report.stashes = Some(page);
    Ok(report)
}
