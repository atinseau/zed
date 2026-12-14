//! Native Taplo operations for the pinned Zed TOML extension.
use anyhow::{Result, ensure};
use logos::Logos;
use taplo::{
    dom::{Error, node::DomNode},
    formatter, parser,
    rowan::TextRange,
    syntax::SyntaxKind,
};

#[derive(Debug)]
pub struct Problem {
    pub label: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Default)]
pub struct Output {
    pub problems: Vec<Problem>,
    pub formatted: Option<String>,
}

// Taplo uses recursive descent for arrays and inline tables, then builds
// nested tables from dotted keys. Bound both before entering those paths.
// Its own lexer skips brackets and periods in strings and comments.
fn check_depth(source: &str) -> Result<()> {
    use SyntaxKind::*;
    let (mut depth, mut dots) = (0usize, 0usize);
    for token in SyntaxKind::lexer(source) {
        match token {
            BRACE_START | BRACKET_START => depth += 1,
            BRACE_END | BRACKET_END => depth = depth.saturating_sub(1),
            PERIOD => dots += 1,
            NEWLINE | EQ | COMMA => dots = 0,
            _ => {}
        }
        ensure!(depth <= 64 && dots <= 64, "Imbrication TOML trop profonde");
    }
    Ok(())
}

fn semantic(error: Error) -> (TextRange, String) {
    let range = match &error {
        Error::ConflictingKeys { key, other } => key
            .text_ranges()
            .chain(other.text_ranges())
            .max_by_key(|r| r.start()),
        Error::ExpectedTable { required_by, .. }
        | Error::ExpectedArrayOfTables { required_by, .. } => {
            required_by.syntax().map(|s| s.text_range())
        }
        Error::UnexpectedSyntax { syntax } | Error::InvalidEscapeSequence { string: syntax } => {
            Some(syntax.text_range())
        }
        Error::Query(_) => None,
    };
    let message = match error {
        Error::ConflictingKeys { key, .. } => format!("Clé déjà définie · {}", key.value()),
        Error::UnexpectedSyntax { .. } => "Syntaxe TOML inattendue".into(),
        _ => error.to_string(),
    };
    (range.unwrap_or_default(), message)
}

pub fn request(text: &str, format: bool) -> Result<Output> {
    ensure!(text.len() <= 512 * 1024, "Outils TOML limités à 512 Kio");
    let source = text.strip_prefix('\u{feff}').unwrap_or(text);
    let prefix = &text[..text.len() - source.len()];
    check_depth(source)?;
    let parsed = parser::parse(source);
    let mut errors: Vec<_> = parsed
        .errors
        .iter()
        .take(64)
        .map(|e| (e.range, e.message.clone()))
        .collect();
    if errors.is_empty()
        && let Err(issues) = parsed.clone().into_dom().validate()
    {
        errors.extend(issues.take(64).map(semantic));
    }
    if format && errors.is_empty() {
        let options = formatter::Options {
            crlf: source.contains("\r\n"),
            trailing_newline: source.ends_with('\n'),
            ..Default::default()
        };
        let result = formatter::format_green(parsed.green_node, options);
        let checked = parser::parse(&result);
        ensure!(
            checked.errors.is_empty() && checked.into_dom().validate().is_ok(),
            "Taplo a produit un document invalide"
        );
        return Ok(Output {
            formatted: Some(format!("{prefix}{result}")),
            ..Default::default()
        });
    }
    errors.sort_by_key(|(r, _)| r.start());
    let mut problems = Vec::new();
    for (range, label) in errors {
        let start = source.floor_char_boundary(usize::from(range.start()));
        let end = source.ceil_char_boundary(usize::from(range.end()));
        let before = &source[..start];
        let offset = prefix.encode_utf16().count() + before.encode_utf16().count();
        let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
        problems.push(Problem {
            label: format!("L{line} · {label}"),
            start: offset,
            end: offset + source[start..end].encode_utf16().count(),
        });
    }
    Ok(Output {
        problems,
        formatted: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn taplo_format_preserves_comments_newlines_and_bom() -> Result<()> {
        let text = "\u{feff}[package]\r\nname=\"duo\" # 🦀\r\n";
        let result = request(text, true)?
            .formatted
            .ok_or_else(|| anyhow::anyhow!("no result"))?;
        assert_eq!(result, "\u{feff}[package]\r\nname = \"duo\" # 🦀\r\n");
        assert_eq!(request(&result, true)?.formatted, Some(result));
        assert_eq!(request("x=2", true)?.formatted.as_deref(), Some("x = 2"));
        Ok(())
    }
    #[test]
    fn duplicate_key_selects_second_definition_in_utf16() -> Result<()> {
        let before = "\u{feff}title = \"🦀\"\r\n";
        let text = format!("{before}title = \"duplicate\"");
        let reply = request(&text, true)?;
        assert!(reply.formatted.is_none());
        let issue = &reply.problems[0];
        let start = before.encode_utf16().count();
        assert_eq!((issue.start, issue.end), (start, start + 5));
        assert!(issue.label.contains("L2") && issue.label.contains("title"));
        Ok(())
    }
    #[test]
    fn invalid_toml_never_replaces_buffer() -> Result<()> {
        for text in ["[package\nname = 1", "x = 1\n[x]\ny = 2", "x = \"🦀"] {
            let reply = request(text, true)?;
            assert!(reply.formatted.is_none() && !reply.problems.is_empty());
            assert!(
                reply
                    .problems
                    .iter()
                    .all(|p| p.start <= p.end && p.end <= text.encode_utf16().count())
            );
        }
        Ok(())
    }
    #[test]
    fn nesting_guard_ignores_literals_and_comments() -> Result<()> {
        assert!(request(&format!("x = {}", "[".repeat(5000)), true).is_err());
        assert!(request(&format!("{}x = 1", "x.".repeat(100)), false).is_err());
        assert!(
            request(
                &format!("x = '{}' # {}", "[".repeat(200), ".".repeat(200)),
                false
            )?
            .problems
            .is_empty()
        );
        Ok(())
    }
}
