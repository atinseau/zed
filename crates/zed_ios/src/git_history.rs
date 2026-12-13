use super::*;
use git2::{Commit, Delta, ObjectType, Oid, Tree};

const PAGE: usize = 24;
const FILES: usize = 48;
const SCAN: usize = 4096;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    pub path: Option<String>,
    pub filter: String,
    pub page: usize,
    pub selected: Option<String>,
    pub parent: usize,
    pub part: usize,
    pub file: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Page {
    pub query: Query,
    pub entries: Vec<Entry>,
    pub more: bool,
    pub limited: bool,
    pub detail: Option<Detail>,
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub subject: String,
    pub author: String,
    pub timestamp: i64,
    pub parents: Vec<String>,
    pub graph: Option<GraphRow>,
}

// In topological order every pending edge ends at a later row. Carry it
// over page boundaries, but never invent ancestry for a filtered path.
#[derive(Serialize, Deserialize)]
pub struct GraphRow {
    pub lane: usize,
    pub incoming: bool,
    pub through: Vec<usize>,
    pub outgoing: Vec<usize>,
}
#[derive(Default)]
struct Lanes(Vec<Option<Oid>>);
impl Lanes {
    fn slot(&mut self, id: Oid) -> usize {
        if let Some(i) = self.0.iter().position(|o| *o == Some(id)) {
            return i;
        }
        if let Some(i) = self.0.iter().position(Option::is_none) {
            self.0[i] = Some(id);
            return i;
        }
        self.0.push(Some(id));
        self.0.len() - 1
    }
    fn visit(&mut self, commit: &Commit) -> Result<GraphRow> {
        let incoming = self.0.contains(&Some(commit.id()));
        let lane = self.slot(commit.id());
        self.0[lane] = None;
        let through = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, id)| id.map(|_| i))
            .collect();
        let mut outgoing = Vec::new();
        for p in 0..commit.parent_count() {
            let id = commit.parent_id(p)?;
            if p == 0 && !self.0.contains(&Some(id)) {
                self.0[lane] = Some(id);
            }
            outgoing.push(self.slot(id));
        }
        Ok(GraphRow {
            lane,
            incoming,
            through,
            outgoing,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Detail {
    pub message: String,
    pub files: Vec<File>,
    pub total: usize,
    pub more: bool,
    pub patch: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub kind: String,
}

pub(super) fn valid_path(path: &str) -> bool {
    path.len() <= 1024
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|c| !matches!(c, "" | "." | "..") && !c.eq_ignore_ascii_case(".git"))
}

fn entry(tree: &Tree, path: &str) -> Result<Option<(Oid, i32)>> {
    match tree.get_path(Path::new(path)) {
        Ok(item) if item.kind() == Some(ObjectType::Blob) => Ok(Some((item.id(), item.filemode()))),
        Ok(_) => Ok(None),
        Err(e) if e.code() == git2::ErrorCode::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn touches(commit: &Commit, path: &str) -> Result<bool> {
    let current = entry(&commit.tree()?, path)?;
    if commit.parent_count() == 0 {
        return Ok(current.is_some());
    }
    for i in 0..commit.parent_count() {
        if entry(&commit.parent(i)?.tree()?, path)? != current {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn clip(text: &[u8], limit: usize) -> String {
    let raw = String::from_utf8_lossy(&text[..text.len().min(limit * 4 + 4)]);
    let mut chars = raw
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
    let mut out: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() || text.len() > limit * 4 + 4 {
        out.push('…');
    }
    out
}

fn describe(commit: &Commit, graph: Option<GraphRow>) -> Result<Entry> {
    let author = commit.author();
    Ok(Entry {
        graph,
        id: commit.id().to_string(),
        subject: clip(commit.summary_bytes().unwrap_or_default(), 160),
        author: clip(author.name_bytes(), 100),
        timestamp: author.when().seconds(),
        parents: (0..commit.parent_count())
            .map(|i| commit.parent_id(i).map(|p| p.to_string()))
            .collect::<Result<_, _>>()?,
    })
}

fn detail(repo: &Repository, commit: &Commit, query: &Query) -> Result<Detail> {
    ensure!(query.parent < commit.parent_count().max(1), "Parent absent");
    let base = if commit.parent_count() == 0 {
        None
    } else {
        Some(commit.parent(query.parent)?.tree()?)
    };
    let tree = commit.tree()?;
    let mut options = git2::DiffOptions::new();
    options.ignore_submodules(true).max_size(LIMIT as i64);
    let diff = repo.diff_tree_to_tree(base.as_ref(), Some(&tree), Some(&mut options))?;
    let total = diff.deltas().len();
    let start = query.part.checked_mul(FILES).context("Page invalide")?;
    ensure!(start < total || start == 0, "Page de fichiers absente");
    let mut files = Vec::new();
    let mut patch = None;
    for delta in diff.deltas().skip(start).take(FILES) {
        let file = if delta.status() == Delta::Deleted {
            delta.old_file()
        } else {
            delta.new_file()
        };
        let path = file
            .path()
            .and_then(Path::to_str)
            .filter(|path| valid_path(path))
            .context("Chemin de révision non pris en charge")?;
        let kind = match delta.status() {
            Delta::Added => "A",
            Delta::Deleted => "D",
            Delta::Typechange => "T",
            _ => "M",
        };
        files.push(File {
            path: path.to_owned(),
            kind: kind.into(),
        });
        if query.file.as_deref() == Some(path) {
            // Only diff the selected delta. Tree-to-tree operations never open a
            // worktree file, even for a historical symlink or a deleted path.
            let mut opts = git2::DiffOptions::new();
            opts.disable_pathspec_match(true)
                .ignore_submodules(true)
                .max_size(LIMIT as i64)
                .pathspec(path);
            let one = repo.diff_tree_to_tree(base.as_ref(), Some(&tree), Some(&mut opts))?;
            ensure!(one.deltas().len() == 1, "Diff de révision ambigu");
            patch = Some(render_patch(&one)?);
        }
    }
    ensure!(
        query.file.is_none() || patch.is_some(),
        "Fichier absent de cette page"
    );
    Ok(Detail {
        message: clip(commit.message_bytes(), 4096),
        files,
        total,
        more: total - start > FILES,
        patch,
    })
}

pub(super) fn browse(repo: &Repository, head: Oid, query: Query) -> Result<Page> {
    if let Some(path) = query.path.as_deref() {
        ensure!(valid_path(path), "Chemin d’historique invalide");
    }
    ensure!(query.page <= SCAN / PAGE, "Page d’historique invalide");
    ensure!(
        query.selected.is_some() || (query.file.is_none() && query.parent == 0 && query.part == 0),
        "Sélection absente"
    );
    ensure!(
        query.filter.len() <= 256 && !query.filter.chars().any(char::is_control),
        "Filtre de commit invalide"
    );
    let needle = query.filter.to_lowercase();
    let terms = needle.split_whitespace().collect::<Vec<_>>();
    let mut walk = repo.revwalk()?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
    walk.push(head)?;
    let mut entries = Vec::new();
    let mut more = false;
    let mut limited = false;
    let mut selected = None;
    let mut skip = query.page * PAGE;
    let mut lanes = Lanes::default();
    for (index, id) in walk.enumerate() {
        if index == SCAN {
            limited = true;
            break;
        }
        let commit = repo.find_commit(id?)?;
        ensure!(
            commit.parent_count() <= 32,
            "Trop de parents dans cette fusion"
        );
        if let Some(path) = &query.path
            && !touches(&commit, path)?
        {
            continue;
        }
        if query.filter.len() == 40 && query.filter.bytes().all(|b| b.is_ascii_hexdigit()) {
            if commit.id().to_string() != needle {
                continue;
            }
        } else if !terms.is_empty() {
            let haystack = format!(
                "{} {} {}",
                commit.id(),
                clip(commit.author().name_bytes(), 100),
                clip(commit.message_bytes(), 4096)
            )
            .to_lowercase();
            if !terms.iter().all(|word| haystack.contains(word)) {
                continue;
            }
        }
        let graph = if query.path.is_none() && terms.is_empty() {
            Some(lanes.visit(&commit)?)
        } else {
            None
        };
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if entries.len() == PAGE {
            more = true;
            break;
        }
        let item = describe(&commit, graph)?;
        // Never resolve an arbitrary client-supplied object id. Only commits
        // reached from this project's checked HEAD and page can be inspected.
        if query.selected.as_ref() == Some(&item.id) {
            selected = Some(detail(repo, &commit, &query)?);
        }
        entries.push(item);
    }
    ensure!(query.page == 0 || !entries.is_empty(), "Page absente");
    ensure!(
        query.selected.is_none() || selected.is_some(),
        "Commit absent de cette page"
    );
    if lanes.0.len() > 6 {
        for item in &mut entries {
            item.graph = None;
        }
    }
    Ok(Page {
        query,
        entries,
        more,
        limited,
        detail: selected,
    })
}
