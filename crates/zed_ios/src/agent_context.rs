//! Serializable for the in-memory queue fingerprint only. No source text is
//! saved here. Every excerpt is re-resolved against the original buffer.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sources {
    pub files: Vec<Source>,
    pub history: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Source {
    pub editor: u64,
    pub path: String,
    pub selection: Option<Selection>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Selection {
    hash: [u8; 32],
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Span {
    pub bytes: Range<usize>,
    pub first: usize,
    pub last: usize,
}
impl Span {
    pub fn lines(&self) -> String {
        if self.first == self.last {
            format!("L{}", self.first)
        } else {
            format!("L{}–{}", self.first, self.last)
        }
    }
}

impl Selection {
    pub fn new(text: &str, ranges: Vec<Range<usize>>) -> Result<Self> {
        let mut lines = vec![0];
        lines.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        let row = |i| lines.partition_point(|&offset| offset <= i);
        let mut spans = Vec::new();
        let mut cursors = Vec::new();
        for r in ranges {
            ensure!(text.get(r.clone()).is_some(), "Sélection invalide");
            if r.is_empty() {
                cursors.push(row(r.start));
                continue;
            }
            spans.push(Span {
                first: row(r.start),
                last: row(r.end - 1),
                bytes: r,
            });
        }
        cursors.sort_unstable();
        cursors.dedup();
        spans.sort_by_key(|s| s.bytes.start);
        let mut extras = Vec::new();
        for n in cursors {
            let at = spans.partition_point(|s| s.first <= n);
            if at > 0 && spans[at - 1].last >= n {
                continue;
            }
            let start = lines[n - 1];
            let end = lines.get(n).map_or(text.len(), |i| i - 1);
            if start < end {
                extras.push(Span {
                    first: n,
                    last: n,
                    bytes: start..end,
                });
            }
        }
        spans.extend(extras);
        spans.sort_by_key(|s| s.bytes.start);
        spans.dedup();
        ensure!(
            !spans.is_empty(),
            "Sélectionnez du texte ou placez le curseur sur une ligne non vide"
        );
        ensure!(
            spans.len() <= 256
                && spans.iter().map(|s| s.bytes.len()).sum::<usize>()
                    <= crate::agent_review::MAX_BYTES,
            "Sélection trop longue · 256 extraits et 32 Kio maximum"
        );
        Ok(Self {
            hash: crate::project_search::hash(text),
            spans,
        })
    }

    pub fn resolve<'a>(&self, text: &'a str) -> Result<Vec<(&Span, &'a str)>> {
        ensure!(
            self.hash == crate::project_search::hash(text),
            "Fichier modifié. Actualisez la sélection dans Contexte."
        );
        self.spans
            .iter()
            .map(|s| Ok((s, text.get(s.bytes.clone()).context("Extrait invalide")?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_spans_and_cursor_lines_do_not_leak_neighbors() -> Result<()> {
        let text = "private\n x🦀y\n\n  call()\nsecret";
        let part = Selection::new(text, vec![10..14, 8..8, 14..14, 16..16, 18..18, 19..19])?;
        assert_eq!(
            part.resolve(text)?
                .iter()
                .map(|(s, t)| (s.lines(), *t))
                .collect::<Vec<_>>(),
            [("L2".into(), "🦀"), ("L4".into(), "  call()")]
        );
        assert!(part.resolve(&text.replace('x', "z")).is_err());
        assert!(Selection::new(text, vec![11..13]).is_err());
        assert!(Selection::new(text, vec![16..16]).is_err());
        Ok(())
    }
    #[test]
    fn multiline_selection_excludes_the_following_line() -> Result<()> {
        let text = "before\none\ntwo\nomitted";
        let s = Selection::new(text, vec![7..15])?;
        assert_eq!(s.spans[0].lines(), "L2–3");
        assert_eq!(s.resolve(text)?[0].1, "one\ntwo\n");
        assert!(Selection::new(&"x".repeat(32769), vec![0..0]).is_err());
        Ok(())
    }
}
