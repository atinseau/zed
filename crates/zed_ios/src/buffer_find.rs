#[cfg(target_os = "ios")]
use anyhow::Context as _;
use anyhow::{Result, ensure};
use std::ops::Range;

#[cfg(target_os = "ios")]
use project::search::SearchQuery;

#[cfg(target_os = "ios")]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    // None means the document. An empty selection never broadens the scope.
    pub scope: Option<Vec<Range<usize>>>,
}

#[cfg(target_os = "ios")]
impl Options {
    pub(crate) fn pattern(&self, query: &str) -> Result<SearchQuery> {
        ensure!(
            !query.is_empty() && query.len() <= 1024,
            "Saisissez un motif de 1 à 1 024 octets"
        );
        if self.regex {
            SearchQuery::regex(
                query,
                self.word,
                self.case,
                false,
                false,
                Default::default(),
                Default::default(),
                false,
                None,
            )
            .context("Expression régulière incorrecte ou trop complexe")
        } else {
            SearchQuery::text(
                query,
                self.word,
                self.case,
                false,
                Default::default(),
                Default::default(),
                false,
                None,
            )
        }
    }

    pub async fn matches(
        &self,
        text: &language::BufferSnapshot,
        query: &str,
    ) -> Result<Vec<Range<usize>>> {
        let pattern = self.pattern(query)?;
        let Some(scope) = &self.scope else {
            return Ok(pattern.search(text, None).await);
        };
        let mut hits = Vec::new();
        for range in scope.iter().filter(|r| !r.is_empty()) {
            let matches = pattern.search(text, Some(range.clone())).await;
            hits.extend(
                matches
                    .into_iter()
                    .map(|r| r.start + range.start..r.end + range.start),
            );
        }
        Ok(hits)
    }

    pub fn edits(
        &self,
        text: &str,
        query: &str,
        replacement: &str,
        hits: &[Range<usize>],
        max_len: usize,
    ) -> Result<Vec<(Range<usize>, String)>> {
        ensure!(
            replacement.len() <= 1024 && !replacement.contains(['\r', '\n', '\0']),
            "Remplacement invalide ou trop long"
        );
        // Even a zero-width lookaround can capture the entire document.
        ensure!(
            !self.regex
                || replacement.matches('$').count().saturating_mul(text.len()) <= 16 * 1024 * 1024,
            "Trop de références pour ce fichier"
        );
        let pattern = self
            .pattern(query)?
            .with_replacement(replacement.to_owned());
        checked_edits(text, hits, max_len, |hit| {
            let (source, relative) = if let Some(scope) = &self.scope {
                let i = scope.partition_point(|r| r.end < hit.start);
                let r = scope[i..]
                    .iter()
                    .find(|r| r.start <= hit.start && r.end >= hit.end && !r.is_empty())
                    .context("Hors sélection")?;
                (&text[r.clone()], hit.start - r.start..hit.end - r.start)
            } else {
                (text, hit)
            };
            pattern
                .replacement_for(source, relative)
                .map(|s| s.into_owned())
                .context("Remplacement impossible")
        })
    }
}

// Build the complete transaction before touching the editor.
fn checked_edits(
    text: &str,
    hits: &[Range<usize>],
    max_len: usize,
    mut expand: impl FnMut(Range<usize>) -> Result<String>,
) -> Result<Vec<(Range<usize>, String)>> {
    ensure!(!hits.is_empty(), "Aucun résultat");
    ensure!(
        hits.len() <= 10_000,
        "Plus de 10 000 résultats. Limitez la sélection."
    );
    let mut end = 0;
    let mut size = text.len();
    for hit in hits {
        ensure!(
            hit.start >= end && text.get(hit.clone()).is_some(),
            "Résultats incompatibles"
        );
        end = hit.end;
        size -= hit.len();
    }
    let mut edits = Vec::with_capacity(hits.len());
    for hit in hits {
        let after = expand(hit.clone())?;
        size += after.len();
        ensure!(
            size <= max_len,
            "Le fichier dépasserait la taille autorisée"
        );
        edits.push((hit.clone(), after));
    }
    Ok(edits)
}

#[derive(Default)]
pub(crate) struct History {
    values: Vec<String>,
    cursor: Option<(usize, String)>,
}

impl History {
    pub fn record(&mut self, value: &str) {
        self.cursor = None;
        if value.is_empty() || value.len() > 1024 {
            return;
        }
        self.values.retain(|v| v != value);
        self.values.push(value.to_owned());
        if self.values.len() > 50 {
            self.values.remove(0);
        }
    }

    pub fn step(&mut self, current: &str, older: bool) -> Option<String> {
        if self
            .cursor
            .as_ref()
            .is_some_and(|(i, _)| self.values[*i] != current)
        {
            self.cursor = None;
        }
        if older {
            let i = self
                .cursor
                .as_ref()
                .map_or_else(
                    || {
                        self.values.len()
                            - usize::from(self.values.last().is_some_and(|v| v == current))
                    },
                    |(i, _)| *i,
                )
                .checked_sub(1)?;
            self.cursor.get_or_insert_with(|| (i, current.to_owned())).0 = i;
            Some(self.values[i].clone())
        } else {
            let (i, draft) = self.cursor.take()?;
            if i + 1 == self.values.len() {
                Some(draft)
            } else {
                self.cursor = Some((i + 1, draft));
                Some(self.values[i + 1].clone())
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Previous,
    Next,
}

pub(crate) fn active_match_index(hits: &[Range<usize>], cursor: usize) -> Option<usize> {
    let last = hits.len().checked_sub(1)?;
    Some(hits.partition_point(|hit| hit.end < cursor).min(last))
}

pub(crate) fn step(current: Option<usize>, count: usize, direction: Direction) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match direction {
        Direction::Next => current.map_or(0, |index| (index + 1) % count),
        Direction::Previous => current.unwrap_or(0).checked_sub(1).unwrap_or(count - 1),
    })
}

/// Without the global flag Ex replaces the first match of each line.
/// Ranges are sorted byte offsets returned by Zed's search engine.
pub(crate) fn first_per_line(text: &str, hits: &mut Vec<Range<usize>>) {
    let mut previous = None;
    hits.retain(|hit| {
        let first = previous.is_none_or(|start| text[start..hit.start].contains('\n'));
        previous = Some(hit.start);
        first
    });
}

/// Vim starts strictly beyond the current match, wraps in either direction and
/// accepts counts that can be much larger than the number of matches.
pub(crate) fn modal_match_index(
    hits: &[Range<usize>],
    cursor: usize,
    backwards: bool,
    count: usize,
) -> Option<usize> {
    let n = hits.len();
    if n == 0 {
        return None;
    }
    let stride = count.saturating_sub(1) % n;
    let index = if backwards {
        let before = hits.partition_point(|hit| hit.start < cursor);
        (before + n - 1 - stride) % n
    } else {
        let after = hits.partition_point(|hit| hit.start <= cursor);
        (after + stride) % n
    };
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{Next, Previous};
    #[test]
    fn modal_motion_skips_current_and_wraps_with_counts() {
        let h = [2..4, 7..10, 14..14];
        assert_eq!(modal_match_index(&[], 0, false, 1), None);
        for (cursor, backwards, count, index) in [
            (0, false, 1, 0),
            (2, false, 1, 1),
            (3, true, 1, 0),
            (7, true, 1, 0),
            (14, false, 1, 0),
            (2, true, 1, 2),
            (7, true, 2, 2),
            (7, false, 2, 0),
            (7, true, 3, 1),
            (7, false, usize::MAX, 1),
        ] {
            assert_eq!(modal_match_index(&h, cursor, backwards, count), Some(index));
        }
    }

    #[test]
    fn ex_first_match_on_each_line() {
        let mut hits = vec![0..2, 2..4, 5..5, 6..10, 10..11, 13..14];
        first_per_line("éé\n\n🍎z\n\nz", &mut hits);
        assert_eq!(hits, [0..2, 5..5, 6..10, 13..14]);
    }

    fn offsets(text: &str, query: &str) -> Vec<Range<usize>> {
        text.match_indices(query)
            .map(|(i, _)| i..i + query.len())
            .collect()
    }

    #[test]
    fn extending_query_activates_the_remaining_match() {
        let text = "repere un\n🦀\nrepere deux";
        let matches = offsets(text, "repere");
        let first = active_match_index(&matches, 0);
        assert_eq!(first, Some(0));
        assert_eq!(step(first, matches.len(), Next), Some(1));
        assert_eq!(step(first, matches.len(), Previous), Some(1));

        let query = "repere deux";
        let matches = offsets(text, query);
        let current = active_match_index(&matches, "repere".len());
        assert_eq!(matches, [15..26]);
        assert_eq!(current, Some(0));
        assert_eq!(active_match_index(&[], 6), None);
    }

    #[test]
    fn typing_follows_the_cursor_and_navigation_wraps() {
        let matches = offsets("ab  ab  ab ", "ab");
        for (cursor, expected) in [(0, 0), (2, 0), (3, 1), (5, 1), (10, 2), (11, 2)] {
            assert_eq!(active_match_index(&matches, cursor), Some(expected));
        }
        assert_eq!(step(None, matches.len(), Next), Some(0));
        assert_eq!(step(None, matches.len(), Previous), Some(2));
        assert_eq!(step(Some(2), matches.len(), Next), Some(0));
        assert_eq!(step(Some(0), matches.len(), Previous), Some(2));
    }

    #[test]
    fn reject_invalid_or_overlapping_ranges() {
        for hits in [vec![0..1], vec![0..2, 1..2], vec![0..20], vec![]] {
            assert!(checked_edits("é", &hits, 20, |_| panic!("unvalidated range")).is_err());
        }
    }

    #[test]
    fn size_checked_for_whole_batch() -> Result<()> {
        let hits = [0..2, 3..5];
        let edits = checked_edits("é é", &hits, 5, |r| {
            Ok(if r.start == 0 { "🦀" } else { "" }.into())
        })?;
        assert_eq!(edits[0].1, "🦀");
        assert!(checked_edits("é é", &hits, 5, |_| Ok("🦀".into())).is_err());
        Ok(())
    }

    #[test]
    fn history_recovers_draft_without_duplicates() {
        let mut history = History::default();
        for q in ["é", "a", "é"] {
            history.record(q);
        }
        assert_eq!(history.step("draft", true).as_deref(), Some("é"));
        assert_eq!(history.step("é", true).as_deref(), Some("a"));
        assert_eq!(history.step("a", true), None);
        assert_eq!(history.step("a", false).as_deref(), Some("é"));
        assert_eq!(history.step("é", false).as_deref(), Some("draft"));
        assert_eq!(history.step("draft", false), None);
    }
}
