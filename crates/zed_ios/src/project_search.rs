use anyhow::{Context, Result, ensure};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use regex::{Regex, RegexBuilder};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default, Clone)]
pub struct Query {
    pub text: String,
    pub replacement: Option<String>,
    pub filters: String,
    // Project panel scope is literal. Commas and glob syntax belong to filenames.
    pub directory: String,
    pub regex: bool,
    pub case: bool,
    pub word: bool,
    pub ignored: bool,
}

enum SearchMode {
    Text(Regex),
    Paths,
    Directory {
        include_text: bool,
    },
    #[cfg(target_os = "ios")]
    Sources {
        html: bool,
        toml: bool,
        agent: bool,
    },
}

pub struct Plan {
    mode: SearchMode,
    include: Gitignore,
    exclude: Gitignore,
    agent_filter: Option<crate::agent_search::Filter>,
    pub query: Query,
    pub buffers: BTreeMap<String, String>,
    pub cancelled: Arc<AtomicBool>,
}

#[derive(Clone, serde::Deserialize)]
pub struct Edit {
    pub prefix: String,
    pub suffix: String,
    pub before: String,
    pub after: String,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Clone)]
pub struct Hit {
    pub edit: Option<Edit>,
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub preview: String,
    pub range: Range<usize>,
    pub hash: [u8; 32],
}

#[derive(Default)]
pub struct Report {
    pub paths: Vec<String>,
    pub sources: Vec<(String, String)>,
    pub hits: Vec<Hit>,
    source_bytes: usize,
    pub skipped: usize,
    pub scanned: usize,
    pub truncated: bool,
}

const LIMIT: usize = 500;

pub fn hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

impl Query {
    pub fn compile(self, buffers: BTreeMap<String, String>) -> Result<Plan> {
        ensure!(
            !self.text.is_empty() && self.text.len() <= 1024,
            "Saisissez un motif de 1 à 1 024 octets"
        );
        ensure!(self.filters.len() <= 1024, "Filtres trop longs");
        ensure!(
            self.replacement
                .as_ref()
                .is_none_or(|value| value.len() <= 1024 && !value.contains(['\0', '\r', '\n'])),
            "Remplacement invalide ou trop long"
        );
        let mut pattern = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        if self.word {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        let pattern = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .size_limit(4 * 1024 * 1024)
            .build()
            .context("Expression régulière incorrecte ou trop complexe")?;
        let mut include = GitignoreBuilder::new("");
        let mut exclude = GitignoreBuilder::new("");
        for filter in self
            .filters
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (builder, line) = match filter.strip_prefix('!') {
                Some(line) => (&mut exclude, line.trim()),
                None => (&mut include, filter),
            };
            ensure!(
                !line.is_empty() && !line.starts_with(['!', '#']),
                "Filtre incorrect"
            );
            builder.add_line(None, line)?;
        }
        Ok(Plan {
            mode: SearchMode::Text(pattern),
            agent_filter: None,
            include: include.build()?,
            exclude: exclude.build()?,
            query: self,
            buffers,
            cancelled: Default::default(),
        })
    }
}

impl Plan {
    pub fn file_names(ignored: bool, cancelled: Arc<AtomicBool>) -> Self {
        Self {
            mode: SearchMode::Paths,
            agent_filter: None,
            include: Gitignore::empty(),
            exclude: Gitignore::empty(),
            query: Query {
                ignored,
                ..Default::default()
            },
            buffers: Default::default(),
            cancelled,
        }
    }

    #[cfg(target_os = "ios")]
    pub fn symbols(html: bool, toml: bool, agent: bool, cancelled: Arc<AtomicBool>) -> Self {
        Self {
            mode: SearchMode::Sources { html, toml, agent },
            ..Self::file_names(false, cancelled)
        }
    }

    pub fn directory(
        directory: String,
        include_text: bool,
        buffers: BTreeMap<String, String>,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        let mut plan = Self::file_names(false, cancelled);
        plan.mode = SearchMode::Directory { include_text };
        plan.query.directory = directory;
        plan.buffers = buffers;
        plan
    }

    pub fn for_agent(mut self, filter: crate::agent_search::Filter) -> Self {
        self.agent_filter = Some(filter);
        self
    }

    fn accepts(&self, path: &str, folder: bool) -> bool {
        let root = &self.query.directory;
        if !root.is_empty() {
            let below =
                |p: &str, dir: &str| p.strip_prefix(dir).is_some_and(|s| s.starts_with('/'));
            if !below(path, root) && !(folder && (path == root || below(root, path))) {
                return false;
            }
        }
        #[cfg(target_os = "ios")]
        if matches!(self.mode, SearchMode::Sources { agent: true, .. }) {
            return crate::agent_tools::permitted(path);
        }
        if matches!(self.mode, SearchMode::Directory { .. }) {
            return crate::agent_tools::permitted(path);
        }
        if let Some(filter) = &self.agent_filter {
            return crate::agent_tools::permitted(path) && (folder || filter.matches(path));
        }
        !self
            .exclude
            .matched_path_or_any_parents(path, folder)
            .is_ignore()
            && (folder
                || self.include.is_empty()
                || self
                    .include
                    .matched_path_or_any_parents(path, false)
                    .is_ignore())
    }

    fn collect(&self, path: &str, text: &str, report: &mut Report) -> Result<()> {
        let before = report.hits.len();
        self.collect_hits(path, text, report)?;
        // Keep exactly the snapshot searched, even if an SSH file changes
        // before the user reviews the lines around a hit.
        if self.agent_filter.is_some() && report.hits.len() > before {
            if report.source_bytes + text.len() > 16 * 1024 * 1024 {
                report.hits.truncate(before);
                report.truncated = true;
            } else {
                report.sources.push((path.to_owned(), text.to_owned()));
                report.source_bytes += text.len();
            }
        }
        Ok(())
    }

    fn collect_hits(&self, path: &str, text: &str, report: &mut Report) -> Result<()> {
        report.scanned += 1;
        let pattern = match &self.mode {
            SearchMode::Text(pattern) => pattern,
            #[cfg(target_os = "ios")]
            SearchMode::Sources { .. } => {
                report.sources.push((path.to_owned(), text.to_owned()));
                return Ok(());
            }
            SearchMode::Directory { include_text: true } => {
                report.source_bytes += path.len() + text.len();
                ensure!(
                    report.source_bytes <= crate::agent_review::MAX_BYTES,
                    "Dossier supérieur à 32 Kio · choisissez un sous-dossier ou le chemin seul"
                );
                report.sources.push((path.to_owned(), text.to_owned()));
                return Ok(());
            }
            SearchMode::Directory {
                include_text: false,
            }
            | SearchMode::Paths => anyhow::bail!("Recherche par nom sans lecture de fichier"),
        };
        let mut cursor = 0;
        let mut line = 1;
        let mut column = 1;
        let digest = std::cell::OnceCell::new();
        for (index, captures) in pattern.captures_iter(text).enumerate() {
            let found = captures.get(0).context("Correspondance absente")?;
            if self.cancelled.load(Ordering::Relaxed)
                || report.hits.len() >= LIMIT
                || index >= 10000
            {
                report.truncated = true;
                return Ok(());
            }
            for character in text[cursor..found.start()].chars() {
                if character == '\n' {
                    line += 1;
                    column = 1;
                } else {
                    column += 1;
                }
            }
            cursor = found.start();
            let start = text[..cursor]
                .chars()
                .rev()
                .take(35)
                .take_while(|c| *c != '\n')
                .map(char::len_utf8)
                .sum::<usize>();
            let preview = text[cursor - start..]
                .chars()
                .take(130)
                .take_while(|c| *c != '\n')
                .collect::<String>();
            let edit = if let Some(value) = &self.query.replacement {
                ensure!(
                    found.len() <= 4096,
                    "Correspondance trop longue pour l’aperçu"
                );
                let mut after = String::new();
                if self.query.regex {
                    captures.expand(value, &mut after);
                } else {
                    after.push_str(value);
                }
                ensure!(after.len() <= 4096, "Texte de remplacement trop long");
                if after == found.as_str() {
                    continue;
                }
                Some(Edit {
                    prefix: text[cursor - start..cursor].to_owned(),
                    suffix: text[found.end()..]
                        .chars()
                        .take(35)
                        .take_while(|c| *c != '\n')
                        .collect(),
                    before: found.as_str().to_owned(),
                    after,
                    selected: true,
                })
            } else {
                None
            };
            report.hits.push(Hit {
                edit,
                path: path.to_owned(),
                line,
                column,
                preview: preview.trim().to_owned(),
                range: found.range(),
                hash: *digest.get_or_init(|| hash(text)),
            });
        }
        Ok(())
    }

    #[cfg(target_os = "ios")]
    pub async fn run(
        &self,
        list: impl AsyncFn(&str) -> Result<Vec<crate::storage::Entry>>,
        read: impl AsyncFn(&str) -> Result<String>,
    ) -> Result<Report> {
        use crate::storage::join;
        let mut report = Report::default();
        let mut folders = vec![(String::new(), Vec::<Arc<Gitignore>>::new())];
        let mut bytes = 0;
        let mut visited = 0;
        let started = std::time::Instant::now();
        'scan: while let Some((directory, mut rules)) = folders.pop() {
            ensure!(!self.cancelled.load(Ordering::Relaxed), "Recherche annulée");
            let entries = match list(&directory).await {
                Ok(entries) => entries,
                Err(error) if directory.is_empty() => return Err(error),
                Err(_) => {
                    report.skipped += 1;
                    continue;
                }
            };
            if !self.query.ignored {
                for name in [".gitignore", ".ignore"] {
                    if !entries.iter().any(|e| !e.folder && e.name == name) {
                        continue;
                    }
                    let path = join(&directory, name);
                    let source = match read(&path).await {
                        Ok(source) if source.len() <= 64 * 1024 => source,
                        _ => {
                            report.skipped += 1;
                            continue 'scan;
                        }
                    };
                    let mut builder = GitignoreBuilder::new(&directory);
                    for line in source.lines() {
                        builder
                            .add_line(None, line)
                            .context("Règle d’exclusion invalide")?;
                    }
                    rules.push(Arc::new(builder.build()?));
                }
            }
            for entry in entries {
                ensure!(!self.cancelled.load(Ordering::Relaxed), "Recherche annulée");
                visited += 1;
                if visited > 10000
                    || bytes >= 64 * 1024 * 1024
                    || report.truncated
                    || started.elapsed().as_secs() >= 15
                {
                    report.truncated = true;
                    break 'scan;
                }
                let path = join(&directory, &entry.name);
                if !self.accepts(&path, entry.folder)
                    || rules
                        .iter()
                        .rev()
                        .map(|rule| rule.matched(&path, entry.folder))
                        .find(|m| !m.is_none())
                        .is_some_and(|m| m.is_ignore())
                {
                    continue;
                }
                if entry.folder {
                    if folders.len() >= 2048 || path.len() > 4096 {
                        report.skipped += 1;
                        continue;
                    }
                    if matches!(
                        self.mode,
                        SearchMode::Directory {
                            include_text: false
                        }
                    ) || (matches!(self.mode, SearchMode::Paths)
                        && self.agent_filter.as_ref().is_some_and(|f| f.matches(&path)))
                    {
                        report.paths.push(format!("{path}/"));
                    }
                    folders.push((path, rules.clone()));
                    continue;
                }
                if let SearchMode::Sources { html, toml, .. } = self.mode {
                    if crate::languages::name(&path) == "Texte"
                        && !(html && crate::languages::is_html(&path))
                        && !(toml && crate::languages::is_toml(&path))
                    {
                        continue;
                    }
                    if report.sources.len() >= 1000 || bytes >= 16 * 1024 * 1024 {
                        report.truncated = true;
                        break 'scan;
                    }
                } else if matches!(
                    self.mode,
                    SearchMode::Paths
                        | SearchMode::Directory {
                            include_text: false
                        }
                ) {
                    report.paths.push(path);
                    continue;
                }
                if let Some(text) = self.buffers.get(&path) {
                    bytes += text.len();
                    self.collect(&path, text, &mut report)?;
                } else {
                    match read(&path).await {
                        Ok(mut text) => {
                            bytes += text.len();
                            language::LineEnding::normalize(&mut text);
                            self.collect(&path, &text, &mut report)?;
                        }
                        Err(_) => report.skipped += 1,
                    }
                }
            }
        }
        report
            .hits
            .sort_by(|a, b| a.path.cmp(&b.path).then(a.range.start.cmp(&b.range.start)));
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_context_uses_literal_scope_and_limits() -> Result<()> {
        let plan = Plan::directory(
            "src/[a]".into(),
            true,
            Default::default(),
            Default::default(),
        );
        assert!(plan.accepts("src", true));
        assert!(plan.accepts("src/[a]/one.py", false));
        for path in [
            "src/a/one.py",
            "src/[a]2/one.py",
            "src/[a]/.env",
            "src/[a]/key.pem",
            "src/[a]/../elsewhere",
        ] {
            assert!(!plan.accepts(path, false));
        }
        let mut report = Report::default();
        plan.collect("src/[a]/one.py", "🦀", &mut report)?;
        assert_eq!(report.sources, [("src/[a]/one.py".into(), "🦀".into())]);
        assert!(
            plan.collect(
                "src/[a]/two.py",
                &"X".repeat(crate::agent_review::MAX_BYTES),
                &mut report
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn directory_is_a_literal_subtree() -> Result<()> {
        let q = Query {
            text: "needle".into(),
            directory: "src/[a], !b".into(),
            filters: "*.rs, !generated/".into(),
            ..Default::default()
        };
        let plan = q.compile(Default::default())?;
        assert!(plan.accepts("src", true));
        assert!(plan.accepts("src/[a], !b", true));
        assert!(plan.accepts("src/[a], !b/lib/main.rs", false));
        assert!(!plan.accepts("src/[a], !b.md", false));
        assert!(!plan.accepts("src/[a], !b/generated/main.rs", false));
        assert!(!plan.accepts("src/[a], !b/lib/main.py", false));
        assert!(!plan.accepts("src/[a], !b2", true));
        assert!(!plan.accepts("src/a", true));
        assert!(!plan.accepts("other/src/[a], !b/other.rs", false));
        Ok(())
    }
    #[test]
    fn unicode_ranges_and_filters() -> Result<()> {
        let text = "🦀 caféine\nCAFÉ et café\n";
        let plan = Query {
            text: "café".into(),
            word: true,
            filters: "*.rs, !generated/, !src/vendor/**".into(),
            ..Default::default()
        }
        .compile(Default::default())?;
        assert!(plan.accepts("src/ui/lib.rs", false));
        assert!(!plan.accepts("generated/lib.rs", false));
        assert!(!plan.accepts("src/vendor/lib.rs", false));
        assert!(!plan.accepts("src/ui/main.py", false));
        let mut results = Report::default();
        plan.collect("src/ui/lib.rs", text, &mut results)?;
        assert_eq!(results.hits.len(), 2);
        let hit = &results.hits[0];
        assert_eq!(&text[hit.range.clone()], "CAFÉ");
        assert_eq!(hit.line, 2);
        assert_eq!(hit.column, 1);
        assert_eq!(results.hits[1].column, 9);
        assert_eq!(hit.path, "src/ui/lib.rs");
        assert_eq!(results.skipped, 0);
        assert!(results.paths.is_empty());
        assert!(plan.buffers.is_empty() && !plan.query.ignored);
        assert_eq!(hit.preview, "CAFÉ et café");
        assert_eq!(hit.hash, hash(text));
        assert_ne!(hit.hash, hash(&text.to_lowercase()));
        Ok(())
    }
    #[test]
    fn replacement_expands_only_regex_captures() -> Result<()> {
        for (regex, text, after) in [
            (true, r"(café) (\d+)", "42 · café"),
            (false, "café 42", "$2 · $1"),
        ] {
            let plan = Query {
                text: text.into(),
                regex,
                replacement: Some("$2 · $1".into()),
                ..Default::default()
            }
            .compile(Default::default())?;
            let mut result = Report::default();
            plan.collect("menu.rs", "🦀 café 42", &mut result)?;
            let edit = result.hits[0].edit.as_ref().context("preview")?;
            assert_eq!(edit.prefix, "🦀 ");
            assert_eq!(edit.suffix, "");
            ensure!(edit.selected && edit.before == "café 42" && edit.after == after);
        }
        Ok(())
    }

    #[test]
    fn regex_bounds_and_literal() -> Result<()> {
        let mut q = Query {
            text: "[".into(),
            regex: true,
            ..Default::default()
        };
        assert!(q.clone().compile(Default::default()).is_err());
        q.regex = false;
        let mut report = Report::default();
        q.compile(Default::default())?
            .collect("a", "[[", &mut report)?;
        assert_eq!(report.hits.len(), 2);
        let plan = Query {
            text: r"^a\d+".into(),
            regex: true,
            case: true,
            ..Default::default()
        }
        .compile(Default::default())?;
        let mut report = Report::default();
        plan.collect("b", &"a42\nA22\n".repeat(501), &mut report)?;
        assert!(report.truncated && report.hits.len() == 500);
        assert_eq!(report.hits[1].line, 3);
        Ok(())
    }
}

#[cfg(test)]
mod tool_search_tests {
    use super::*;
    use crate::agent_search::Search;
    #[test]
    fn scopes_filter_before_collecting_snapshots() -> Result<()> {
        let search = Search::parse(
            "grep",
            r#"{"regex":"résultat","include_pattern":"root/src/**/*.rs"}"#,
        )?;
        let plan = search.plan("root", Default::default(), Default::default())?;
        assert!(plan.accepts("src/ui/lib.rs", false));
        for p in [
            "src/ui/.cache/lib.rs",
            "src/a.ts",
            "other/a.rs",
            "src/keys.key",
        ] {
            assert!(!plan.accepts(p, false));
        }
        let mut report = Report::default();
        plan.collect("src/a.rs", "RÉSULTAT", &mut report)?;
        plan.collect("src/b.rs", "aucun", &mut report)?;
        assert_eq!(report.sources, vec![("src/a.rs".into(), "RÉSULTAT".into())]);
        let search = Search::parse("grep", r#"{"regex":"résultat","case_sensitive":true}"#)?;
        let plan = search.plan("root", Default::default(), Default::default())?;
        let mut report = Report::default();
        plan.collect("src/a.rs", "RÉSULTAT", &mut report)?;
        assert!(report.hits.is_empty());
        let search = Search::parse("find_path", r#"{"glob":"**/*.{rs,py}"}"#)?;
        let plan = search.plan("root", Default::default(), Default::default())?;
        assert!(plan.accepts("src/a.rs", false) && plan.accepts("main.py", false));
        assert!(!plan.accepts("src/a.md", false));
        Ok(())
    }
}
