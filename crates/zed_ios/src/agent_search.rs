//! Project tools share the Duo search traversal and desktop Zed's path matcher.
//! A page is an immutable, size-bounded preview. It never contains an absolute path.
use crate::{
    agent_tools,
    project_search::{self, Plan, Report},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::AtomicBool},
};
use util::paths::{PathMatcher, PathStyle};

const PATHS: usize = 50;
const MATCHES: usize = 20;
const PAGE_BYTES: usize = agent_tools::MAX_RESULT - 256;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Find {
    glob: String,
    #[serde(default)]
    offset: usize,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grep {
    regex: String,
    include_pattern: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default = "ancestor_limit")]
    max_ancestor_lines: u32,
    #[serde(default = "context_limit")]
    context_lines: u32,
}
fn ancestor_limit() -> u32 {
    10
}
fn context_limit() -> u32 {
    2
}

#[derive(Clone, Debug)]
pub enum Search {
    Find(Find),
    Grep(Grep),
}

pub struct Filter {
    matcher: PathMatcher,
    root: String,
}
impl Filter {
    pub fn matches(&self, path: &str) -> bool {
        self.matcher.is_match_std_path(path)
            || (!self.root.is_empty()
                && self
                    .matcher
                    .is_match_std_path(format!("{}/{path}", self.root)))
    }
}

fn validate_pattern(s: &str, glob: bool) -> Result<()> {
    ensure!(
        s.len() <= 1024
            && !s
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "Motif invalide ou trop long"
    );
    if glob {
        ensure!(
            !s.starts_with(['/', '~', '!'])
                && !s.contains('\\')
                && !s.split('/').any(|p| p == ".."),
            "Motif hors du projet"
        );
    }
    Ok(())
}

impl Search {
    pub fn parse(name: &str, args: &str) -> Result<Self> {
        match name {
            "find_path" => {
                let find: Find =
                    serde_json::from_str(args).context("Recherche de chemins invalide")?;
                validate_pattern(&find.glob, true)?;
                ensure!(find.offset <= 10000, "Décalage hors limite");
                Ok(Self::Find(find))
            }
            "grep" => {
                let grep: Grep =
                    serde_json::from_str(args).context("Recherche de code invalide")?;
                validate_pattern(&grep.regex, false)?;
                ensure!(
                    !grep.regex.is_empty()
                        && grep.offset <= 500
                        && grep.context_lines <= 100
                        && grep.max_ancestor_lines <= 100,
                    "Motif, contexte ou décalage hors limite"
                );
                if let Some(s) = &grep.include_pattern {
                    validate_pattern(s, true)?
                }
                Ok(Self::Grep(grep))
            }
            _ => anyhow::bail!("Outil inconnu"),
        }
    }

    pub fn label(&self) -> String {
        let (mut text, offset) = match self {
            Self::Find(f) => (
                format!(
                    "Chemins · {}",
                    if f.glob.is_empty() { "*" } else { &f.glob }
                ),
                f.offset,
            ),
            Self::Grep(g) => {
                let mut label = format!("Code · {}", g.regex);
                if let Some(glob) = &g.include_pattern {
                    label.push_str(&format!("\nFichiers · {glob}"))
                }
                if g.case_sensitive {
                    label.push_str("\nRespecter la casse")
                }
                (label, g.offset)
            }
        };
        if offset > 0 {
            text.push_str(&format!("\nÀ partir du résultat {}", offset + 1))
        }
        text
    }

    pub fn plan(
        &self,
        root: &str,
        buffers: BTreeMap<String, String>,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Plan> {
        let (glob, mut plan) = match self {
            Self::Find(f) => (f.glob.as_str(), Plan::file_names(false, cancelled.clone())),
            Self::Grep(g) => (
                g.include_pattern.as_deref().unwrap_or("*"),
                project_search::Query {
                    text: g.regex.clone(),
                    regex: true,
                    case: g.case_sensitive,
                    ..Default::default()
                }
                .compile(buffers)?,
            ),
        };
        plan.cancelled = cancelled;
        let matcher = PathMatcher::new([if glob.is_empty() { "*" } else { glob }], PathStyle::Unix)
            .context("Motif de fichiers incorrect")?;
        Ok(plan.for_agent(Filter {
            matcher,
            root: root.to_owned(),
        }))
    }
}

struct Page {
    body: String,
    count: usize,
    offset: usize,
    more: bool,
}
impl Page {
    fn new(offset: usize) -> Self {
        Self {
            body: String::new(),
            count: 0,
            offset,
            more: false,
        }
    }
    fn add(&mut self, entry: &str, limit: usize) -> bool {
        if self.count == limit || self.body.len() + entry.len() + 1 > PAGE_BYTES {
            self.more = true;
            return false;
        }
        self.body.push_str(entry);
        self.body.push('\n');
        self.count += 1;
        true
    }
    fn finish(self, report: &Report) -> Result<String> {
        ensure!(
            self.count > 0 || !self.more,
            "Extrait de plus de 8 Kio. Réduisez le contexte."
        );
        let mut header = match self.count {
            0 => "Aucun résultat sur cette page".into(),
            1 => format!("Résultat {}", self.offset + 1),
            n => format!("Résultats {} à {}", self.offset + 1, self.offset + n),
        };
        if self.more {
            header.push_str(&format!(" · suite offset={}", self.offset + self.count));
        }
        if report.skipped > 0 || report.truncated {
            header.push_str(" · recherche partielle");
        }
        Ok(format!("{header}\n{}", self.body))
    }
}
#[derive(Clone)]
pub struct Link {
    pub path: String,
    pub hit: Option<project_search::Hit>,
}
fn paths(find: &Find, mut report: Report) -> Result<(String, Vec<Link>)> {
    let mut links = Vec::new();
    report.paths.sort_unstable();
    report.paths.dedup();
    let mut page = Page::new(find.offset);
    for path in report
        .paths
        .iter()
        .filter(|path| agent_tools::permitted(path.trim_end_matches('/')))
        .skip(find.offset)
    {
        if !page.add(path, PATHS) {
            break;
        }
        if !path.ends_with('/') {
            links.push(Link {
                path: path.clone(),
                hit: None,
            })
        }
    }
    Ok((page.finish(&report)?, links))
}

#[derive(Debug)]
struct Span {
    start: u32,
    end: u32,
    symbols: String,
}
impl Span {
    fn around(
        g: &Grep,
        start: u32,
        end: u32,
        last: u32,
        ancestor: Option<(u32, u32)>,
        symbols: String,
    ) -> Self {
        if let Some((a, b)) = ancestor {
            let cap = b.min(a.saturating_add(g.max_ancestor_lines));
            if a <= start && cap >= end {
                return Self {
                    start: a,
                    end: cap,
                    symbols,
                };
            }
        }
        Self {
            start: start.saturating_sub(g.context_lines),
            end: last.min(end.saturating_add(g.context_lines)),
            symbols,
        }
    }
}
fn merge(spans: &mut Vec<Span>, item: Span) {
    if let Some(last) = spans.last_mut()
        && item.start <= last.end
    {
        last.start = last.start.min(item.start);
        last.end = last.end.max(item.end);
    } else {
        spans.push(item)
    }
}

fn excerpt(path: &str, span: &Span, snippet: &str) -> Result<String> {
    ensure!(
        snippet.len() <= PAGE_BYTES,
        "Extrait trop long. Réduisez le contexte."
    );
    let mut label = format!("L{}", span.start + 1);
    if span.start != span.end {
        label.push_str(&format!("-{}", span.end + 1));
    }
    let mut longest = 2;
    let mut run = 0;
    for c in snippet.bytes() {
        if c == 96 {
            run += 1;
            longest = longest.max(run)
        } else {
            run = 0
        }
    }
    let fence = char::from(96).to_string().repeat(longest + 1);
    Ok(format!(
        "## {path}\n### {}{label}\n{fence}\n{snippet}\n{fence}",
        span.symbols
    ))
}

/// Decode only the envelope generated by this module. Snippets may contain
/// arbitrary Markdown, including apparent headers, links and shorter fences.
pub struct GrepSection<'a> {
    pub path: &'a str,
    pub location: &'a str,
    pub code: String,
}
pub fn grep_sections(text: &str) -> Option<(&str, Vec<GrepSection<'_>>)> {
    let mut lines = text.lines();
    let heading = lines.next()?;
    let mut sections = Vec::new();
    while let Some(header) = lines.next() {
        let path = header.strip_prefix("## ")?;
        let location = lines.next()?.strip_prefix("### ")?;
        let fence = lines.next()?;
        if fence.len() < 3 || !fence.bytes().all(|c| c == 96) {
            return None;
        }
        let mut code = Vec::new();
        loop {
            let line = lines.next()?;
            if line == fence {
                break;
            }
            code.push(line);
        }
        sections.push(GrepSection {
            path,
            location,
            code: code.join("\n"),
        });
    }
    Some((heading, sections))
}

#[cfg(target_os = "ios")]
impl Search {
    pub async fn render(
        &self,
        mut report: Report,
        html: Option<Arc<language::Language>>,
        cancelled: Arc<AtomicBool>,
        cx: &mut gpui::AsyncApp,
    ) -> Result<(String, Vec<Link>)> {
        use std::sync::atomic::Ordering;
        let mut links = Vec::new();
        let executor = cx.background_executor().clone();
        let grep = match self {
            Self::Find(find) => {
                let find = find.clone();
                return executor.spawn(async move { paths(&find, report) }).await;
            }
            Self::Grep(g) => g,
        };
        let mut page = Page::new(grep.offset);
        let mut skip = grep.offset;
        let mut sources = std::mem::take(&mut report.sources);
        sources.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut hits = std::mem::take(&mut report.hits).into_iter().peekable();
        'files: for (path, text) in sources {
            ensure!(!cancelled.load(Ordering::Relaxed), "Recherche annulée");
            let mut offsets = Vec::new();
            while hits.peek().is_some_and(|h| h.path == path) {
                offsets.push(hits.next().unwrap());
            }
            if offsets.is_empty() {
                continue;
            }
            if page.count >= MATCHES {
                page.more = true;
                break;
            }
            let html = html.clone();
            let (path, rope, lang) = executor
                .spawn(async move {
                    let lang = if crate::languages::is_html(&path) {
                        html
                    } else {
                        crate::languages::prepare(&path).ok().flatten()
                    };
                    (path, language::Rope::from(text.as_str()), lang)
                })
                .await;
            let build =
                cx.update(|cx| language::Buffer::build_snapshot(rope, lang, None, None, cx));
            let g = grep.clone();
            let (path, groups) = executor
                .spawn(async move {
                    use language::Point;
                    let snapshot = build.await;
                    let mut spans = Vec::new();
                    let mut targets = Vec::new();
                    for hit in offsets {
                        let range = &hit.range;
                        let start = snapshot.offset_to_point(range.start);
                        let end = snapshot.offset_to_point(range.end);
                        let full = Point::new(start.row, 0)
                            ..Point::new(end.row, snapshot.line_len(end.row));
                        let ancestor = snapshot.syntax_ancestor(full).map(|node| {
                            (
                                snapshot.offset_to_point(node.start_byte()).row,
                                snapshot.offset_to_point(node.end_byte()).row,
                            )
                        });
                        let mut symbols = String::new();
                        for symbol in snapshot.symbols_containing(start, None) {
                            if symbols.len() + symbol.text.len() > 512 {
                                break;
                            }
                            symbols.push_str(&symbol.text);
                            symbols.push_str(" › ");
                        }
                        merge(
                            &mut spans,
                            Span::around(
                                &g,
                                start.row,
                                end.row,
                                snapshot.max_point().row,
                                ancestor,
                                symbols,
                            ),
                        );
                        if spans.len() > targets.len() {
                            targets.push(hit);
                        }
                    }
                    (path, (spans, targets, snapshot))
                })
                .await;
            let (spans, targets, snapshot) = groups;
            for (span, hit) in spans.into_iter().zip(targets) {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                if page.count >= MATCHES {
                    page.more = true;
                    break 'files;
                }
                let start = snapshot.point_to_offset(language::Point::new(span.start, 0));
                let end = snapshot
                    .point_to_offset(language::Point::new(span.end, snapshot.line_len(span.end)));
                if end - start > PAGE_BYTES {
                    page.more = true;
                    break 'files;
                }
                let snippet: String = snapshot.text_for_range(start..end).collect();
                if !page.add(&excerpt(&path, &span, &snippet)?, MATCHES) {
                    break 'files;
                }
                links.push(Link {
                    path: path.clone(),
                    hit: Some(hit),
                });
            }
        }
        Ok((page.finish(&report)?, links))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_card_grep_keeps_code_literal() {
        let snippet =
            "## fake\n### location\n\x60\x60\x60\n[doc](https://example.org)\n\x60\x60\x60";
        let fence = "\x60\x60\x60\x60";
        let text = format!(
            "Résultats 1 à 2\n## a.md\n### L1-5\n{fence}\n{snippet}\n{fence}\n## b.rs\n### L2\n{fence}\né\n{fence}\n"
        );
        let (header, sections) = grep_sections(&text).unwrap();
        assert_eq!(header, "Résultats 1 à 2");
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].code, snippet);
        assert_eq!(
            (
                sections[1].path,
                sections[1].location,
                sections[1].code.as_str()
            ),
            ("b.rs", "L2", "é")
        );
        assert!(grep_sections(text.trim_end_matches(['\n', '\x60'])).is_none());
        assert!(grep_sections("Résultat 1\n## f\n### L1\n---\nx\n---").is_none());
        assert!(
            grep_sections("Aucun résultat sur cette page\n")
                .unwrap()
                .1
                .is_empty()
        );
    }
    #[test]
    fn bounded_globs_and_arguments() -> Result<()> {
        for (name, args) in [
            ("find_path", r#"{"glob":"/tmp/*"}"#),
            ("find_path", r#"{"glob":"src/../*"}"#),
            ("find_path", r#"{"glob":"**","offset":10001}"#),
            ("grep", r#"{"regex":"abc","context_lines":101}"#),
            ("grep", r#"{"regex":"abc","include_ignored":true}"#),
            ("grep", r#"{"regex":""}"#),
        ] {
            assert!(Search::parse(name, args).is_err());
        }
        let search = Search::parse("grep", r#"{"regex":"[invalid"}"#)?;
        assert!(
            search
                .plan("root", Default::default(), Default::default())
                .is_err()
        );
        assert!(
            Search::parse("find_path", r#"{"glob":"[bad"}"#)?
                .plan("root", Default::default(), Default::default())
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn path_pages_hide_private_results() -> Result<()> {
        let mut report = Report::default();
        for n in (0..53).rev() {
            report.paths.push(format!("src/{n:02}.rs"));
        }
        for p in [
            "src/.env",
            "a.key",
            "x/secret.pem",
            "secrets.yml",
            "src/cert.crt",
            "CVS/x",
        ] {
            report.paths.push(p.into());
            assert!(!agent_tools::permitted(p));
        }
        let page = paths(
            &Find {
                glob: "*".into(),
                offset: 50,
            },
            report,
        )?;
        let (page, links) = page;
        assert!(links.len() == 3 && links[0].path == "src/50.rs" && links[0].hit.is_none());
        assert_eq!(page, "Résultats 51 à 53\nsrc/50.rs\nsrc/51.rs\nsrc/52.rs\n");
        let mut report = Report::default();
        report.paths = (0..51).map(|n| format!("a/{n:02}.txt")).collect();
        let page = paths(
            &Find {
                glob: "".into(),
                offset: 0,
            },
            report,
        )?;
        let (page, links) = page;
        assert_eq!(links.len(), 50);
        assert!(page.contains("suite offset=50") && page.ends_with("a/49.txt\n"));
        Ok(())
    }

    #[test]
    fn context_falls_back_and_merges() -> Result<()> {
        let Search::Grep(g) = Search::parse(
            "grep",
            r#"{"regex":"x","max_ancestor_lines":3,"context_lines":1}"#,
        )?
        else {
            unreachable!()
        };
        let mut spans = Vec::new();
        merge(
            &mut spans,
            Span::around(&g, 2, 2, 20, Some((1, 10)), "fn sample › ".into()),
        );
        merge(
            &mut spans,
            Span::around(&g, 5, 5, 20, Some((1, 10)), String::new()),
        );
        assert_eq!(spans.len(), 1);
        assert_eq!((spans[0].start, spans[0].end), (1, 6));
        let snippet = char::from(96).to_string().repeat(3);
        let rendered = excerpt("sample.rs", &spans[0], &snippet)?;
        assert!(rendered.contains("fn sample › L2-7"));
        assert!(rendered.ends_with(&char::from(96).to_string().repeat(4)));
        let mut page = Page::new(0);
        for _ in 0..20 {
            assert!(page.add(&rendered, MATCHES));
        }
        assert!(!page.add(&rendered, MATCHES));
        assert!(page.finish(&Report::default())?.contains("suite offset=20"));
        Ok(())
    }
}
