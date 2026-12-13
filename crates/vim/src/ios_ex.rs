//! Use the desktop command table and range resolver without creating a second,
//! hidden desktop Workspace. The mobile workspace owns file saves and prompts.
use super::*;
use anyhow::{Context as _, ensure};
use editor::ToOffset as _;
use gpui::Entity;

pub enum IosEx {
    Dispatch(Box<dyn Action>),
    SaveClose,
    Substitute(IosSubstitution),
    Project,
    Git,
    Agent,
}

pub struct IosSubstitution {
    pub query: String,
    pub scope: Range<usize>,
    pub replacement: String,
    pub case: bool,
    pub global: bool,
    pub count_only: bool,
    pub confirm: bool,
}

// The palette accepts partial syntax for live suggestions. Here Return executes
// an edit, so validate the delimiter and flags before invoking its parser.
fn substitution(query: &str) -> Result<Option<Replacement>> {
    let name = query
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("");
    if name.is_empty() || !"substitute".starts_with(name) {
        return Ok(None);
    }
    let rest = &query[name.len()..];
    let mut chars = rest.chars();
    let delimiter = chars
        .next()
        .context("Précisez le motif et le remplacement")?;
    ensure!(
        !delimiter.is_whitespace()
            && !delimiter.is_alphanumeric()
            && !matches!(delimiter, '\\' | '\'' | '"' | '|'),
        "Délimiteur de substitution invalide"
    );
    let mut escaped = false;
    let mut phase = 0;
    for ch in chars {
        if phase == 2 {
            ensure!(
                matches!(ch, 'i' | 'I' | 'g' | 'n' | 'c'),
                "Option de substitution inconnue"
            );
        } else if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delimiter {
            phase += 1;
        }
    }
    ensure!(phase >= 1 && !escaped, "Substitution incomplète");
    Ok(Some(
        Replacement::parse(rest.chars().peekable()).context("Substitution incorrecte")?,
    ))
}

pub fn parse_ios_ex(
    input: &str,
    previous: &str,
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> Result<IosEx> {
    ensure!(
        input.len() <= 4096 && !input.contains(['\n', '\r', '\0']),
        "Commande trop longue ou multiligne"
    );
    // Trailing spaces can be part of a pattern or replacement.
    let input = input.trim_start().trim_start_matches(':').trim_start();
    ensure!(!input.is_empty(), "Saisissez une commande");
    let (range, command) = VimCommand::parse_range(input);
    let query = command.trim_start();
    let vim = editor
        .read(cx)
        .addon::<crate::VimAddon>()
        .context("Mode désactivé")?
        .entity
        .clone();
    let rows = |range: &CommandRange, window: &mut Window, cx: &mut App| {
        vim.update(cx, |v, cx| {
            editor.update(cx, |e, cx| range.buffer_range(v, e, window, cx))
        })
    };
    if let Some(replacement) = substitution(query)? {
        let range = range.unwrap_or(CommandRange {
            start: Position::CurrentLine { offset: 0 },
            end: None,
        });
        let rows = rows(&range, window, cx)?;
        let snapshot = editor.read(cx).buffer().read(cx).read(cx);
        let start = Point::new(rows.start.0, 0).to_offset(&snapshot).0;
        let end = Point::new(rows.end.0, snapshot.line_len(rows.end))
            .to_offset(&snapshot)
            .0;
        let spec = replacement.for_ios(previous, start..end, cx);
        ensure!(!spec.query.is_empty(), "Aucun motif précédent");
        return Ok(IosEx::Substitute(spec));
    }
    if let Some(range) = &range {
        rows(range, window, cx)?;
        if query.is_empty() {
            return Ok(IosEx::Dispatch(Box::new(GoToLine {
                range: range.clone(),
            })));
        }
    } else {
        if query.starts_with(['/', '?']) {
            return Ok(IosEx::Dispatch(Box::new(FindCommand {
                query: query[1..].to_string(),
                backwards: query.starts_with('?'),
            })));
        }
        if let Some(tail) = query
            .strip_prefix("set ")
            .or_else(|| query.strip_prefix("se "))
        {
            let options = tail
                .split_whitespace()
                .map(|name| VimOption::from(name).context("Option Vim inconnue"))
                .collect::<Result<Vec<_>>>()?;
            ensure!(!options.is_empty(), "Précisez une option");
            return Ok(IosEx::Dispatch(Box::new(VimSet { options })));
        }
    }
    // Mobile has no desktop panel registry. Only route commands with an active
    // implementation here. In particular never fall through to shell execution.
    for command in commands(cx) {
        let Some(parsed) = command.get_parsed_query(query.into()) else {
            continue;
        };
        if command.prefix == "delm" && range.is_none() {
            if parsed.has_bang && parsed.args.is_empty() {
                return Ok(IosEx::Dispatch(Box::new(DeleteMarks::AllLocal)));
            }
            ensure!(
                !parsed.has_bang
                    && !parsed.args.is_empty()
                    && parsed
                        .args
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c == ' '),
                "Indiquez les marques locales à supprimer"
            );
            return Ok(IosEx::Dispatch(Box::new(DeleteMarks::Marks(parsed.args))));
        }
        if parsed.has_bang {
            continue;
        }
        if range.is_none() && parsed.args.is_empty() {
            match command.action_name {
                Some("project_panel::ToggleFocus") => return Ok(IosEx::Project),
                Some("agent::ToggleFocus") => return Ok(IosEx::Agent),
                Some("git_panel::ToggleFocus") => return Ok(IosEx::Git),
                _ => {}
            }
        }
        match command.prefix {
            "w" | "wq" | "x" | "up" | "wa" | "q" | "tabc" | "tabo" | "sp" | "vs" | "bf" | "br"
            | "bl" | "bn" | "bp" | "bN" | "tabn" | "tabp" | "tabN" | "sor" | "sort i" | "d"
            | "y" | "j" | "fo" | "foldo" | "foldc" => {}
            _ => continue,
        }
        if !parsed.args.is_empty() {
            continue;
        }
        let implicit = matches!(command.prefix, "d" | "y").then_some(CommandRange {
            start: Position::CurrentLine { offset: 0 },
            end: None,
        });
        let Some(action) = command.parse(query, &range.clone().or(implicit), cx) else {
            continue;
        };
        return Ok(match command.prefix {
            "w" | "up" if range.is_none() => IosEx::Dispatch(Box::new(workspace::Save {
                save_intent: Some(SaveIntent::Save),
            })),
            "w" | "up" => anyhow::bail!("Écriture partielle indisponible"),
            "wq" | "x" => IosEx::SaveClose,
            _ => IosEx::Dispatch(action),
        });
    }
    anyhow::bail!("Commande Ex inconnue ou indisponible sur iPhone")
}
