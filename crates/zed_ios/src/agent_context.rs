//! Serializable for the in-memory queue fingerprint only. File selections are
//! re-resolved at send time. An approved diagnostic excerpt is a frozen copy.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sources {
    pub files: Vec<Source>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<SymbolAttachment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub directories: Vec<DirectoryAttachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<DiagnosticAttachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<BranchAttachment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<ThreadAttachment>,
    pub history: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SymbolAttachment {
    pub scope: String,
    pub path: String,
    pub name: String,
    pub first: usize,
    pub last: usize,
    pub text: String,
}

impl SymbolAttachment {
    pub fn from_range(
        scope: String,
        path: String,
        name: String,
        source: &str,
        range: Range<usize>,
    ) -> Result<Self> {
        ensure!(crate::agent_tools::permitted(&path), "Symbole hors projet");
        ensure!(
            !name.trim().is_empty() && name.len() <= 1024,
            "Nom de symbole invalide"
        );
        let body = source
            .get(range.clone())
            .filter(|s| !s.is_empty())
            .context("Plage de symbole invalide")?;
        // Tree-sitter ranges are exclusive. When a node ends at column zero,
        // including the following line would also disclose the next declaration.
        let start = source[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let end = if body.ends_with('\n') {
            range.end
        } else {
            source[range.end..]
                .find('\n')
                .map_or(source.len(), |i| range.end + i + 1)
        };
        let text = &source[start..end];
        ensure!(
            text.len() + path.len() + name.len() <= crate::agent_review::MAX_BYTES,
            "Symbole supérieur à 32 Kio · choisissez un extrait plus court"
        );
        let first = source[..start].bytes().filter(|b| *b == b'\n').count() + 1;
        let last = first + text.lines().count().saturating_sub(1);
        Ok(Self {
            scope,
            path,
            name,
            first,
            last,
            text: text.to_owned(),
        })
    }

    pub fn bytes(&self) -> usize {
        self.path.len() + self.name.len() + self.text.len()
    }

    pub fn same_location(&self, other: &Self) -> bool {
        self.path == other.path && self.first == other.first && self.name == other.name
    }

    pub fn resource(&self) -> serde_json::Value {
        serde_json::json!({"path": self.path, "symbol": self.name, "start_line": self.first, "end_line": self.last, "text": self.text})
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DirectoryAttachment {
    pub scope: String,
    pub path: String,
    pub files: Option<Vec<DirectoryFile>>,
    pub skipped: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DirectoryFile {
    pub path: String,
    pub text: String,
}

impl DirectoryAttachment {
    pub fn new(
        scope: String,
        path: String,
        files: Option<Vec<(String, String)>>,
        skipped: usize,
    ) -> Result<Self> {
        ensure!(
            path.is_empty() || crate::agent_tools::permitted(&path),
            "Dossier hors projet"
        );
        let files = if let Some(mut files) = files {
            ensure!(
                !files.is_empty(),
                "Aucun fichier texte visible dans ce dossier"
            );
            files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            let mut selected: Vec<DirectoryFile> = Vec::new();
            for (file, text) in files {
                ensure!(
                    crate::agent_tools::permitted(&file)
                        && (path.is_empty()
                            || file.strip_prefix(&path).is_some_and(|s| s.starts_with('/')))
                        && selected.last().is_none_or(|last| last.path != file),
                    "Fichier hors dossier ou en double"
                );
                selected.push(DirectoryFile { path: file, text });
            }
            Some(selected)
        } else {
            None
        };
        let attachment = Self {
            scope,
            path,
            files,
            skipped,
        };
        ensure!(
            attachment.bytes() <= crate::agent_review::MAX_BYTES,
            "Dossier supérieur à 32 Kio · choisissez un sous-dossier ou le chemin seul"
        );
        Ok(attachment)
    }

    pub fn relative(&self) -> String {
        if self.path.is_empty() {
            "./".to_owned()
        } else {
            format!("{}/", self.path)
        }
    }

    pub fn bytes(&self) -> usize {
        self.relative().len()
            + self
                .files
                .iter()
                .flatten()
                .map(|file| file.path.len() + file.text.len())
                .sum::<usize>()
    }

    pub fn resource(&self) -> serde_json::Value {
        // Only project-relative names cross the provider boundary. The scope
        // is local to the queue and can contain private connection details.
        let mut resource = serde_json::json!({"directory": self.relative()});
        if let Some(files) = &self.files {
            resource["files"] = serde_json::json!(files);
        }
        resource
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BranchAttachment {
    pub scope: String,
    pub base: String,
    pub uri: String,
    pub text: String,
}

impl BranchAttachment {
    pub fn label(&self) -> String {
        let count = self
            .text
            .lines()
            .filter(|line| line.starts_with("diff --git "))
            .count();
        let base = &self.base;
        match count {
            0 => format!("Diff · {base}"),
            1 => format!("Diff · {base} · 1 fichier"),
            _ => format!("Diff · {base} · {count} fichiers"),
        }
    }

    pub fn new(scope: String, base: String, text: String) -> Result<Self> {
        ensure!(
            !base.is_empty() && base.len() <= 1024 && !base.chars().any(char::is_control),
            "Branche incorrecte"
        );
        ensure!(
            !text.trim().is_empty() && text.len() <= crate::agent_review::MAX_BYTES,
            "Diff vide ou supérieur à 32 Kio"
        );
        let mut uri = url::Url::parse("zed:///agent/git-diff")?;
        uri.query_pairs_mut().append_pair("base", &base);
        Ok(Self {
            scope,
            base,
            uri: uri.into(),
            text,
        })
    }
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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DiagnosticAttachment {
    pub stamp: [u8; 32],
    pub text: String,
    pub errors: usize,
    pub warnings: usize,
    pub partial: bool,
}

impl DiagnosticAttachment {
    pub fn label(&self) -> String {
        let mut counts = Vec::new();
        for (n, title) in [(self.errors, "erreur"), (self.warnings, "avertissement")] {
            if n > 0 {
                counts.push(format!("{n} {title}{}", if n > 1 { "s" } else { "" }));
            }
        }
        format!(
            "{}{}",
            counts.join(" · "),
            if self.partial { " · partiel" } else { "" }
        )
    }
}

#[derive(serde::Deserialize, Debug)]
pub struct Excerpt {
    pub first: u32,
    pub text: String,
}

pub struct Issue {
    pub path: String,
    pub language: String,
    pub line: u32,
    pub excerpt: Excerpt,
    pub message: String,
    pub warning: bool,
}

#[derive(Default)]
pub struct DiagnosticSet {
    pub stamp: [u8; 32],
    pub issues: Vec<Issue>,
    pub partial: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Levels {
    Errors,
    Warnings,
    Both,
}

impl DiagnosticSet {
    pub fn counts(&self) -> (usize, usize) {
        let warnings = self.issues.iter().filter(|i| i.warning).count();
        (self.issues.len() - warnings, warnings)
    }

    pub fn attachment(&self, levels: Levels) -> Result<DiagnosticAttachment> {
        use std::fmt::Write;
        let (mut errors, mut warnings) = self.counts();
        let mut summary = Vec::new();
        if levels == Levels::Errors {
            warnings = 0;
        }
        if levels == Levels::Warnings {
            errors = 0;
        }
        if errors > 0 {
            summary.push(format!("{errors} errors"));
        }
        if warnings > 0 {
            summary.push(format!("{warnings} warnings"));
        }
        ensure!(!summary.is_empty(), "Aucun diagnostic de ce niveau");
        let mut text = format!("Diagnostics: {}\ndiagnostics\n", summary.join(", "));
        if self.partial {
            text.push_str("Partial results\n");
        }
        let mut last = None;
        for i in &self.issues {
            if (i.warning && warnings == 0) || (!i.warning && errors == 0) {
                continue;
            }
            if last != Some(&i.path) {
                writeln!(text, "{}", i.path)?;
                last = Some(&i.path);
            }
            ensure!(
                i.excerpt.first > 0 && i.line >= i.excerpt.first && i.line - i.excerpt.first <= 2,
                "Position du diagnostic invalide"
            );
            let kind = if i.warning { "warning" } else { "error" };
            let msg: String = i.message.chars().take(2000).collect();
            // Keep a literal Markdown fence inside the excerpt.
            let fence = "\x60".repeat(
                i.excerpt
                    .text
                    .split(|c| c != '\x60')
                    .map(str::len)
                    .max()
                    .unwrap_or_default()
                    .saturating_add(1)
                    .max(3),
            );
            writeln!(text, "{fence}{}", i.language)?;
            let mut found = false;
            for (j, line) in i.excerpt.text.split('\n').enumerate() {
                writeln!(text, "{line}")?;
                if j == (i.line - i.excerpt.first) as usize {
                    found = true;
                    let prefix = format!(" {kind}: ");
                    let indent = format!("\n//{}", " ".repeat(prefix.len()));
                    writeln!(text, "//{prefix}{}", msg.replace('\n', &indent))?;
                }
            }
            ensure!(found, "Extrait de diagnostic incomplet");
            writeln!(text, "{fence}")?;
            ensure!(
                text.len() <= crate::agent_review::MAX_BYTES,
                "Diagnostics trop longs · 32 Kio maximum"
            );
        }
        Ok(DiagnosticAttachment {
            stamp: self.stamp,
            text,
            errors,
            warnings,
            partial: self.partial,
        })
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    fn issue(warning: bool) -> Issue {
        Issue {
            path: if warning { "old.py" } else { "app.py" }.into(),
            language: "python".into(),
            line: 4,
            excerpt: Excerpt {
                first: 2,
                text: "# 🦀\n# line\nn = 'abc'\n# last".into(),
            },
            message: "type\nnext".into(),
            warning,
        }
    }
    #[test]
    fn diagnostic_levels_and_message_alignment() -> Result<()> {
        let set = DiagnosticSet {
            issues: vec![issue(false), issue(true)],
            ..Default::default()
        };
        let errors = set.attachment(Levels::Errors)?;
        assert_eq!(
            errors.text,
            "Diagnostics: 1 errors\ndiagnostics\napp.py\n\x60\x60\x60python\n# 🦀\n# line\nn = 'abc'\n// error: type\n//        next\n# last\n\x60\x60\x60\n"
        );
        assert!(!set.attachment(Levels::Warnings)?.text.contains("app.py"));
        assert_eq!(
            set.attachment(Levels::Both)?.label(),
            "1 erreur · 1 avertissement"
        );
        Ok(())
    }
    #[test]
    fn diagnostic_empty_oversize_and_malformed_rejected() {
        let mut set = DiagnosticSet::default();
        assert!(set.attachment(Levels::Errors).is_err());
        let mut x = issue(false);
        x.line = 8;
        set.issues.push(x);
        assert!(set.attachment(Levels::Both).is_err());
        set.issues[0].line = 2;
        set.issues[0].excerpt.text = "x".repeat(32768);
        assert!(set.attachment(Levels::Both).is_err());
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThreadAttachment {
    pub scope: String,
    pub id: String,
    pub revision: i64,
    pub title: String,
    pub text: String,
}
impl ThreadAttachment {
    pub fn from_summary(source: &crate::thread_store::Transcript, summary: String) -> Result<Self> {
        ensure!(!summary.trim().is_empty(), "Résumé vide");
        let text = format!("Thread: {}\n{}\n", source.title, summary.trim());
        ensure!(
            text.len() <= crate::agent_review::MAX_BYTES,
            "Résumé trop long (32 Kio)"
        );
        Ok(Self {
            scope: source.scope.clone(),
            id: source.id.clone(),
            revision: source.revision,
            title: source.title.clone(),
            text,
        })
    }
}
impl Sources {
    pub fn extra_bytes(&self) -> usize {
        self.directories
            .iter()
            .map(DirectoryAttachment::bytes)
            .sum::<usize>()
            + self
                .symbols
                .iter()
                .map(SymbolAttachment::bytes)
                .sum::<usize>()
            + self.threads.iter().map(|t| t.text.len()).sum::<usize>()
            + self.diagnostics.as_ref().map_or(0, |d| d.text.len())
            + self.branch.as_ref().map_or(0, |patch| patch.text.len())
    }
    pub fn check_threads(&self, scope: &str, current: &str) -> Result<()> {
        for (index, t) in self.threads.iter().enumerate() {
            ensure!(
                t.scope == scope,
                "Destination modifiée · retirez les résumés"
            );
            ensure!(
                t.id != current && self.threads[..index].iter().all(|other| other.id != t.id),
                "Fil déjà inclus"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn mention_scope_deduplication_and_size() -> Result<()> {
    let source = crate::thread_store::Transcript {
        id: "one".into(),
        scope: "here".into(),
        revision: 1,
        title: "Contexte".into(),
        turns: vec![],
    };
    let mut sources = Sources::default();
    assert!(ThreadAttachment::from_summary(&source, " ".into()).is_err());
    assert!(
        ThreadAttachment::from_summary(&source, "a".repeat(crate::agent_review::MAX_BYTES))
            .is_err()
    );
    let attachment = ThreadAttachment::from_summary(&source, "Résumé 🦀".into())?;
    sources.threads.push(attachment.clone());
    assert_eq!(sources.extra_bytes(), "Thread: Contexte\nRésumé 🦀\n".len());
    sources.check_threads("here", "two")?;
    assert!(sources.check_threads("away", "two").is_err());
    assert!(sources.check_threads("here", "one").is_err());
    sources.threads.push(attachment);
    assert!(sources.check_threads("here", "two").is_err());
    Ok(())
}

#[cfg(test)]
#[test]
fn directory_snapshot_is_scoped_sorted_and_private() -> Result<()> {
    let make = |files| DirectoryAttachment::new("hidden-scope".into(), "src".into(), files, 0);
    let link = make(None)?;
    assert_eq!(link.resource(), serde_json::json!({"directory":"src/"}));
    let full = make(Some(vec![
        ("src/z".into(), "🦀".into()),
        ("src/a".into(), "x".into()),
    ]))?;
    assert_eq!(
        full.resource(),
        serde_json::json!({"directory":"src/", "files":[{"path":"src/a","text":"x"},{"path":"src/z","text":"🦀"}]})
    );
    let mut sources = Sources::default();
    sources.directories.push(full);
    assert_eq!(sources.extra_bytes(), "src/src/axsrc/z🦀".len());
    for name in ["src2/other", "src/.env", "src/../file", "src/secret.key"] {
        assert!(make(Some(vec![(name.into(), "x".into())])).is_err());
    }
    assert!(
        make(Some(vec![(
            "src/a".into(),
            "x".repeat(crate::agent_review::MAX_BYTES)
        )]))
        .is_err()
    );
    assert!(make(Some(vec![("src/a".into(), "a".into()); 2])).is_err());
    Ok(())
}

#[cfg(test)]
#[test]
fn symbol_excerpt_keeps_whole_lines_and_exact_utf8_boundaries() -> Result<()> {
    let source = "🦀 private\n    def café():\n        return 2  # ok\nprivate_after";
    let start = source.find("def").context("start")?;
    let end = source.find("private_after").context("end")?;
    let pick = |path: &str, range| {
        SymbolAttachment::from_range("private".into(), path.into(), "café".into(), source, range)
    };
    let excerpt = pick("one.py", start..end)?;
    assert_eq!(excerpt, pick("one.py", start..end - 7)?);
    assert_eq!(
        excerpt.resource(),
        serde_json::json!({"path":"one.py","symbol":"café","start_line":2,"end_line":3,"text":"    def café():\n        return 2  # ok\n"})
    );
    assert_eq!(pick("one.py", end..source.len())?.last, 4);
    for range in [start..start, 1..end, start..source.len() + 1] {
        assert!(pick("one.py", range).is_err());
    }
    for path in ["../one.py", ".private/one.py", "one.key"] {
        assert!(pick(path, start..end).is_err());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn symbol_budget_and_identity_distinguish_overloads() -> Result<()> {
    let mut sources = Sources::default();
    let pick = |text: &str, start| {
        SymbolAttachment::from_range(
            "scope".into(),
            "lib.rs".into(),
            "run".into(),
            text,
            start..start + 1,
        )
    };
    let first = pick("first\nsecond", 0)?;
    let next = pick("first\nsecond", 6)?;
    assert!(!first.same_location(&next));
    assert!(first.same_location(&pick("replacement", 0)?));
    sources.symbols.extend([first, next]);
    assert_eq!(
        sources.extra_bytes(),
        "lib.rsrunfirst\nlib.rsrunsecond".len()
    );
    assert!(pick(&"x".repeat(crate::agent_review::MAX_BYTES), 0).is_err());
    Ok(())
}
