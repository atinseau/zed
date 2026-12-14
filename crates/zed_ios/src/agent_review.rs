use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use similar::{DiffTag, TextDiff};
use std::{ops::Range, time::Duration};

pub const MAX_BYTES: usize = 32 * 1024;

#[derive(Serialize)]
pub struct Input {
    pub id: usize,
    pub path: String,
    pub text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    files: Vec<Replacement>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    id: usize,
    text: String,
}

#[path = "review_checkpoint.rs"]
mod checkpoint;
#[cfg(target_os = "ios")]
pub use checkpoint::Checkpoint;

pub struct Review {
    pub files: Vec<FileEdit>,
    previous: (usize, usize),
}

pub struct FileEdit {
    pub input: Input,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Kept,
    LastReject,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Keep,
    Reject,
    KeepAll,
    RejectAll,
    Undo,
    Finish,
}

pub struct Block {
    state: State,
    source_lines: Range<usize>,
    replacement_lines: usize,
    pub diff: String,
    pub selected: bool,
    pub edits: Vec<(Range<usize>, String)>,
}

impl Block {
    pub fn pending(&self) -> bool {
        self.state == State::Pending
    }
    fn next(&self, decision: Decision) -> State {
        use State::*;
        match (self.state, decision) {
            (Pending, Decision::KeepAll) => Kept,
            (Pending, Decision::RejectAll) => LastReject,
            (Pending, Decision::Keep | Decision::Finish) if self.selected => Kept,
            (Pending, Decision::Reject) if self.selected => LastReject,
            (Pending, Decision::Finish) => LastReject,
            (LastReject, Decision::Undo) => Pending,
            _ => self.state,
        }
    }
}

pub struct Plan<'a> {
    pub expected: String,
    pub edits: Vec<(Range<usize>, &'a str)>,
}

impl FileEdit {
    // Hunks always refer to the original snapshot. Walk them in source order
    // to derive both the current draft and the new batch's byte coordinates.
    pub fn plan(&self, decision: Decision) -> Result<Option<Plan<'_>>> {
        if !self
            .blocks
            .iter()
            .any(|b| b.pending() && b.next(decision) == State::Kept)
        {
            return Ok(None);
        }
        let mut expected = String::new();
        let mut cursor = 0;
        let mut edits = Vec::new();
        for block in &self.blocks {
            let kept = block.state == State::Kept;
            if !kept && block.next(decision) != State::Kept {
                continue;
            }
            for (range, value) in &block.edits {
                expected.push_str(
                    self.input
                        .text
                        .get(cursor..range.start)
                        .context("Blocs superposés")?,
                );
                if kept {
                    expected.push_str(value);
                } else {
                    let start = expected.len();
                    expected.push_str(
                        self.input
                            .text
                            .get(range.clone())
                            .context("Plage invalide")?,
                    );
                    edits.push((start..expected.len(), value.as_str()));
                }
                cursor = range.end;
            }
        }
        expected.push_str(
            self.input
                .text
                .get(cursor..)
                .context("Fin de bloc invalide")?,
        );
        Ok(Some(Plan { expected, edits }))
    }
}

// The diff uses line numbers. The editor uses UTF-8 byte offsets. Keep each
// unchanged span out of the edits to preserve selections and buffer anchors.
fn offsets(source: &str) -> Vec<usize> {
    let mut offsets = vec![0];
    let mut end = 0;
    for line in source.split_inclusive('\n') {
        end += line.len();
        offsets.push(end);
    }
    offsets
}

fn span(offsets: &[usize], lines: Range<usize>) -> Result<Range<usize>> {
    let start = offsets.get(lines.start).context("Début de bloc invalide")?;
    let end = offsets.get(lines.end).context("Fin de bloc invalide")?;
    Ok(*start..*end)
}

fn blocks(source: &str, updated: &str) -> Result<Vec<Block>> {
    let old = offsets(source);
    let new = offsets(updated);
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(150))
        .diff_lines(source, updated);
    // With repeated lines, similar can shift a change while leaving the
    // empty side of an insert/delete at its previous position. Both the
    // preview and the editor must use the same cumulative coordinates.
    let mut ops = diff.ops().to_vec();
    let (mut old_line, mut new_line) = (0, 0);
    for op in &mut ops {
        match op {
            similar::DiffOp::Insert { old_index, .. } => *old_index = old_line,
            similar::DiffOp::Delete { new_index, .. } => *new_index = new_line,
            _ => {}
        }
        ensure!(
            op.old_range().start == old_line && op.new_range().start == new_line,
            "Diff incohérent"
        );
        old_line = op.old_range().end;
        new_line = op.new_range().end;
    }
    ensure!(
        old_line + 1 == old.len() && new_line + 1 == new.len(),
        "Diff incomplet"
    );
    let mut blocks = Vec::new();
    for group in similar::group_diff_ops(ops, 3) {
        let hunk = similar::udiff::UnifiedDiffHunk::new(group, &diff, true);
        let mut edits = Vec::new();
        for op in hunk.ops() {
            if op.tag() == DiffTag::Equal {
                continue;
            }
            let range = span(&old, op.old_range())?;
            let replacement = updated
                .get(span(&new, op.new_range())?)
                .context("Texte de remplacement invalide")?;
            edits.push((range, replacement.to_owned()));
        }
        ensure!(!edits.is_empty(), "Bloc vide");
        let first = hunk.ops().first().context("Bloc sans début")?;
        let last = hunk.ops().last().context("Bloc sans fin")?;
        blocks.push(Block {
            state: State::Pending,
            source_lines: first.old_range().start..last.old_range().end,
            replacement_lines: last.new_range().end - first.new_range().start,
            diff: hunk.to_string(),
            edits,
            selected: true,
        });
    }
    Ok(blocks)
}

fn single(base: &str, answer: &str) -> Result<String> {
    let (fence, body) = answer
        .trim()
        .split_once('\n')
        .context("Réponse sans bloc de code")?;
    ensure!(
        fence.starts_with("```") && !fence[3..].contains('`'),
        "Bloc de code attendu"
    );
    let body = body.strip_suffix("```").context("Bloc de code incomplet")?;
    ensure!(
        body.ends_with('\n') && !body.contains("```"),
        "Un seul bloc complet est nécessaire"
    );
    let mut text = body.replace("\r\n", "\n");
    if !base.ends_with('\n') {
        text.pop();
    }
    Ok(text)
}

impl Review {
    pub fn parse(inputs: Vec<Input>, answer: &str) -> Result<Self> {
        ensure!(!inputs.is_empty(), "Aucun document");
        let replacements = if let [input] = inputs.as_slice() {
            vec![Replacement {
                id: 0,
                text: single(&input.text, answer)?,
            }]
        } else {
            let raw = answer.trim();
            let raw = if let Some(body) = raw
                .strip_prefix("```json")
                .or_else(|| raw.strip_prefix("```"))
            {
                body.strip_suffix("```").context("JSON incomplet")?
            } else {
                raw
            };
            let response: Response = serde_json::from_str(raw)
                .context("Réponse multifichier invalide. Aucune modification appliquée.")?;
            response.files
        };
        let mut results = vec![None; inputs.len()];
        for item in replacements {
            let slot = results
                .get_mut(item.id)
                .context("Fichier non autorisé dans la réponse")?;
            ensure!(slot.is_none(), "Fichier répété dans la réponse");
            let text = item.text.replace("\r\n", "\n");
            ensure!(
                !text.trim().is_empty() && !text.contains(['\0', '\r']) && text.len() <= MAX_BYTES,
                "Contenu de remplacement invalide"
            );
            *slot = Some(text);
        }
        let mut files = Vec::new();
        let mut bytes = 0;
        let mut lines = 0;
        for (index, (input, text)) in inputs.into_iter().zip(results).enumerate() {
            ensure!(input.id == index, "Contexte invalide");
            let Some(text) = text else { continue };
            if input.text == text {
                continue;
            }
            let blocks = blocks(&input.text, &text)?;
            for block in &blocks {
                bytes += block.diff.len();
                lines += block.diff.lines().count();
            }
            ensure!(
                lines <= 400 && bytes <= 64 * 1024,
                "Proposition trop longue. Demandez une modification plus petite."
            );
            files.push(FileEdit { input, blocks });
        }
        ensure!(!files.is_empty(), "Aucune modification exploitable");
        Ok(Self {
            files,
            previous: (0, 0),
        })
    }

    pub fn counts(&self) -> (usize, usize) {
        self.files
            .iter()
            .flat_map(|file| &file.blocks)
            .filter(|b| b.pending())
            .fold((0, 0), |(selected, total), block| {
                (selected + usize::from(block.selected), total + 1)
            })
    }

    pub fn can_undo(&self) -> bool {
        self.files
            .iter()
            .flat_map(|f| &f.blocks)
            .any(|b| b.state == State::LastReject)
    }

    pub fn progress(&self) -> (usize, usize) {
        self.files
            .iter()
            .flat_map(|f| &f.blocks)
            .fold(self.previous, |(kept, total), b| {
                (kept + usize::from(b.state == State::Kept), total + 1)
            })
    }

    pub fn decide(&mut self, decision: Decision) {
        let rejects = self
            .files
            .iter()
            .flat_map(|f| &f.blocks)
            .any(|b| b.pending() && b.next(decision) == State::LastReject);
        for b in self.files.iter_mut().flat_map(|f| &mut f.blocks) {
            let old = b.state;
            b.state = if old == State::LastReject && rejects {
                State::Rejected
            } else {
                b.next(decision)
            };
            if decision == Decision::Undo {
                b.selected = old == State::LastReject;
            }
        }
        // Keep context lines and the exact edit boundaries stable. The old
        // column includes committed draft edits, the new one includes all
        // draft and pending edits, and neither includes discarded edits.
        for file in &mut self.files {
            let (mut draft, mut proposed) = (0isize, 0isize);
            for b in &mut file.blocks {
                let old_len = b.source_lines.len();
                let new_len = b.replacement_lines;
                let delta = new_len as isize - old_len as isize;
                if b.pending() {
                    let header =
                        similar::udiff::UnifiedHunkHeader::new(&[similar::DiffOp::Replace {
                            old_index: b.source_lines.start.saturating_add_signed(draft),
                            new_index: b.source_lines.start.saturating_add_signed(proposed),
                            old_len,
                            new_len,
                        }]);
                    if let Some(end) = b.diff.find('\n') {
                        b.diff.replace_range(..end, &header.to_string());
                    }
                    proposed += delta;
                } else if b.state == State::Kept {
                    draft += delta;
                    proposed += delta;
                }
            }
        }
        // The last remaining block has no checkbox in the compact layout.
        if self.counts() == (0, 1) {
            self.select_all(true);
        }
    }

    pub fn select_all(&mut self, selected: bool) {
        for block in self.files.iter_mut().flat_map(|file| &mut file.blocks) {
            block.selected = selected && block.pending();
        }
    }

    pub fn toggle(&mut self, file: usize, block: usize) {
        if let Some(entry) = self
            .files
            .get_mut(file)
            .and_then(|file| file.blocks.get_mut(block))
            .filter(|block| block.pending())
        {
            entry.selected = !entry.selected;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inputs(a: &str, b: &str) -> Vec<Input> {
        [a, b]
            .into_iter()
            .enumerate()
            .map(|(id, text)| Input {
                id,
                path: format!("file{id}"),
                text: text.into(),
            })
            .collect()
    }
    fn rendered(file: &FileEdit) -> String {
        let mut text = file.input.text.clone();
        for (span, replacement) in file
            .blocks
            .iter()
            .filter(|block| block.selected)
            .flat_map(|b| &b.edits)
            .rev()
        {
            text.replace_range(span.clone(), replacement);
        }
        text
    }

    #[test]
    fn headers_follow_the_draft_and_undo() -> Result<()> {
        let gap = "café 🦀\n".repeat(10);
        let text = format!("Titre\n{gap}Fin\n");
        let answer =
            json!({"files":[{"id":0,"text":format!("Titre\nRésumé 🪶\n{gap}Fin.\n")}]}).to_string();
        let mut r = Review::parse(inputs(&text, "two"), &answer)?;
        let check = |r: &Review, header: &str| {
            assert_eq!(r.files[0].blocks[1].diff.lines().next(), Some(header))
        };
        check(&r, "@@ -9,4 +10,4 @@");
        r.toggle(0, 1);
        r.decide(Decision::Reject);
        check(&r, "@@ -9,4 +9,4 @@");
        r.decide(Decision::Undo);
        check(&r, "@@ -9,4 +10,4 @@");
        r.decide(Decision::Keep);
        check(&r, "@@ -10,4 +10,4 @@");
        Ok(())
    }

    #[test]
    fn rebase_in_both_orders_and_undo_only_last_batch() -> Result<()> {
        let middle = "café 🦀\n".repeat(12);
        let before = format!("one\n{middle}drop\n{middle}tail");
        let after = format!("one\n🪶\n{middle}{middle}終わり");
        let response = json!({"files":[{"id":0,"text":after},{"id":1,"text":"two!"}]}).to_string();
        for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
            let mut r = Review::parse(inputs(&before, "two"), &response)?;
            ensure!(r.counts() == (4, 4));
            let mut draft = before.clone();
            for index in order {
                r.select_all(false);
                r.toggle(0, index);
                let plan = r.files[0].plan(Decision::Keep)?.unwrap();
                ensure!(plan.expected == draft);
                for (range, value) in plan.edits.into_iter().rev() {
                    draft.replace_range(range, value);
                }
                r.decide(Decision::Keep);
            }
            ensure!(draft == after && r.progress() == (3, 4));
            r.decide(Decision::RejectAll);
            ensure!(r.counts() == (0, 0) && r.can_undo());
            r.decide(Decision::Undo);
            ensure!(r.counts() == (1, 1) && !r.can_undo());
            ensure!(r.files[0].plan(Decision::KeepAll)?.is_none());
        }
        let mut r = Review::parse(inputs(&before, "two"), &response)?;
        r.select_all(false);
        r.toggle(0, 0);
        r.decide(Decision::Reject);
        r.toggle(1, 0);
        r.decide(Decision::Reject);
        r.decide(Decision::Undo);
        ensure!(r.counts() == (1, 3) && r.files[1].blocks[0].selected);
        r.decide(Decision::Finish);
        ensure!(r.progress() == (1, 4) && r.can_undo());
        r.decide(Decision::Undo);
        ensure!(r.counts() == (2, 2) && !r.files[0].blocks[0].pending());
        Ok(())
    }

    #[test]
    fn disjoint_unicode_edits_are_independent() -> Result<()> {
        let gap = "🦀 café\n".repeat(12);
        let before = format!("one\n{gap}last");
        let after = format!("one\nnew\n{gap}fin\n");
        let answer =
            json!({"files":[{"id":1,"text":"voilà\r\n"},{"id":0,"text":after}]}).to_string();
        let mut review = Review::parse(inputs(&before, "two\n"), &answer)?;
        ensure!(review.counts() == (3, 3));
        ensure!(rendered(&review.files[0]) == after);
        ensure!(rendered(&review.files[1]) == "voilà\n");
        review.toggle(0, 0);
        ensure!(rendered(&review.files[0]) == format!("one\n{gap}fin\n"));
        review.toggle(0, 1);
        ensure!(rendered(&review.files[0]) == before);
        review.select_all(false);
        ensure!(review.counts() == (0, 3) && rendered(&review.files[1]) == "two\n");
        review.toggle(0, 0);
        ensure!(rendered(&review.files[0]) == format!("one\nnew\n{gap}last"));
        Ok(())
    }

    #[test]
    fn exact_roundtrip_for_short_files() -> Result<()> {
        let values = [
            "",
            "a",
            "a\n",
            "a\nb",
            "b\na\n",
            "中😀\n\nc\n",
            "a\n\na\n\n",
            "b\n\n",
        ];
        for base in values {
            for new in values.iter().copied().skip(1).filter(|v| *v != base) {
                let answer = json!({"files":[{"id":0,"text":new}]}).to_string();
                let review = Review::parse(inputs(base, "unchanged"), &answer)?;
                assert_eq!(rendered(&review.files[0]), new, "from {base:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn reject_unrequested_and_ambiguous_documents() {
        for answer in [
            json!({"files":[{"id":0,"text":"changed"},{"id":2,"text":"extra"}]}),
            json!({"files":[{"id":0,"text":"changed"},{"id":0,"text":"second"}]}),
            json!({"files":[{"id":1,"text":"changed","path":"other"}]}),
            json!({"files":[{"id":1,"text":"a\0b"}]}),
            json!({"files":[{"id":0,"text":"x\n".repeat(500)}]}),
            json!({"files":[{"id":0,"text":"a"}]}),
            json!({"files":[]}),
        ] {
            assert!(Review::parse(inputs("a", "b"), &answer.to_string()).is_err());
        }
    }

    #[test]
    fn single_document_preserves_terminal_newline() -> Result<()> {
        for base in ["a\n", "a", ""] {
            let mut input = inputs(base, "");
            input.truncate(1);
            let result = Review::parse(input, "```python\r\nhello\r\n```")?;
            ensure!(
                rendered(&result.files[0])
                    == if base.ends_with('\n') {
                        "hello\n"
                    } else {
                        "hello"
                    }
            );
        }
        Ok(())
    }
}
