//! Text-only, read-only project tools. Parsing a model message never performs I/O.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt::Write;

pub const MAX_CALLS: usize = 4;
pub const MAX_RESULT: usize = 8192;

/// The same allowlist drives both the advertised schemas and incoming call validation.
#[derive(Clone, Default)]
pub struct Allowed(std::collections::BTreeSet<String>);
impl Allowed {
    pub fn from_profile(permitted: impl Fn(&str) -> bool) -> Self {
        Self(
            schemas()
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|s| s["function"]["name"].as_str())
                .filter(|name| permitted(name))
                .map(str::to_owned)
                .collect(),
        )
    }
    pub fn enabled(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn schemas(&self) -> Value {
        let mut tools = schemas();
        tools.as_array_mut().unwrap().retain(|t| {
            t["function"]["name"]
                .as_str()
                .is_some_and(|name| self.0.contains(name))
        });
        tools
    }
    pub fn check(&self, call: &Call) -> Result<()> {
        ensure!(
            self.enabled(),
            "Les outils de lecture sont désactivés pour ce fil"
        );
        ensure!(
            self.0.contains(&call.name),
            "Outil indisponible avec ce profil · {}",
            call.name
        );
        Ok(())
    }
}

pub fn schemas() -> Value {
    json!([
        {"type":"function","function":{"name":"find_path","description":"Find visible project files and directories by glob, e.g. **/*.rs. Up to 50 paths per page. Requires user approval.",
            "parameters":{"type":"object","properties":{"glob":{"type":"string","maxLength":1024},"offset":{"type":"integer","minimum":0,"maximum":10000}},"required":["glob"],"additionalProperties":false}}},
        {"type":"function","function":{"name":"grep","description":"Search visible project text by regex, including open buffers. Default case-insensitive. Up to 20 excerpts per page. Requires user approval.",
            "parameters":{"type":"object","properties":{"regex":{"type":"string","maxLength":1024},"include_pattern":{"type":"string"},"offset":{"type":"integer","minimum":0,"maximum":500},"case_sensitive":{"type":"boolean"},"context_lines":{"type":"integer","minimum":0,"maximum":100},"max_ancestor_lines":{"type":"integer","minimum":0,"maximum":100}},"required":["regex"],"additionalProperties":false}}},
        {"type":"function","function":{"name":"list_directory","description":"List a directory relative to this project. Use . for its root. Requests require user approval.",
            "parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}}},
        {"type":"function","function":{"name":"read_file","description":"Read project text by relative path, optionally selecting inclusive 1-based lines. Requires user approval.",
            "parameters":{"type":"object","properties":{"path":{"type":"string"},"start_line":{"type":"integer","minimum":1},"end_line":{"type":"integer","minimum":1}},"required":["path"],"additionalProperties":false}}}
    ])
}

#[derive(Default, Debug)]
pub struct Fragments {
    id: String,
    name: String,
    arguments: String,
    function: bool,
    started: bool,
}
impl Fragments {
    pub fn push(&mut self, calls: &Value, stream: bool) -> Result<()> {
        let calls = calls.as_array().context("Appel d’outil invalide")?;
        ensure!(calls.len() == 1, "Un seul outil à la fois");
        let call = &calls[0];
        ensure!(
            call.is_object()
                && (call["index"].as_u64() == Some(0) || (!stream && call["index"].is_null())),
            "Index d’outil invalide"
        );
        self.started = true;
        if !call["id"].is_null() {
            ensure!(self.id.is_empty(), "Identifiant d’outil répété");
            self.id = call["id"]
                .as_str()
                .context("Identifiant invalide")?
                .to_owned();
            ensure!(
                !self.id.is_empty()
                    && self.id.len() <= 128
                    && self
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)),
                "Identifiant d’outil invalide"
            );
        }
        if !call["type"].is_null() {
            ensure!(call["type"] == "function", "Type d’outil inconnu");
            self.function = true;
        }
        let fun = &call["function"];
        ensure!(fun.is_object(), "Fonction manquante");
        for (field, buffer, limit) in [
            ("name", &mut self.name, 64),
            ("arguments", &mut self.arguments, 4096),
        ] {
            if !fun[field].is_null() {
                let piece = fun[field].as_str().context("Fragment d’outil invalide")?;
                ensure!(
                    buffer.len() + piece.len() <= limit,
                    "Appel d’outil trop long"
                );
                buffer.push_str(piece);
            }
        }
        Ok(())
    }

    pub fn finish(self, tool_end: bool) -> Result<Option<Call>> {
        ensure!(self.started == tool_end, "Fin d’appel d’outil incohérente");
        if !tool_end {
            return Ok(None);
        }
        ensure!(
            self.function && !self.id.is_empty(),
            "Appel d’outil incomplet"
        );
        let query = Query::parse(&self.name, &self.arguments)?;
        Ok(Some(Call {
            id: self.id,
            name: self.name,
            arguments: self.arguments,
            query,
        }))
    }
}

#[derive(Debug)]
pub struct Call {
    pub id: String,
    name: String,
    arguments: String,
    pub query: Query,
}
impl Call {
    pub fn assistant(&self, text: &str) -> Value {
        json!({"role":"assistant","content":text,"tool_calls":[{"id":self.id,"type":"function","function":{"name":self.name,"arguments":self.arguments}}]})
    }
}

#[derive(Debug, Clone)]
pub enum Query {
    Search(crate::agent_search::Search),
    List { path: String },
    Read { path: String, start: u32, end: u32 },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    path: String,
    start_line: Option<u32>,
    end_line: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    path: String,
}

pub fn permitted(path: &str) -> bool {
    !path.is_empty() && path.len()<=1024 && path.split('/').all(|name|{
        let lower=name.to_ascii_lowercase();
        !matches!(lower.as_str(),"secrets.yml"|"thumbs.db"|"cvs")
        && ![".pem",".key",".cert",".crt"].iter().any(|suffix|lower.ends_with(suffix))
        && !name.is_empty() && name.len()<=200 && !name.starts_with('.') && name.trim()==name
        && !name.contains(['\\',':']) && !name.chars().any(|c|c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'..='\u{200f}'|'\u{feff}'))
    })
}

impl Query {
    fn parse(name: &str, args: &str) -> Result<Self> {
        match name {
            "grep" | "find_path" => Ok(Self::Search(crate::agent_search::Search::parse(
                name, args,
            )?)),
            "list_directory" => {
                let ListArgs { path } = serde_json::from_str(args).context("Dossier invalide")?;
                ensure!(path == "." || permitted(&path), "Dossier hors périmètre");
                Ok(Self::List {
                    path: if path == "." { String::new() } else { path },
                })
            }
            "read_file" => {
                let ReadArgs {
                    path,
                    start_line,
                    end_line,
                } = serde_json::from_str(args).context("Fichier invalide")?;
                ensure!(permitted(&path), "Fichier hors périmètre");
                let start = start_line.unwrap_or(1);
                let end = end_line.unwrap_or(u32::MAX);
                ensure!(start > 0 && end >= start, "Plage de lignes invalide");
                Ok(Self::Read { path, start, end })
            }
            _ => anyhow::bail!("Outil non autorisé"),
        }
    }

    pub fn path(&self) -> &str {
        match self {
            Self::Search(_) => "",
            Self::List { path } | Self::Read { path, .. } => path,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Search(search) => search.label(),
            Self::List { path } => format!(
                "Lister {}",
                if path.is_empty() { "la racine" } else { path }
            ),
            Self::Read { path, start, end } if start == end => {
                format!("Lire {path} · ligne {start}")
            }
            Self::Read { path, start, end } if *end == u32::MAX => {
                format!("Lire {path} dès la ligne {start}")
            }
            Self::Read { path, start, end } => format!("Lire {path} · lignes {start} à {end}"),
        }
    }
}

pub fn lines(text: &str, start: u32, end: u32) -> Result<String> {
    ensure!(!text.contains('\0'), "Fichier binaire");
    let mut result = String::new();
    for (index, line) in text
        .lines()
        .enumerate()
        .skip((start - 1) as usize)
        .take((end - start + 1) as usize)
    {
        ensure!(
            result.len() + line.len() + 15 <= MAX_RESULT,
            "Sélection trop longue · demandez moins de lignes"
        );
        writeln!(result, "{:>6}\t{}", index + 1, line)?;
    }
    ensure!(!result.is_empty(), "Plage vide");
    Ok(result)
}

pub fn listing(entries: impl Iterator<Item = (String, bool)>) -> Result<String> {
    let mut out = String::new();
    for (name, folder) in entries.filter(|(name, _)| permitted(name) && !name.contains('/')) {
        if out.len() + name.len() + 32 > MAX_RESULT {
            out.push_str("[liste tronquée]\n");
            break;
        }
        writeln!(out, "{name}{}", if folder { "/" } else { "" })?;
    }
    if out.is_empty() {
        out.push_str("[aucune entrée visible]")
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_enforces_inbound_and_outbound_tools() -> Result<()> {
        let allowed =
            Allowed::from_profile(|name| matches!(name, "grep" | "find_path" | "terminal"));
        let schemas = allowed.schemas();
        assert_eq!(schemas.as_array().unwrap().len(), 2);
        for name in ["grep", "find_path", "list_directory", "read_file"] {
            let args = match name {
                "grep" => r#"{"regex":"src"}"#,
                "find_path" => r#"{"glob":"src"}"#,
                _ => r#"{"path":"src"}"#,
            };
            let mut input = Fragments::default();
            input.push(&json!([{"id":"call1","type":"function","function":{"name":name,"arguments":args}}]),false)?;
            let call = input.finish(true)?.unwrap();
            assert_eq!(
                allowed.check(&call).is_ok(),
                matches!(name, "grep" | "find_path")
            );
            assert!(Allowed::default().check(&call).is_err());
        }
        Ok(())
    }
    #[test]
    fn advertised_tools_and_preview_labels() -> Result<()> {
        let tools = schemas();
        let tools = tools.as_array().unwrap();
        assert_eq!(tools.len(), 4);
        // Initial turn with four earlier exchanges and two messages per call.
        assert!(10 + 2 * MAX_CALLS <= 18);
        for t in tools {
            let f = &t["function"];
            assert_eq!(f["parameters"]["additionalProperties"], false);
            let key = f["parameters"]["required"][0].as_str().unwrap();
            let query = Query::parse(
                f["name"].as_str().unwrap(),
                &json!({(key):"src"}).to_string(),
            )?;
            assert!(query.label().contains("src"));
        }
        let query = Query::parse(
            "read_file",
            r#"{"path":"src/a","start_line":7,"end_line":7}"#,
        )?;
        assert_eq!(query.label(), "Lire src/a · ligne 7");
        Ok(())
    }

    #[test]
    fn bounded_project_paths() {
        for path in [
            "",
            "/",
            "~/.ssh/config",
            "../lib",
            "x/./y",
            ".env",
            "src/.git/config",
            "x//y",
            "/var/log",
            "a\\b",
            "x\u{202e}exe",
            "a\n.txt",
            "C:/temp",
        ] {
            let args = json!({"path":path}).to_string();
            assert!(Query::parse("read_file", &args).is_err());
            assert!(Query::parse("list_directory", &args).is_err());
        }
        assert_eq!(
            Query::parse("list_directory", r#"{"path":"."}"#)
                .unwrap()
                .path(),
            ""
        );
        assert!(Query::parse("terminal", r#"{"path":"a"}"#).is_err());
        for args in [
            r#"{"path":"a","path":"b"}"#,
            r#"{"path":"a","command":"x"}"#,
            r#"{"path":"a","start_line":0}"#,
            r#"{"path":"a","start_line":3,"end_line":2}"#,
        ] {
            assert!(Query::parse("read_file", args).is_err());
        }
    }
    #[test]
    fn visible_output_matches_approved_range() -> Result<()> {
        assert_eq!(
            lines("secret\r\ncafé 🦀\r\nsecret", 2, 2)?,
            "     2\tcafé 🦀\n"
        );
        assert!(lines("abc", 2, 2).is_err());
        assert!(lines(&"a".repeat(MAX_RESULT), 1, u32::MAX).is_err());
        let visible = listing(
            [("src", true), (".env", false), ("é.txt", false)]
                .into_iter()
                .map(|(s, b)| (s.into(), b)),
        )?;
        assert_eq!(visible, "src/\né.txt\n");
        assert!(listing((0..4000).map(|i| (i.to_string(), false)))?.len() <= MAX_RESULT);
        Ok(())
    }
}
