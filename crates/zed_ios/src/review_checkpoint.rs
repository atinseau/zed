//! Save only edits that still need a decision. Rebuild context from the
//! verified draft. Never trust a saved display diff or an editor identity.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    version: u8,
    kept: usize,
    decided: usize,
    files: Vec<SavedFile>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedFile {
    path: String,
    draft: [u8; 32],
    blocks: Vec<SavedBlock>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedBlock {
    selected: bool,
    edits: Vec<(Range<usize>, String)>,
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

impl Review {
    pub fn checkpoint(&self) -> Result<String> {
        let (kept, total) = self.progress();
        let pending = self.counts().1;
        let mut files = Vec::new();
        for file in &self.files {
            let Some(plan) = file.plan(Decision::KeepAll)? else {
                continue;
            };
            let mut edits = plan.edits.into_iter();
            let mut blocks = Vec::new();
            for block in file.blocks.iter().filter(|b| b.pending()) {
                let values = edits
                    .by_ref()
                    .take(block.edits.len())
                    .map(|(range, text)| (range, text.to_owned()))
                    .collect::<Vec<_>>();
                ensure!(values.len() == block.edits.len(), "Bloc incomplet");
                blocks.push(SavedBlock {
                    selected: block.selected,
                    edits: values,
                });
            }
            ensure!(edits.next().is_none(), "Bloc manquant");
            files.push(SavedFile {
                path: file.input.path.clone(),
                draft: digest(&plan.expected),
                blocks,
            });
        }
        let checkpoint = Checkpoint {
            version: 1,
            kept,
            decided: total - pending,
            files,
        };
        checkpoint.validate()?;
        let data = serde_json::to_string(&checkpoint)?;
        ensure!(data.len() <= 1024 * 1024, "Revue trop grande");
        Ok(data)
    }
}

impl Checkpoint {
    pub fn parse(data: &str) -> Result<Self> {
        ensure!(data.len() <= 1024 * 1024, "Revue trop grande");
        let value: Self = serde_json::from_str(data).context("Revue illisible")?;
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1
                && self.kept <= self.decided
                && self.decided <= 400
                && !self.files.is_empty()
                && self.files.len() <= 400,
            "Revue incompatible"
        );
        let mut paths = std::collections::HashSet::new();
        let mut count = self.decided;
        let mut bytes = 0;
        for file in &self.files {
            ensure!(
                paths.insert(&file.path)
                    && !file.path.is_empty()
                    && file.path.len() <= 4096
                    && !file.path.chars().any(char::is_control)
                    && !file.path.contains('\\')
                    && !file.path.split('/').any(|s| matches!(s, "" | "." | ".."))
                    && !file.blocks.is_empty(),
                "Chemin de revue invalide"
            );
            count += file.blocks.len();
            let mut end = 0;
            for block in &file.blocks {
                ensure!(!block.edits.is_empty() && count <= 400, "Bloc invalide");
                for (range, value) in &block.edits {
                    bytes += value.len();
                    ensure!(
                        end <= range.start
                            && range.start <= range.end
                            && range.end <= MAX_BYTES * 2
                            && bytes <= 64 * 1024
                            && !value.contains(['\0', '\r']),
                        "Édition invalide"
                    );
                    end = range.end;
                }
            }
        }
        Ok(())
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|file| file.path.as_str())
    }

    pub fn restore(self, drafts: Vec<String>) -> Result<Review> {
        ensure!(drafts.len() == self.files.len(), "Fichier manquant");
        let mut files = Vec::new();
        let (mut lines, mut bytes) = (0, 0);
        for (id, (saved, text)) in self.files.into_iter().zip(drafts).enumerate() {
            ensure!(
                text.len() <= MAX_BYTES * 2 && digest(&text) == saved.draft,
                "{} a changé. La revue reste de côté.",
                saved.path
            );
            let mut updated = String::new();
            let mut cursor = 0;
            for (range, value) in saved.blocks.iter().flat_map(|b| &b.edits) {
                updated.push_str(
                    text.get(cursor..range.start)
                        .context("Début de bloc invalide")?,
                );
                updated.push_str(value);
                cursor = range.end;
            }
            updated.push_str(text.get(cursor..).context("Fin de bloc invalide")?);
            // Recompute the visible diff instead of loading rendered text.
            // Repeated lines can lead to different but equivalent diffs. Never
            // transfer a checkbox to a different edit in that case.
            let mut blocks = blocks(&text, &updated)?;
            ensure!(
                blocks.len() == saved.blocks.len(),
                "Découpage des blocs modifié"
            );
            for (block, stored) in blocks.iter_mut().zip(saved.blocks) {
                ensure!(
                    block.edits == stored.edits,
                    "Bloc déplacé dans {}",
                    saved.path
                );
                block.selected = stored.selected;
                lines += block.diff.lines().count();
                bytes += block.diff.len();
                ensure!(lines <= 400 && bytes <= 64 * 1024, "Revue trop grande");
            }
            files.push(FileEdit {
                input: Input {
                    id,
                    path: saved.path,
                    text,
                },
                blocks,
            });
        }
        Ok(Review {
            files,
            previous: (self.kept, self.decided),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread_store::{Filter, Record, Store, scope};

    fn sample() -> Result<(Review, String)> {
        let middle = "contexte confidentiel 🦀\n".repeat(12);
        let mut review = Review::parse(vec![
            Input {id:0,path:"docs/guide.txt".into(),text:format!("Titre\n{middle}ancienne fin\n")},
            Input {id:1,path:"src/note.txt".into(),text:"nom\n".into()},
        ], &serde_json::json!({"files":[{"id":0,"text":format!("Titre\nappliqué 🪶\n{middle}dernière ligne\n")},{"id":1,"text":"autre\n"}]}).to_string())?;
        review.select_all(false);
        review.toggle(0, 0);
        review.decide(Decision::Keep);
        review.toggle(0, 1);
        Ok((
            review,
            format!("Titre\nappliqué 🪶\n{middle}ancienne fin\n"),
        ))
    }

    #[test]
    fn deferred_patch_reopens_without_copying_context_or_replaying_kept_hunks() -> Result<()> {
        let (r, draft) = sample()?;
        let data = r.checkpoint()?;
        for hidden in ["appliqué", "ancienne fin", "contexte confidentiel", "nom"] {
            ensure!(!data.contains(hidden));
        }
        let c = Checkpoint::parse(&data)?;
        ensure!(c.paths().collect::<Vec<_>>() == ["docs/guide.txt", "src/note.txt"]);
        let mut review = c.restore(vec![draft.clone(), "nom\n".into()])?;
        ensure!(review.progress() == (1, 3) && review.counts() == (1, 2));
        let p = review.files[0].plan(Decision::Keep)?.unwrap();
        ensure!(p.expected == draft && p.edits.len() == 1 && p.edits[0].1 == "dernière ligne\n");
        ensure!(review.files[1].plan(Decision::Keep)?.is_none());
        review.decide(Decision::Reject);
        let again = review.checkpoint()?;
        ensure!(!again.contains("dernière ligne"));
        let mut review = Checkpoint::parse(&again)?.restore(vec!["nom\n".into()])?;
        review.decide(Decision::KeepAll);
        ensure!(review.progress() == (2, 3) && review.checkpoint().is_err());
        Ok(())
    }

    #[test]
    fn stale_corrupt_and_retargeted_review_data_fail_closed() -> Result<()> {
        let (r, draft) = sample()?;
        let data = r.checkpoint()?;
        for malformed in [
            data.replace("guide.txt", "../guide.txt"),
            data.replace("docs/guide.txt", "src/note.txt"),
            data.replace("\"version\":1", "\"version\":2"),
        ] {
            ensure!(Checkpoint::parse(&malformed).is_err());
        }
        ensure!(
            Checkpoint::parse(&data)?
                .restore(vec![draft.clone(), "NOM\n".into()])
                .is_err()
        );
        let mut c = Checkpoint::parse(&data)?;
        c.files[0].blocks[0].edits[0].0 = 18..usize::MAX;
        ensure!(c.restore(vec![draft, "nom\n".into()]).is_err());
        Ok(())
    }

    #[test]
    fn same_revision_for_patch_and_history_no_index_or_model_leak() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("history.sqlite");
        let key = scope("ssh", "url", "model");
        let (review, _) = sample()?;
        let mut r = Record::default();
        r.push("owner.txt", "corriger".into(), "Revue".into());
        r.review = review.checkpoint()?;
        Store::open(&path, key.clone())?.save(&r)?;
        let db = Store::open(&path, key)?;
        let mut current = db.get(&r.id)?;
        ensure!(
            current.review == r.review
                && !format!("{:?}", current.context()).contains("dernière ligne")
        );
        ensure!(db.list(&Filter::default())?[0].review);
        ensure!(
            db.list(&Filter {
                query: "dernière ligne".into(),
                ..Default::default()
            })?
            .is_empty()
        );
        ensure!(
            Store::open(&path, scope("ssh", "url", "other"))?
                .get(&r.id)
                .is_err()
        );
        let stale = current.clone();
        current.review.clear();
        db.save(&current)?;
        ensure!(db.save(&stale).is_err() && db.get(&r.id)?.review.is_empty());
        ensure!(!db.list(&Filter::default())?[0].review);
        Ok(())
    }
}
