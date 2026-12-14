use anyhow::{Context, Result, ensure};
use git2::{Repository, Status};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[path = "git_blame.rs"]
pub mod blame;
#[path = "git_branches.rs"]
pub mod branches;
#[cfg(any(target_os = "ios", test))]
#[path = "git_clone.rs"]
pub mod clone;
#[path = "git_comparison.rs"]
pub mod comparison;
#[path = "git_history.rs"]
pub mod history;
#[path = "git_http.rs"]
pub mod http;
#[path = "git_hunks.rs"]
mod hunks;
#[path = "git_index.rs"]
mod index_edit;
#[path = "git_merge.rs"]
pub mod merge;
#[path = "git_stash.rs"]
pub mod stash;
#[path = "git_sync.rs"]
pub mod sync;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Command {
    Status,
    Remotes(sync::Mode),
    AddRemote {
        name: String,
        url: String,
    },
    Transfer(sync::Transfer),
    History(history::Query),
    Stashes(stash::Query),
    Stash { operation: stash::Operation, dirty: Vec<String> },
    Compare(comparison::Query),
    ReviewBranch(comparison::Query),
    CompareAt {
        path: String,
        staged: bool,
    },
    BranchChanges,
    Blame(String),
    BlameCommit(String),
    Init,
    Diff {
        path: String,
        staged: bool,
    },
    Hunk {
        path: String,
        staged: bool,
        token: String,
    },
    StageAll,
    UnstageAll,
    Stage(String),
    Unstage(String),
    Commit(String),
    Resolve {
        path: String,
        digest: String,
    },
    FinishMerge(String),
    Branch(String),
    Branches(branches::Query),
    Switch {
        name: String,
        tip: String,
        dirty: Vec<String>,
    },
    TrackBranch {
        name: String,
        remote: String,
        tip: String,
    },
    RenameBranch {
        name: String,
        tip: String,
        new_name: String,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Request {
    pub command: Command,
    pub revision: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Report {
    pub initialized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<sync::Panel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stashes: Option<stash::Page>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_head: Option<String>,
    pub branch: String,
    pub revision: String,
    pub files: Vec<Change>,
    pub history: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<history::Page>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<comparison::Comparison>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_patch: Option<comparison::BranchPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<blame::Source>,
    #[serde(skip)]
    head: Option<git2::Oid>,
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_target: Option<(String, bool)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<hunks::Review>,
    pub branches: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picker: Option<branches::Page>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub switched_paths: Vec<String>,
    pub author: String,
}

#[derive(Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub staged: bool,
    pub kind: String,
}

const LIMIT: u64 = 2 * 1024 * 1024;

// A paired project must not follow gitfiles, links or alternative object stores outside its root.
fn inspect(path: &Path, depth: usize, remaining: &mut usize, internal: bool) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    ensure!(depth <= 48, "Arborescence Git trop profonde");
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let file = entry.path();
        ensure!(*remaining > 0, "Projet trop volumineux pour Git mobile");
        *remaining -= 1;
        let meta = fs::symlink_metadata(&file)?;
        let metadata = internal
            || entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(".git");
        if !metadata && meta.is_symlink() {
            // A worktree may contain a symlink (e.g. Zed's license). Never descend into it.
            continue;
        }
        ensure!(
            !meta.is_symlink() && (meta.is_dir() || (meta.is_file() && meta.nlink() == 1)),
            "Git mobile refuse les liens et fichiers spéciaux"
        );
        if meta.is_dir() {
            ensure!(
                depth == 0
                    || !entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(".git"),
                "Dépôt imbriqué non pris en charge"
            );
            inspect(&file, depth + 1, remaining, metadata)?;
        }
    }
    Ok(())
}

fn open(root: &Path, init: bool) -> Result<Option<Repository>> {
    ensure!(fs::symlink_metadata(root)?.is_dir(), "Projet inaccessible");
    let metadata = root.join(".git");
    let exists = metadata.try_exists()?;
    if !exists && !init {
        return Ok(None);
    }
    inspect(root, 0, &mut 30000, false)?;
    if init {
        ensure!(!exists, "Le dépôt existe déjà");
        let mut options = git2::RepositoryInitOptions::new();
        options
            .initial_head("main")
            .no_reinit(true)
            .external_template(false);
        return Ok(Some(Repository::init_opts(root, &options)?));
    }
    ensure!(
        metadata.is_dir(),
        "Les worktrees liés ne sont pas pris en charge"
    );
    for special in [
        "commondir",
        "objects/info/alternates",
        "objects/info/http-alternates",
    ] {
        ensure!(
            !metadata.join(special).try_exists()?,
            "Dépôt partagé non pris en charge"
        );
    }
    let repo = Repository::open_ext(
        root,
        git2::RepositoryOpenFlags::NO_SEARCH,
        std::iter::empty::<&Path>(),
    )?;
    ensure!(
        !repo.is_bare()
            && repo.path().canonicalize()? == metadata.canonicalize()?
            && repo
                .workdir()
                .context("Projet Git sans dossier de travail")?
                .canonicalize()?
                == root.canonicalize()?,
        "Le dossier Git ne correspond pas au projet"
    );
    Ok(Some(repo))
}

fn snapshot(repo: &Repository) -> Result<Report> {
    let mut report = Report {
        initialized: true,
        ..Default::default()
    };
    let reference = repo.find_reference("HEAD")?;
    let head = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?),
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
        Err(error) => return Err(error.into()),
    };
    report.branch = reference
        .symbolic_target()?
        .and_then(|s| s.strip_prefix("refs/heads/"))
        .unwrap_or("HEAD détachée")
        .to_owned();
    for branch in repo.branches(Some(git2::BranchType::Local))?.take(64) {
        let (branch, _) = branch?;
        if let Some(name) = branch.name()? {
            report.branches.push(name.to_owned());
        }
    }
    let mut hash = Sha256::new();
    hash.update(report.branch.as_bytes());
    if let Some(commit) = head {
        report.head = Some(commit.id());
        hash.update(commit.id().as_bytes());
        let mut walk = repo.revwalk()?;
        walk.push(commit.id())?;
        for id in walk.take(10) {
            let commit = repo.find_commit(id?)?;
            let summary = commit
                .summary()?
                .unwrap_or("")
                .chars()
                .take(120)
                .collect::<String>();
            report
                .history
                .push(format!("{:.7}  {summary}", commit.id().to_string()));
        }
    }
    let author = signature(repo)?;
    report.author = format!(
        "{} <{}>",
        author.name().unwrap_or_default(),
        author.email().unwrap_or_default()
    );
    let index = repo.index()?;
    ensure!(
        !index.iter().any(|entry| entry.mode == 0o160000),
        "Les sous-modules Git ne sont pas pris en charge."
    );
    hash.update(report.author.as_bytes());
    merge::fingerprint(repo, &index, &mut report, &mut hash)?;
    let mut options = git2::StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .exclude_submodules(false)
        .renames_head_to_index(false)
        .renames_index_to_workdir(false);
    let statuses = repo.statuses(Some(&mut options))?;
    ensure!(statuses.len() <= 512, "Plus de 512 changements Git");
    let root = repo.workdir().context("Dossier Git indisponible")?;
    for entry in statuses.iter() {
        let name = entry.path().context("Chemin Git non UTF-8")?;
        ensure!(
            !name.chars().any(char::is_control)
                && name.len() <= 1024
                && name
                    .split('/')
                    .all(|part| !matches!(part, "" | "." | "..")
                        && !part.eq_ignore_ascii_case(".git")),
            "Chemin Git invalide"
        );
        let status = entry.status();
        if status == Status::WT_NEW && root.join(name).is_symlink() {
            continue;
        }
        let path = Path::new(name);
        hash.update(name.as_bytes());
        hash.update(status.bits().to_be_bytes());
        if status.is_conflicted() {
            for stage in 1..=3 {
                if let Some(item) = index.get_path(path, stage) {
                    hash.update([stage as u8]);
                    hash.update(item.id.as_bytes());
                    hash.update(item.mode.to_be_bytes());
                }
            }
        }
        if let Some(item) = index.get_path(path, 0) {
            hash.update(item.id.as_bytes());
            hash.update(item.mode.to_be_bytes());
        }
        if let Ok(meta) = fs::symlink_metadata(root.join(path)) {
            use std::os::unix::fs::MetadataExt;
            hash.update(meta.ino().to_be_bytes());
            hash.update(meta.len().to_be_bytes());
            hash.update(meta.mtime().to_be_bytes());
            hash.update(meta.mtime_nsec().to_be_bytes());
        }
        for (staged, new, modified, deleted, changed) in [
            (
                true,
                Status::INDEX_NEW,
                Status::INDEX_MODIFIED,
                Status::INDEX_DELETED,
                Status::INDEX_TYPECHANGE,
            ),
            (
                false,
                Status::WT_NEW,
                Status::WT_MODIFIED,
                Status::WT_DELETED,
                Status::WT_TYPECHANGE,
            ),
        ] {
            let kind = if status.is_conflicted() && !staged {
                "!"
            } else if status.contains(new) {
                "A"
            } else if status.contains(deleted) {
                "D"
            } else if status.contains(modified) {
                "M"
            } else if status.contains(changed) {
                "T"
            } else {
                continue;
            };
            report.files.push(Change {
                path: name.to_owned(),
                kind: kind.to_owned(),
                staged,
            });
        }
    }
    report.revision = format!("{:x}", hash.finalize());
    Ok(report)
}

fn signature(repo: &Repository) -> Result<git2::Signature<'static>> {
    match repo.signature() {
        Ok(signature) => Ok(signature),
        Err(_) => Ok(git2::Signature::now("Zed Duo", "duo@localhost")?),
    }
}

fn file_diff<'repo>(
    repo: &'repo Repository,
    path: &str,
    staged: bool,
) -> Result<git2::Diff<'repo>> {
    let mut options = git2::DiffOptions::new();
    options
        .disable_pathspec_match(true)
        .ignore_submodules(true)
        .include_untracked(true)
        .show_untracked_content(true)
        .recurse_untracked_dirs(true)
        .max_size(LIMIT as i64)
        .pathspec(path);
    let diff = if staged {
        let tree = repo.head().and_then(|head| head.peel_to_tree()).ok();
        repo.diff_tree_to_index(tree.as_ref(), None, Some(&mut options))?
    } else {
        repo.diff_index_to_workdir(None, Some(&mut options))?
    };
    Ok(diff)
}

fn patch(repo: &Repository, path: &str, staged: bool) -> Result<String> {
    let diff = file_diff(repo, path, staged)?;
    render_patch(&diff)
}

#[derive(Default)]
struct PatchText {
    text: String,
    lines: usize,
}
impl PatchText {
    fn push(&mut self, line: git2::DiffLine<'_>) {
        if self.lines < 400 && self.text.len() < 60 * 1024 {
            if matches!(line.origin(), '+' | '-' | ' ') {
                self.text.push(line.origin());
            }
            let text = String::from_utf8_lossy(line.content());
            let mut chars = text.chars();
            self.text.extend(chars.by_ref().take(600));
            if chars.next().is_some() {
                self.text.push_str("…\n");
            }
        } else if !self.text.ends_with("… extrait limité\n") {
            self.text.push_str("… extrait limité\n");
        }
        self.lines += 1;
    }
}

fn render_patch(diff: &git2::Diff<'_>) -> Result<String> {
    let mut output = PatchText::default();
    diff.print(git2::DiffFormat::Patch, |_, _, line| {
        output.push(line);
        true
    })?;
    Ok(output.text)
}

fn show_diff(repo: &Repository, report: &mut Report, path: &str, staged: bool) -> Result<()> {
    report.diff_target = Some((path.to_owned(), staged));
    report.review = hunks::review(repo, path, staged)?;
    report.diff = Some(if let Some(review) = &report.review {
        // Older clients consume only the plain-text diff.
        let mut text = format!("--- a/{path}\n+++ b/{path}\n");
        for block in &review.blocks {
            text.push_str(&block.text);
        }
        text
    } else {
        patch(repo, path, staged)?
    });
    Ok(())
}

pub fn execute(root: &Path, request: Request) -> Result<Report> {
    use Command::*;
    let Some(repo) = open(root, matches!(request.command, Init))? else {
        ensure!(matches!(request.command, Status), "Dépôt Git introuvable");
        return Ok(Report::default());
    };
    let mut current = snapshot(&repo)?;
    if matches!(request.command, Status | Init) {
        return Ok(current);
    }
    if let Stashes(query) = request.command {
        current.stashes = Some(stash::browse(&repo, query)?);
        ensure!(serde_json::to_vec(&current)?.len() < LIMIT as usize - 256, "Stash trop volumineux");
        return Ok(current);
    }
    if let Remotes(mode) = request.command {
        current.sync = Some(sync::panel(&repo, &current, mode)?);
        return Ok(current);
    }
    if let ReviewBranch(query) = request.command {
        ensure!(request.revision == current.revision, "Le dépôt a changé. Actualisez Git.");
        let patch = comparison::branch_patch(&repo, &current, &query)?;
        ensure!(snapshot(&repo)?.revision == current.revision, "Le dépôt a changé pendant la lecture.");
        current.branch_patch = Some(patch);
        ensure!(serde_json::to_vec(&current)?.len() < LIMIT as usize - 256, "Revue trop volumineuse");
        return Ok(current);
    }
    let comparison = match &request.command {
        Compare(query) => Some((query.clone(), None)),
        CompareAt { path, staged } => {
            ensure!(request.revision == current.revision, "Le dépôt a changé. Actualisez Git.");
            ensure!(
                current.files.iter().any(|change| {
                    change.path == *path && change.staged == *staged && change.kind != "!"
                }),
                "Fichier absent de cette vue Git"
            );
            let base = if *staged { comparison::Base::Staged } else { comparison::Base::Unstaged };
            Some((comparison::Query { base, ..Default::default() }, Some(path.clone())))
        }
        BranchChanges => {
            if comparison::default_branch(&repo)?.is_none() {
                current.picker = Some(branches::browse(
                    &repo,
                    &current.branch,
                    branches::Query { compare: true, ..Default::default() },
                )?);
                return Ok(current);
            }
            Some((comparison::Query { base: comparison::Base::DefaultBranch, ..Default::default() }, None))
        }
        _ => None,
    };
    if let Some((query, anchor)) = comparison {
        current.comparison = Some(comparison::browse(&repo, &current, query, anchor)?);
        if serde_json::to_vec(&current)?.len() >= LIMIT as usize - 256 {
            if let Some(page) = &mut current.comparison {
                page.neighbors.clear();
            }
            ensure!(
                serde_json::to_vec(&current)?.len() < LIMIT as usize - 256,
                "Comparaison trop volumineuse"
            );
        }
        return Ok(current);
    }
    if let Branches(query) = request.command {
        current.picker = Some(branches::browse(&repo, &current.branch, query)?);
        return Ok(current);
    }
    if let Blame(path) = request.command {
        let head = current.head.context("Aucun commit dans ce dépôt")?;
        current.attribution = Some(blame::read(&repo, head, &path)?);
        ensure!(
            serde_json::to_vec(&current)?.len() < 2 * 1024 * 1024 - 256,
            "Trop de données d’attribution"
        );
        return Ok(current);
    }
    if let BlameCommit(id) = request.command {
        ensure!(
            id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Identifiant de commit invalide"
        );
        let head = current.head.context("Aucun commit dans ce dépôt")?;
        current.log = Some(history::browse(
            &repo,
            head,
            history::Query {
                filter: id.clone(),
                selected: Some(id),
                ..Default::default()
            },
        )?);
        return Ok(current);
    }
    if let History(query) = request.command {
        ensure!(
            request.revision == current.revision
                || (request.revision.is_empty() && query.page == 0 && query.selected.is_none()),
            "Le dépôt a changé. Actualisez Git."
        );
        let head = current.head.context("Aucun commit dans ce dépôt")?;
        current.log = Some(history::browse(&repo, head, query)?);
        ensure!(serde_json::to_vec(&current)?.len() < LIMIT as usize - 256, "Historique trop volumineux");
        return Ok(current);
    }
    ensure!(
        request.revision == current.revision,
        "Le dépôt a changé. Actualisez Git."
    );
    let selected = |path: &str, staged: bool| {
        current
            .files
            .iter()
            .any(|change| change.staged == staged && change.path == path)
    };
    if let Diff { path, staged } = request.command {
        ensure!(selected(&path, staged), "Fichier absent de cette vue Git");
        show_diff(&repo, &mut current, &path, staged)?;
        return Ok(current);
    }
    if let Resolve { path, digest } = request.command {
        merge::resolve(&repo, &current, &path, &digest)?;
        return snapshot(&repo);
    }
    if let FinishMerge(message) = request.command {
        merge::finish(&repo, &current, &message)?;
        return snapshot(&repo);
    }
    ensure!(
        repo.state() == git2::RepositoryState::Clean && !repo.head_detached()?,
        "Terminez l’opération Git sur ordinateur"
    );
    let mut index = repo.index()?;
    ensure!(!index.has_conflicts(), "Conflits à résoudre sur ordinateur");
    match request.command {
        Stash {operation,dirty} => return stash::run(&repo,&current,operation,&dirty),
        AddRemote { name, url } => return sync::add(&repo, &name, &url),
        Transfer(transfer) => return sync::run(&repo, &current, transfer),
        Hunk {
            path,
            staged,
            token,
        } => {
            ensure!(selected(&path, staged), "Fichier absent de cette vue Git");
            hunks::apply(&repo, &current.revision, &path, staged, &token)?;
            let mut updated = snapshot(&repo)?;
            if updated
                .files
                .iter()
                .any(|change| change.path == path && change.staged == staged)
            {
                show_diff(&repo, &mut updated, &path, staged)?;
            }
            return Ok(updated);
        }
        Stage(name) => index_edit::files(&repo, &current, false, Some(&name))?,
        Unstage(name) => index_edit::files(&repo, &current, true, Some(&name))?,
        StageAll => index_edit::files(&repo, &current, false, None)?,
        UnstageAll => index_edit::files(&repo, &current, true, None)?,
        Commit(message) => {
            ensure!(
                !message.trim().is_empty() && message.len() <= 1024,
                "Message requis (1 024 octets maximum)"
            );
            ensure!(current.files.iter().any(|file| file.staged), "Index vide");
            let signature = signature(&repo)?;
            let tree = repo.find_tree(index.write_tree()?)?;
            let parent = if current.history.is_empty() {
                None
            } else {
                Some(repo.head()?.peel_to_commit()?)
            };
            repo.commit(
                Some("HEAD"),
                &signature,
                &signature,
                message.trim(),
                &tree,
                &parent.iter().collect::<Vec<_>>(),
            )?;
        }
        Switch { name, tip, dirty } => {
            let paths = branches::switch(&repo, &current, &name, &tip, &dirty)?;
            let mut fresh = snapshot(&repo)?;
            fresh.switched_paths = paths;
            return Ok(fresh);
        }
        TrackBranch { name, remote, tip } => {
            branches::track(&repo, &name, &remote, &tip)?;
            let mut fresh = snapshot(&repo)?;
            fresh.picker = Some(branches::browse(
                &repo,
                &fresh.branch,
                branches::Query {
                    filter: name,
                    scope: branches::Scope::Local,
                    compare: false,
                    page: 0,
                },
            )?);
            return Ok(fresh);
        }
        RenameBranch {
            name,
            tip,
            new_name,
        } => branches::rename(&repo, &name, &tip, &new_name)?,
        Branch(name) => {
            branches::validate(&name)?;
            ensure!(name.len() <= 128, "Nom de branche invalide");
            let target = repo
                .head()
                .and_then(|head| head.peel_to_commit())
                .context("Créez un premier commit")?;
            let branch = repo.branch(&name, &target, false)?;
            repo.set_head(branch.get().name().context("Nom de branche incorrect")?)?;
        }
        _ => anyhow::bail!("Opération Git inconnue"),
    }
    snapshot(&repo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;
    struct Project(std::path::PathBuf);
    impl Project {
        fn new() -> Result<Self> {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "zed-duo-git-{}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos()
            ));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
        fn run(&self, command: Command, report: &Report) -> Result<Report> {
            execute(
                &self.0,
                Request {
                    command,
                    revision: report.revision.clone(),
                },
            )
        }
    }
    impl Drop for Project {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0) {
                eprintln!("Test cleanup: {error}");
            }
        }
    }
    #[test]
    fn comparison_selection_preserves_identity_and_rejects_stale_pages() -> Result<()> {
        let p = Project::new()?;
        let initial = p.run(Init, &Report::default())?;
        for i in 0..comparison::PAGE + 2 {
            fs::write(p.0.join(format!("{i:02}.txt")), format!("content-{i:02}\n"))?;
        }
        let status = p.run(Status, &initial)?;
        let fetch = |query| p.run(Compare(query), &status)?.comparison.context("no page");
        let list = fetch(Default::default())?;
        assert!(list.neighbors.is_empty() && list.patch.is_none());
        let mut query = list.query;
        query.position = Some(31);
        let mut page = fetch(query.clone())?;
        assert_eq!(page.selected(), Some(31));
        assert!(page.query.position.is_none());
        for i in [30, 0, 31] {
            assert!(page.select_cached(i));
            assert_eq!(page.selected(), Some(i));
            assert!(page.patch.as_deref().is_some_and(|s| s.contains(&format!("content-{i:02}"))));
        }
        assert!(!page.select_cached(32));
        query.page = 1;
        assert!(fetch(query.clone()).is_err());
        query.position = Some(0);
        let mut page = fetch(query.clone())?;
        assert!(page.select_cached(1));
        assert_eq!(page.query.file.as_deref(), Some("33.txt"));
        assert_eq!(page.neighbors.len(), 1);
        let mut invalid = query.clone();
        invalid.file = Some("32.txt".into());
        assert!(fetch(invalid).is_err());
        assert!(fetch(comparison::Query {position: Some(0), ..Default::default()}).is_err());
        fs::write(p.0.join("00.txt"), "changed\n")?;
        assert!(fetch(query).is_err());
        Ok(())
    }

    #[test]
    fn compare_at_pins_side_and_page_of_a_partially_staged_path() -> Result<()> {
        let project = Project::new()?;
        let initial = project.run(Init, &Report::default())?;
        let path = "zz [x] café.rs";
        fs::write(project.0.join(path), "original\n")?;
        let status = project.run(Status, &initial)?;
        let staged = project.run(Stage(path.into()), &status)?;
        let base = project.run(Commit("base".into()), &staged)?;
        for index in 0..comparison::PAGE + 3 {
            fs::write(project.0.join(format!("{index:03}.txt")), "new\n")?;
        }
        fs::write(project.0.join(path), "index\n")?;
        let status = project.run(Status, &base)?;
        let staged = project.run(Stage(path.into()), &status)?;
        fs::write(project.0.join(path), "work\n")?;
        let status = project.run(Status, &staged)?;
        let at = |staged| CompareAt { path: path.into(), staged };
        for (side, page, before, after) in [(true, 0, "original", "index"), (false, 1, "index", "work")] {
            let comparison = project.run(at(side), &status)?.comparison.context("no diff")?;
            assert_eq!(comparison.query.page, page);
            assert_eq!(comparison.query.file.as_deref(), Some(path));
            let patch = comparison.patch.context("no patch")?;
            assert!(patch.contains(&format!("-{before}\n")));
            assert!(patch.contains(&format!("+{after}\n")));
            assert!(comparison.files.iter().any(|file| file.path == path));
            let replay = project.run(Compare(comparison.query), &status)?.comparison.context("no page")?;
            assert_eq!(replay.patch.as_deref(), Some(patch.as_str()));
        }
        assert!(project.run(CompareAt { path: "000.txt".into(), staged: true }, &status).is_err());
        assert!(project.run(CompareAt { path: "../outside".into(), staged: false }, &status).is_err());
        fs::write(project.0.join(path), "later\n")?;
        assert!(project.run(at(true), &status).is_err());
        Ok(())
    }

    #[test]
    fn branch_changes_without_default_opens_the_base_picker() -> Result<()> {
        let project = Project::new()?;
        let initial = project.run(Init, &Report::default())?;
        fs::write(project.0.join("file"), "first")?;
        let status = project.run(Status, &initial)?;
        let staged = project.run(Stage("file".into()), &status)?;
        let base = project.run(Commit("base".into()), &staged)?;
        assert!(project.run(BranchChanges, &base)?.comparison.is_some());
        let repo = Repository::open(&project.0)?;
        repo.find_branch("main", git2::BranchType::Local)?.rename("feature", false)?;
        repo.config()?.set_str("init.defaultBranch", "absent")?;
        let result = project.run(BranchChanges, &base)?;
        assert!(result.picker.is_some_and(|page| page.query.compare));
        assert_eq!(result.branch, "feature");
        Ok(())
    }

    #[test]
    fn switch_preserves_other_staged_work_and_rejects_stale_tip() -> Result<()> {
        let p = Project::new()?;
        let initial = p.run(Init, &Report::default())?;
        fs::write(p.0.join("a"), "A")?;
        fs::write(p.0.join("b"), "B")?;
        let status = p.run(Status, &initial)?;
        let staged = p.run(Stage("a".into()), &status)?;
        let staged = p.run(Stage("b".into()), &staged)?;
        let base = p.run(Commit("base".into()), &staged)?;
        let tip = base.head.unwrap().to_string();
        p.run(Branch("second".into()), &base)?;
        fs::write(p.0.join("a"), "changed")?;
        let staged = p.run(Stage("a".into()), &p.run(Status, &base)?)?;
        let second = p.run(Commit("other".into()), &staged)?;
        fs::write(p.0.join("b"), "staged")?;
        p.run(Stage("b".into()), &p.run(Status, &second)?)?;
        fs::write(p.0.join("b"), "unstaged")?;
        let status = p.run(Status, &second)?;
        let change = |tip| Switch {
            name: "main".into(),
            tip,
            dirty: vec!["b".into()],
        };
        assert!(
            p.run(change(second.head.unwrap().to_string()), &status)
                .is_err()
        );
        let main = p.run(change(tip), &status)?;
        assert_eq!(main.switched_paths, ["a"]);
        assert_eq!(fs::read_to_string(p.0.join("a"))?, "A");
        assert_eq!(fs::read_to_string(p.0.join("b"))?, "unstaged");
        let repo = Repository::open(&p.0)?;
        let id = repo.index()?.get_path(Path::new("b"), 0).unwrap().id;
        assert_eq!(repo.find_blob(id)?.content(), b"staged");
        assert_eq!(main.files.len(), 2);
        Ok(())
    }

    #[test]
    fn branch_names_do_not_escape_or_alias_head() -> Result<()> {
        let p = Project::new()?;
        let root = p.run(Init, &Report::default())?;
        fs::write(p.0.join("a"), "test")?;
        let staged = p.run(Stage("a".into()), &p.run(Status, &root)?)?;
        let saved = p.run(Commit("initial".into()), &staged)?;
        for name in [
            "HEAD",
            "-b",
            "../x",
            "refs/..",
            "bad\0name",
            "duo.lock",
            "foo:bar",
            "test@{1}",
            "a/b/",
        ] {
            assert!(p.run(Branch(name.into()), &saved).is_err(), "{name:?}");
            assert!(
                p.run(
                    Switch {
                        name: name.into(),
                        tip: saved.head.unwrap().to_string(),
                        dirty: vec![]
                    },
                    &saved
                )
                .is_err()
            );
        }
        assert_eq!(p.run(Status, &saved)?.branch, "main");
        Ok(())
    }

    #[test]
    fn blame_maps_committed_rows_over_drafts() -> Result<()> {
        let p = Project::new()?;
        let initial = p.run(Init, &Report::default())?;
        let path = "été [1].rs";
        let target = p.0.join(path);
        let mut current = initial;
        for (msg, text) in [
            ("Origine", "un\r\ndeux\r\ntrois\r\nquatre"),
            ("Nouveau", "un\r\n🦀\r\ntrois\r\nquatre"),
        ] {
            fs::write(&target, text)?;
            current = p.run(
                Commit(msg.into()),
                &p.run(Stage(path.into()), &p.run(Status, &current)?)?,
            )?;
        }
        let source = p.run(Blame(path.into()), &current)?.attribution.unwrap();
        let rows = source.map("avant\nun\n🦀\nmodifié\nquatre")?;
        assert_eq!(
            rows.iter()
                .map(|s| (
                    s.start,
                    s.end,
                    s.original,
                    source.commits[s.commit].summary.as_str()
                ))
                .collect::<Vec<_>>(),
            vec![
                (1, 2, 1, "Origine"),
                (2, 3, 2, "Nouveau"),
                (4, 5, 4, "Origine")
            ]
        );
        assert!(source.map("")?.is_empty());
        assert!(source.map("totalement différent")?.is_empty());
        assert!(source.map(&"a\n".repeat(12001)).is_err());
        assert_eq!(
            source
                .map("un\n🦀\ntrois\nquatre")?
                .iter()
                .map(|h| h.end - h.start)
                .sum::<usize>(),
            4
        );
        let id = source.commits[rows[1].commit].sha.clone();
        let page = p.run(BlameCommit(id.clone()), &current)?.log.unwrap();
        assert_eq!(page.query.selected, Some(id));
        assert_eq!(page.detail.unwrap().files[0].path, path);
        assert!(p.run(BlameCommit("0".repeat(40)), &current).is_err());
        Ok(())
    }

    #[test]
    fn blame_rejects_non_sources() -> Result<()> {
        let p = Project::new()?;
        let initial = p.run(Init, &Report::default())?;
        fs::write(p.0.join("blob"), b"\0abc")?;
        let state = p.run(
            Commit("binary".into()),
            &p.run(Stage("blob".into()), &p.run(Status, &initial)?)?,
        )?;
        for path in [
            "blob",
            "../blob",
            "/blob",
            "./blob",
            "missing",
            ".git/config",
        ] {
            assert!(p.run(Blame(path.to_owned()), &state).is_err());
        }
        Ok(())
    }

    #[test]
    fn history_exact_paths_and_unpublished_changes() -> Result<()> {
        use history::Query;
        let p = Project::new()?;
        let initial = p.run(Init, &Report::default())?;
        let name = "[a]é.rs";
        let target = p.0.join(name);
        fs::write(&target, "avant\n")?;
        let first = p.run(
            Commit("Racine".into()),
            &p.run(Stage(name.into()), &p.run(Status, &initial)?)?,
        )?;
        fs::write(p.0.join("aé.rs"), "autre\n")?;
        let unrelated = p.run(
            Commit("Autre".into()),
            &p.run(Stage("aé.rs".into()), &p.run(Status, &first)?)?,
        )?;
        fs::remove_file(&target)?;
        let deleted = p.run(
            Commit("Suppression\n\nCorps du commit".into()),
            &p.run(Stage(name.into()), &p.run(Status, &unrelated)?)?,
        )?;
        fs::write(&target, "index\n")?;
        p.run(Stage(name.into()), &p.run(Status, &deleted)?)?;
        fs::write(&target, "brouillon\n")?;
        let now = p.run(Status, &deleted)?;
        let index = fs::read(p.0.join(".git/index"))?;
        let q = Query {
            path: Some(name.into()),
            ..Default::default()
        };
        let log = p.run(History(q.clone()), &now)?.log.unwrap();
        assert_eq!(log.entries.len(), 2);
        assert_eq!(log.entries[0].subject, "Suppression");
        assert!(p.run(History(q.clone()), &first).is_err());
        for (i, needle) in [(0, "-avant"), (1, "+avant")] {
            let read = Query {
                selected: Some(log.entries[i].id.clone()),
                file: q.path.clone(),
                ..q.clone()
            };
            let detail = p
                .run(History(read.clone()), &now)?
                .log
                .unwrap()
                .detail
                .unwrap();
            assert!(detail.patch.unwrap().contains(needle));
            if i == 0 {
                assert!(detail.message.contains("Corps du commit"));
            }
            assert!(
                p.run(
                    History(Query {
                        file: Some("aé.rs".into()),
                        ..read
                    }),
                    &now
                )
                .is_err()
            );
        }
        for bad in ["../a", "a//b", ".Git/config", "/etc", "a\0b"] {
            assert!(
                p.run(
                    History(Query {
                        path: Some(bad.into()),
                        ..Default::default()
                    }),
                    &now
                )
                .is_err()
            );
        }
        let hidden = unrelated.head.unwrap().to_string();
        assert!(
            p.run(
                History(Query {
                    selected: Some(hidden),
                    ..q
                }),
                &now
            )
            .is_err()
        );
        assert_eq!(index, fs::read(p.0.join(".git/index"))?);
        assert_eq!(fs::read_to_string(target)?, "brouillon\n");
        Ok(())
    }

    #[test]
    fn graph_locates_named_commits_and_peels_tags_without_resolving_input() -> Result<()> {
        use history::Query;
        let p = Project::new()?;
        p.run(Init, &Report::default())?;
        let repo = Repository::open(&p.0)?;
        let sig = signature(&repo)?;
        let tree = repo.find_tree(repo.treebuilder(None)?.write()?)?;
        let root = repo.commit(Some("HEAD"), &sig, &sig, "first", &tree, &[])?;
        let mut head = root;
        for i in 0..history::PAGE+1 {
            head = repo.commit(Some("HEAD"), &sig, &sig, &format!("c{i}"), &tree, &[&repo.find_commit(head)?])?;
        }
        let first = repo.find_commit(root)?;
        repo.tag("release/1",first.as_object(),&sig,"stable",false)?;
        repo.tag_lightweight("alpha",first.as_object(),false)?;
        let other = repo.commit(None,&sig,&sig,"remote",&tree,&[])?;
        repo.reference("refs/remotes/origin/other",other,false,"branch")?;
        let hidden = repo.commit(None,&sig,&sig,"dangling",&tree,&[])?;
        let status=p.run(Status,&Report::default())?;
        let find = |anchor: String| p.run(History(Query {anchor:Some(anchor),..Default::default()}), &status)?.log.context("page");
        let page = find(root.to_string().to_uppercase())?;
        assert!(page.query.all_refs && page.query.anchor.is_none() && page.query.page == 1);
        let cursor = page.query.cursor.context("cursor")?;
        let entry = page.entries.get(cursor).context("target")?;
        assert_eq!(entry.id,root.to_string());
        assert_eq!(entry.tags, ["alpha","release/1"]);
        let remote=find(other.to_string())?;
        assert_eq!(remote.entries.get(remote.query.cursor.context("cursor")?).context("remote")?.id,other.to_string());
        for bad in ["HEAD~1".into(), "00000000".into(), hidden.to_string(), tree.id().to_string()] {
            assert!(find(bad).is_err());
        }
        assert!(p.run(History(Query {cursor:Some(history::PAGE),..Default::default()}),&status).is_err());
        let partial = p.run(History(Query {page:1,cursor:Some(23),..Default::default()}),&status)?.log.context("last")?;
        assert_eq!(partial.query.cursor,Some(1));
        assert_eq!(repo.head()?.target(),Some(head));
        Ok(())
    }

    #[test]
    fn history_pages_and_merge_parents() -> Result<()> {
        use history::Query;
        let p = Project::new()?;
        p.run(Init, &Report::default())?;
        let repo = Repository::open(&p.0)?;
        let sig = signature(&repo)?;
        let make_tree = |text: &str| -> Result<_> {
            let mut builder = repo.treebuilder(None)?;
            builder.insert("x", repo.blob(text.as_bytes())?, 0o100644)?;
            Ok(repo.find_tree(builder.write()?)?)
        };
        let empty = make_tree("base\n")?;
        let mut id = repo.commit(Some("HEAD"), &sig, &sig, "base", &empty, &[])?;
        for n in 0..24 {
            id = repo.commit(
                Some("HEAD"),
                &sig,
                &sig,
                &format!("commit {n}"),
                &empty,
                &[&repo.find_commit(id)?],
            )?;
        }
        let other = repo.commit(
            None,
            &sig,
            &sig,
            "branche",
            &make_tree("second\n")?,
            &[&repo.find_commit(id)?],
        )?;
        let merged = repo.commit(
            Some("HEAD"),
            &sig,
            &sig,
            "fusion",
            &make_tree("final\n")?,
            &[&repo.find_commit(id)?, &repo.find_commit(other)?],
        )?;
        let hidden = repo.commit(None, &sig, &sig, "isolé", &empty, &[])?;
        let status = p.run(Status, &Report::default())?;
        let log = |query| p.run(History(query), &status).map(|r| r.log.unwrap());
        let first = log(Query::default())?;
        let next = log(Query {
            page: 1,
            ..Default::default()
        })?;
        assert!(first.more && !next.more);
        assert_eq!(first.entries.len() + next.entries.len(), 27);
        assert_eq!(first.entries[0].parents.len(), 2);
        let merge = first.entries[0].graph.as_ref().unwrap();
        assert_eq!(merge.outgoing, vec![0, 1]);
        assert!(!merge.incoming);
        assert!(next.entries[0].graph.as_ref().unwrap().incoming);
        assert!(
            next.entries
                .last()
                .unwrap()
                .graph
                .as_ref()
                .unwrap()
                .outgoing
                .is_empty()
        );
        for (parent, before) in [(0, "-base"), (1, "-second")] {
            let item = log(Query {
                parent,
                selected: Some(merged.to_string()),
                file: Some("x".into()),
                ..Default::default()
            })?;
            let patch = item.detail.unwrap().patch.unwrap();
            assert!(patch.contains(before) && patch.contains("+final"));
        }
        assert!(
            log(Query {
                selected: Some(hidden.to_string()),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            log(Query {
                page: usize::MAX,
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            log(Query {
                parent: 2,
                selected: Some(merged.to_string()),
                ..Default::default()
            })
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn lock_detects_worktree_edits_during_batch() -> Result<()> {
        let project = Project::new()?;
        let path = project.0.join("work");
        fs::write(&path, "original")?;
        let initial = project.run(Init, &Report::default())?;
        let indexed = project.run(StageAll, &initial)?;
        let repo = Repository::open(&project.0)?;
        let index_path = repo.path().join("index");
        let before = fs::read(&index_path)?;
        let failed = index_edit::edit(&repo, &indexed.revision, |pending| {
            pending.remove_path(Path::new("work"))?;
            fs::write(&path, "changed by another editor")?;
            Ok(())
        });
        ensure!(failed.is_err() && !repo.path().join("index.lock").exists());
        ensure!(fs::read(index_path)? == before);
        ensure!(fs::read_to_string(path)? == "changed by another editor");
        Ok(())
    }

    #[test]
    fn exact_path_and_stale_index() -> Result<()> {
        let project = Project::new()?;
        let path = project.0.join("a[1].py");
        fs::write(&path, "value = 1\n")?;
        fs::write(project.0.join("a1.py"), "unrelated\n")?;
        let first = project.run(Init, &Report::default())?;
        let name = String::from("a[1].py");
        let index = project.run(Stage(name.clone()), &first)?;
        let head = project.run(Commit("Base".into()), &index)?;
        fs::write(&path, "value = 2\n")?;
        ensure!(project.run(Stage(name.clone()), &head).is_err());
        let modified = project.run(Status, &head)?;
        let staged = project.run(Stage(name.clone()), &modified)?;
        let patch = project
            .run(
                Diff {
                    path: name.clone(),
                    staged: true,
                },
                &staged,
            )?
            .diff
            .context("diff")?;
        ensure!(patch.contains("+value = 2") && !patch.contains("unrelated"));
        fs::write(&path, "value = 3\n")?;
        ensure!(project.run(Commit("stale".into()), &staged).is_err());
        let fresh = project.run(Status, &staged)?;
        let reset = project.run(Unstage(name.clone()), &fresh)?;
        ensure!(reset.files.iter().all(|change| !change.staged));
        ensure!(fs::read_to_string(&path)? == "value = 3\n");
        fs::remove_file(&path)?;
        let deleted = project.run(Status, &reset)?;
        let staged = project.run(Stage(name.clone()), &deleted)?;
        ensure!(
            staged
                .files
                .iter()
                .any(|change| change.kind == "D" && change.staged)
        );
        let reset = project.run(Unstage(name), &staged)?;
        ensure!(reset.files.iter().all(|change| !change.staged));
        ensure!(!path.exists());
        Ok(())
    }
    #[test]
    fn reject_git_directory_alias_and_redirect() -> Result<()> {
        let project = Project::new()?;
        let other = Project::new()?;
        other.run(Init, &Report::default())?;
        let link = project.0.join(".git");
        std::os::unix::fs::symlink(other.0.join(".git"), &link)?;
        ensure!(project.run(Status, &Report::default()).is_err());
        fs::remove_file(&link)?;
        fs::write(&link, format!("gitdir: {}/.git\n", other.0.display()))?;
        ensure!(project.run(Status, &Report::default()).is_err());
        Ok(())
    }
}
