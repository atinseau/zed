use super::*;
use git2::{BlameOptions, Oid};

const MAX_ROWS: usize = 12000;
const MAX_BYTES: usize = 512 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Source {
    pub path: String,
    pub head: String,
    // These are fingerprints of committed lines. Matching the working copy
    // and unsaved content never requires a draft to leave the editor.
    lines: Vec<String>,
    spans: Vec<Span>,
    pub commits: Vec<Commit>,
}

#[derive(Serialize, Deserialize)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    pub time: i64,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub original: usize,
    pub commit: usize,
    pub file: String,
    pub boundary: bool,
}

fn fingerprints(text: &str) -> Result<Vec<String>> {
    ensure!(
        text.len() <= MAX_BYTES && !text.contains('\0'),
        "Attribution limitée aux fichiers texte de 512 Kio"
    );
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        ensure!(
            lines.len() < MAX_ROWS,
            "Attribution limitée à 12 000 lignes"
        );
        let mut hash = Sha256::new();
        if let Some(prefix) = line.strip_suffix("\r\n") {
            hash.update(prefix.as_bytes());
            hash.update(b"\n");
        } else {
            hash.update(line.as_bytes());
        }
        let digest = hash.finalize();
        lines.push(format!(
            "{:032x}",
            u128::from_be_bytes(digest[..16].try_into()?)
        ));
    }
    Ok(lines)
}

pub(super) fn read(repo: &Repository, head: Oid, path: &str) -> Result<Source> {
    ensure!(history::valid_path(path), "Chemin d’attribution invalide");
    let tree = repo.find_commit(head)?.tree()?;
    let item = tree
        .get_path(Path::new(path))
        .context("Ce fichier n’a pas encore de version dans HEAD")?;
    ensure!(
        matches!(item.filemode(), 0o100644 | 0o100755),
        "Attribution réservée aux fichiers ordinaires"
    );
    let blob = repo.find_blob(item.id())?;
    ensure!(
        blob.size() <= MAX_BYTES && !blob.is_binary(),
        "Attribution limitée aux fichiers texte de 512 Kio"
    );
    let lines = fingerprints(std::str::from_utf8(blob.content())?)?;
    ensure!(
        !lines.is_empty(),
        "Aucune ligne enregistrée dans ce fichier"
    );
    let mut opts = BlameOptions::new();
    opts.newest_commit(head);
    let blame = repo.blame_file(Path::new(path), Some(&mut opts))?;
    ensure!(blame.len() <= 4096, "Plus de 4 096 blocs d’attribution");
    let mut spans = Vec::new();
    let mut commits = Vec::new();
    let mut seen = std::collections::BTreeMap::new();
    for hunk in blame.iter() {
        let id = hunk.final_commit_id();
        let commit = if let Some(&i) = seen.get(&id) {
            i
        } else {
            let c = repo.find_commit(id)?;
            let author = c.author();
            let index = commits.len();
            commits.push(Commit {
                sha: id.to_string(),
                author: history::clip(author.name_bytes(), 100),
                time: author.when().seconds(),
                summary: history::clip(c.summary_bytes().unwrap_or_default(), 160),
            });
            seen.insert(id, index);
            index
        };
        let start = hunk
            .final_start_line()
            .checked_sub(1)
            .context("Ligne Git absente")?;
        let end = start
            .checked_add(hunk.lines_in_hunk())
            .context("Plage Git invalide")?;
        let file = hunk.path().and_then(Path::to_str).unwrap_or(path);
        ensure!(history::valid_path(file), "Ancien chemin Git invalide");
        spans.push(Span {
            start,
            end,
            original: hunk.orig_start_line(),
            commit,
            file: file.into(),
            boundary: hunk.is_boundary(),
        });
    }
    let source = Source {
        path: path.into(),
        head: head.to_string(),
        lines,
        spans,
        commits,
    };
    source.validate()?;
    Ok(source)
}

impl Source {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.lines.len() <= MAX_ROWS && self.spans.len() <= 4096 && self.commits.len() <= 4096,
            "Réponse d’attribution trop longue"
        );
        let mut end = 0;
        for span in &self.spans {
            ensure!(
                end == span.start
                    && span.end > span.start
                    && span.end <= self.lines.len()
                    && span.commit < self.commits.len()
                    && span.original > 0
                    && span.original <= u32::MAX as usize - MAX_ROWS
                    && history::valid_path(&span.file),
                "Attribution Git incohérente"
            );
            end = span.end;
        }
        ensure!(end == self.lines.len(), "Attribution Git incomplète");
        Ok(())
    }

    /// Intersect equal runs with the original hunks. Gaps are deliberately
    /// absent in the editor's blame tree, so edits have no historical author.
    #[cfg(any(target_os = "ios", test))]
    pub fn map(&self, draft: &str) -> Result<Vec<Span>> {
        use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};
        use std::time::{Duration, Instant};
        self.validate()?;
        let lines = fingerprints(draft)?;
        let matches = capture_diff_slices_deadline(
            Algorithm::Myers,
            &self.lines,
            &lines,
            Some(Instant::now() + Duration::from_millis(250)),
        );
        let mut i = 0;
        let mut result = Vec::new();
        for op in matches {
            let DiffOp::Equal {
                old_index,
                new_index,
                len,
            } = op
            else {
                continue;
            };
            let stop = old_index + len;
            while let Some(h) = self.spans.get(i) {
                if h.start >= stop {
                    break;
                }
                let start = old_index.max(h.start);
                let end = stop.min(h.end);
                if start < end {
                    result.push(Span {
                        start: new_index + (start - old_index),
                        end: new_index + (end - old_index),
                        original: h.original + (start - h.start),
                        ..h.clone()
                    });
                }
                if h.end > stop {
                    break;
                }
                i += 1;
            }
        }
        Ok(result)
    }
}
