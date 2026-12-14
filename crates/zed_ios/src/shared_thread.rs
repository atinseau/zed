//! Text projection of agent::SharedThread. Never deserialize executable tool calls,
//! provider configuration, embedded files or hidden reasoning into a live session.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de::IgnoredAny};
use std::io::Read;

const VERSION: &str = "1.0.0";
pub const MAX_COMPRESSED: usize = 2 * 1024 * 1024;
const MAX_JSON: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
struct Shared {
    title: String,
    messages: Vec<Message>,
    version: String,
    #[serde(rename = "updated_at")]
    _updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Deserialize)]
enum Message {
    User { content: Vec<UserPart> },
    Agent { content: Vec<AgentPart> },
    Resume,
    Compaction(IgnoredAny),
}
#[derive(Deserialize)]
enum UserPart {
    Text(String),
    Mention(IgnoredAny),
    Image(IgnoredAny),
}
#[derive(Deserialize)]
enum AgentPart {
    Text(String),
    ToolUse(IgnoredAny),
    Thinking(IgnoredAny),
    RedactedThinking(IgnoredAny),
}

pub struct Transcript {
    pub title: String,
    pub turns: Vec<(String, String)>,
    pub omitted: bool,
}

pub fn decode(bytes: &[u8]) -> Result<Transcript> {
    ensure!(
        bytes.len() <= MAX_COMPRESSED,
        "Fil compressé trop volumineux"
    );
    let mut decoder = zstd::Decoder::new(bytes).context("Compression Zed invalide")?;
    decoder.window_log_max(23)?;
    let mut data = Vec::new();
    decoder
        .take(MAX_JSON as u64 + 1)
        .read_to_end(&mut data)
        .context("Fil Zed illisible")?;
    ensure!(
        data.len() <= MAX_JSON,
        "Fil trop volumineux · 4 Mio maximum"
    );
    let shared: Shared = serde_json::from_slice(&data)
        .map_err(|_| anyhow::anyhow!("Format de conversation Zed invalide"))?;
    ensure!(
        shared.version == VERSION,
        "Version de conversation non prise en charge"
    );
    let title = shared
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title = title
        .trim_start_matches("🔗 ")
        .chars()
        .take(80)
        .collect::<String>();
    ensure!(
        !title.is_empty() && !title.chars().any(char::is_control),
        "Titre invalide"
    );
    let mut turns: Vec<(String, String)> = Vec::new();
    let mut omitted = false;
    for message in shared.messages {
        match message {
            Message::User { content } => {
                let mut prompt = String::new();
                for part in content {
                    match part {
                        UserPart::Text(text) => prompt.push_str(&text),
                        UserPart::Mention(_) | UserPart::Image(_) => omitted = true,
                    }
                }
                ensure!(
                    !prompt.trim().is_empty(),
                    "Demande sans texte · import impossible"
                );
                turns.push((prompt, String::new()));
            }
            Message::Agent { content } => {
                let (_, answer) = turns.last_mut().context("Réponse sans demande")?;
                let mut body = String::new();
                for part in content {
                    match part {
                        AgentPart::Text(text) => body.push_str(&text),
                        _ => omitted = true,
                    }
                }
                if !body.is_empty() && !answer.is_empty() {
                    answer.push_str("\n\n");
                }
                answer.push_str(&body);
            }
            Message::Resume => turns.push(("Continue where you left off".into(), String::new())),
            Message::Compaction(_) => omitted = true,
        }
    }
    ensure!(!turns.is_empty(), "Le fil ne contient aucun échange");
    Ok(Transcript {
        title: format!("🔗 {title}"),
        turns,
        omitted,
    })
}

pub fn encode(title: &str, turns: &[(String, String)]) -> Result<Vec<u8>> {
    ensure!(!turns.is_empty(), "Conversation vide");
    let mut messages = Vec::new();
    let mut size = 0usize;
    for (prompt, answer) in turns {
        size = size
            .saturating_add(prompt.len())
            .saturating_add(answer.len());
        ensure!(size <= MAX_JSON, "Fil trop volumineux · 4 Mio maximum");
        messages.push(serde_json::json!({"User":{
            "id":uuid::Uuid::new_v4().to_string(),
            "content":[{"Text":prompt}]
        }}));
        if !answer.is_empty() {
            messages.push(serde_json::json!({"Agent":{
                "content":[{"Text":answer}], "tool_results":{}, "reasoning_details":null
            }}));
        }
    }
    let timestamp = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
    let json = serde_json::to_vec(&serde_json::json!({
        "title":title,"messages":messages,"version":VERSION,
        "updated_at":timestamp,"model":null
    }))?;
    ensure!(
        json.len() <= MAX_JSON,
        "Fil trop volumineux · 4 Mio maximum"
    );
    let bytes = zstd::encode_all(json.as_slice(), 3)?;
    ensure!(
        bytes.len() <= MAX_COMPRESSED,
        "Fil compressé trop volumineux"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_visible_text_only() -> Result<()> {
        let json = serde_json::json!({
            "version":VERSION, "title":"🔗 Déjà partagé", "updated_at":"2026-01-03T11:24:30Z",
            "messages":[
                {"User":{"content":[{"Text":"Présentation"},{"Mention":{"content":"omit"}},{"Image":"omit"}]}},
                {"Agent":{"content":[{"Thinking":{"text":"omit"}},{"Text":"Voici"},{"ToolUse":{"name":"omit"}}],"tool_results":{"x":"omit"}}},
                {"Agent":{"content":[{"RedactedThinking":"omit"},{"Text":"le résultat."}]}},
                {"Compaction":{"Summary":"omit"}}
            ]
        });
        let result = decode(&zstd::encode_all(serde_json::to_vec(&json)?.as_slice(), 3)?)?;
        ensure!(result.omitted && result.title == "🔗 Déjà partagé");
        ensure!(result.turns == [("Présentation".into(), "Voici\n\nle résultat.".into())]);
        Ok(())
    }

    #[test]
    fn rejects_damaged_or_oversized_frames() -> Result<()> {
        let bytes = encode("Exemple", &[("Hello".into(), "👋".into())])?;
        ensure!(decode(&bytes[..bytes.len() - 1]).is_err());
        ensure!(decode(b"invalid").is_err());
        let newer = serde_json::json!({"version":"2.0.0","messages":[{"User":{"content":[{"Text":"ok"}]}}],"title":"Test","updated_at":"2026-01-03T11:24:30Z"});
        ensure!(
            decode(&zstd::encode_all(
                serde_json::to_vec(&newer)?.as_slice(),
                3
            )?)
            .is_err()
        );
        ensure!(decode(&vec![0; MAX_COMPRESSED + 1]).is_err());
        let inflated = zstd::encode_all(&vec![b' '; MAX_JSON + 1][..], 3)?;
        ensure!(decode(&inflated).is_err());
        for body in [
            serde_json::json!([{"Agent":{"content":[{"Text":"answer"}]}}]),
            serde_json::json!([{"User":{"content":[{"Image":"ignored"}]}}]),
            serde_json::json!([{"User":{"content":[{"Unknown":"ignored"}]}}]),
        ] {
            let frame = serde_json::to_vec(&serde_json::json!({
                "title":"Test","updated_at":"2026-01-01T10:11:12Z","version":VERSION,"messages":body
            }))?;
            ensure!(decode(&zstd::encode_all(frame.as_slice(), 3)?).is_err());
        }
        Ok(())
    }
}
