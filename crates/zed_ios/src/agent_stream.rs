//! Incremental OpenAI-compatible Chat Completions decoding.
//! Keep transport EOF distinct from a successful model stop and the SSE terminator.
use crate::agent_review::MAX_BYTES;
use crate::agent_tools::{Call, Fragments};
pub struct Answer {
    pub text: String,
    pub call: Option<Call>,
}
use anyhow::{Context, Result, ensure};
use serde_json::Value;

const MAX_EVENT: usize = 256 * 1024;
const MAX_WIRE: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct Stream {
    line: Vec<u8>,
    data: String,
    text: String,
    received: usize,
    after_cr: bool,
    stopped: bool,
    tool_end: bool,
    fragments: Fragments,
    pub done: bool,
}

fn json(bytes: &[u8]) -> Result<Value> {
    let value: Value = serde_json::from_slice(bytes).context("Réponse IA invalide")?;
    ensure!(value["error"].is_null(), "Erreur signalée par le modèle");
    Ok(value)
}

fn check_choice(choice: &Value) -> Result<()> {
    ensure!(
        choice["index"].is_null() || choice["index"].as_u64() == Some(0),
        "Réponse multiple non prise en charge"
    );
    if !choice["finish_reason"].is_null() {
        ensure!(
            (choice["finish_reason"] == "stop" || choice["finish_reason"] == "tool_calls"),
            "Réponse interrompue ou format non pris en charge"
        );
    }
    Ok(())
}

fn text_content(message: &Value) -> Result<Option<&str>> {
    ensure!(
        message.is_object() && message["function_call"].is_null() && message["refusal"].is_null(),
        "Réponse non textuelle"
    );
    if message["content"].is_null() {
        return Ok(None);
    }
    message["content"]
        .as_str()
        .map(Some)
        .context("Fragment sans texte")
}

fn validate(text: &str) -> Result<()> {
    ensure!(
        !text.trim().is_empty() && text.len() <= MAX_BYTES,
        "Réponse vide ou trop longue"
    );
    Ok(())
}

pub fn complete(bytes: &[u8]) -> Result<Answer> {
    ensure!(
        bytes.len() <= MAX_EVENT,
        "Réponse de l’agent trop volumineuse"
    );
    let value = json(bytes)?;
    ensure!(
        value["choices"]
            .as_array()
            .is_some_and(|choices| choices.len() == 1),
        "Réponse unique attendue"
    );
    let choice = &value["choices"][0];
    check_choice(choice)?;
    ensure!(!choice["finish_reason"].is_null(), "Réponse incomplète");
    let message = &choice["message"];
    let mut fragments = Fragments::default();
    if !message["tool_calls"].is_null() {
        fragments.push(&message["tool_calls"], false)?;
    }
    let call = fragments.finish(choice["finish_reason"] == "tool_calls")?;
    let answer = text_content(message)?.unwrap_or_default();
    if call.is_none() {
        validate(answer)?;
    }
    ensure!(answer.len() <= MAX_BYTES, "Réponse trop longue");
    Ok(Answer {
        text: answer.to_owned(),
        call,
    })
}

impl Stream {
    pub fn push(&mut self, chunk: &[u8]) -> Result<&str> {
        self.received = self.received.saturating_add(chunk.len());
        ensure!(self.received <= MAX_WIRE, "Flux de réponse trop volumineux");
        let start = self.text.len();
        for &b in chunk {
            if self.done {
                break;
            }
            if self.after_cr && b == b'\n' {
                self.after_cr = false;
                continue;
            }
            self.after_cr = b == b'\r';
            if b == b'\r' || b == b'\n' {
                self.end_line()?;
                self.line.clear();
            } else {
                ensure!(self.line.len() < MAX_EVENT, "Ligne de réponse trop longue");
                self.line.push(b);
            }
        }
        Ok(&self.text[start..])
    }

    fn end_line(&mut self) -> Result<()> {
        if self.line.is_empty() {
            if self.data.is_empty() {
                return Ok(());
            }
            self.event()?;
            self.data.clear();
            return Ok(());
        }
        let line = std::str::from_utf8(&self.line)
            .context("Flux UTF-8 invalide")?
            .trim_start_matches('\u{feff}');
        if let Some(data) = line.strip_prefix("data:") {
            let part = data.strip_prefix(' ').unwrap_or(data);
            ensure!(
                self.data.len() + part.len() + 1 <= MAX_EVENT,
                "Événement trop volumineux"
            );
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(part);
        } else if line
            .strip_prefix("event:")
            .is_some_and(|s| s.trim() == "error")
        {
            anyhow::bail!("Erreur du serveur IA");
        }
        Ok(())
    }

    fn event(&mut self) -> Result<()> {
        if self.data.trim() == "[DONE]" {
            ensure!(self.stopped, "Flux terminé sans confirmation du modèle");
            self.done = true;
            return Ok(());
        }
        let value = json(self.data.as_bytes())?;
        let choices = value["choices"]
            .as_array()
            .context("Fragment sans réponse")?;
        if choices.is_empty() && value["usage"].is_object() {
            return Ok(());
        }
        ensure!(
            choices.len() == 1 && !self.stopped,
            "Séquence de réponse invalide"
        );
        let choice = &choices[0];
        check_choice(choice)?;
        if let Some(part) = text_content(&choice["delta"])? {
            ensure!(
                self.text.len() + part.len() <= MAX_BYTES,
                "Réponse de plus de 32 Kio"
            );
            self.text.push_str(part);
        }
        let tools = &choice["delta"]["tool_calls"];
        if !tools.is_null() {
            self.fragments.push(tools, true)?;
        }
        self.tool_end = choice["finish_reason"] == "tool_calls";
        self.stopped = self.tool_end || choice["finish_reason"] == "stop";
        Ok(())
    }

    pub fn finish(self) -> Result<Answer> {
        ensure!(self.done, "Flux interrompu avant confirmation");
        let call = self.fragments.finish(self.tool_end)?;
        if call.is_none() {
            validate(&self.text)?;
        }
        Ok(Answer {
            text: self.text,
            call,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PART: &str = "data:{\"choices\":[{\"index\":0,\"delta\":{\"content\":\"🦀 café\"}}]}\n\n";
    const END: &str =
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    #[test]
    fn splits_inside_unicode_and_crlf() -> Result<()> {
        let wire = format!(
            "\u{feff}: ping\n\nevent: message\ndata: {{\"choices\":[{{\"delta\":{{\"role\":\"assistant\"}}}}]}}\n\n{PART}{PART}{END}"
        );
        for separator in ["\n", "\r\n", "\r"] {
            let bytes = wire.replace('\n', separator);
            for size in 1..=bytes.len() {
                let mut stream = Stream::default();
                let mut visible = String::new();
                for chunk in bytes.as_bytes().chunks(size) {
                    visible.push_str(stream.push(chunk)?);
                }
                assert_eq!(stream.finish()?.text, visible);
                assert_eq!(visible, "🦀 café🦀 café");
            }
        }
        Ok(())
    }
    #[test]
    fn multiline_event_and_usage() -> Result<()> {
        let mut stream = Stream::default();
        assert_eq!(stream.push(b"data: {\"choices\":\ndata: [{\"delta\":{\"content\":\"hey\"},\"finish_reason\":\"stop\"}]}\n\n")?,"hey");
        assert!(!stream.done);
        stream
            .push(b"data: {\"choices\":[],\"usage\":{\"total_tokens\":10}}\n\ndata: [DONE]\n\n")?;
        assert_eq!(stream.finish()?.text, "hey");
        Ok(())
    }
    #[test]
    fn incomplete_edits_never_finish() {
        for suffix in [
            "",
            "data: [DONE]\n\n",
            "event: error\n\n",
            "data: not json\n\n",
            "data: {\"error\":{}}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[]}}]}\n\n",
        ] {
            let mut s = Stream::default();
            s.push(PART.as_bytes()).unwrap();
            assert!(s.push(suffix.as_bytes()).is_err() || s.finish().is_err());
        }
    }
    #[test]
    fn ambiguous_json_rejected() {
        for bytes in [
            r#"{"choices":[{"finish_reason":"stop","message":{"content":"yes","refusal":"no"}}]}"#,
            r#"{"choices":[{"finish_reason":"stop","message":{"content":"yes","tool_calls":[{}]}}]}"#,
            r#"{"choices":[{"finish_reason":"stop","message":{"content":"yes"}},{}]}"#,
        ] {
            assert!(complete(bytes.as_bytes()).is_err());
        }
    }

    #[test]
    fn bounded_and_nonstreaming() -> Result<()> {
        assert!(Stream::default().push(&vec![0; MAX_WIRE + 1]).is_err());
        assert!(Stream::default().push(&vec![b'a'; MAX_EVENT + 1]).is_err());
        assert!(Stream::default().push(b"data: \xff\n\n").is_err());
        let big = PART.replace("🦀 café", &"t".repeat(MAX_BYTES + 1));
        assert!(Stream::default().push(big.as_bytes()).is_err());
        assert_eq!(
            complete(br#"{"choices":[{"finish_reason":"stop","message":{"content":"yes"}}]}"#)?
                .text,
            "yes"
        );
        assert!(
            complete(br#"{"choices":[{"finish_reason":"length","message":{"content":"no"}}]}"#)
                .is_err()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn fragmented_tool_call() -> Result<()> {
        let mut wire = String::new();
        for piece in [
            json!({"index":0,"type":"function","id":"call_1","function":{"name":"read_","arguments":""}}),
            json!({"index":0,"function":{"name":"file","arguments":"{\"path\":\""}}),
            json!({"index":0,"function":{"arguments":"été.rs\"}"}}),
        ] {
            wire.push_str(&format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"tool_calls":[piece]}}]})
            ));
        }
        wire.push_str("data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n");
        let mut stream = Stream::default();
        for b in wire.bytes() {
            assert!(stream.push(&[b])?.is_empty());
        }
        let call = stream.finish()?.call.unwrap();
        assert_eq!(call.query.path(), "été.rs");
        assert_eq!(
            call.assistant("")["tool_calls"][0]["function"]["name"],
            "read_file"
        );
        for bad in [
            wire.replace("read_", "edit_"),
            wire.replace("tool_calls\"}]", "stop\"}]"),
            wire.replace("[DONE]", ""),
            wire.replace("\"index\":0", "\"index\":1"),
        ] {
            let mut s = Stream::default();
            assert!(s.push(bad.as_bytes()).is_err() || s.finish().is_err());
        }
        Ok(())
    }
    #[test]
    fn validate_complete_call() -> Result<()> {
        let entry = json!({"id":"one","type":"function","function":{"name":"list_directory","arguments":"{\"path\":\".\"}"}});
        let answer = |entries: Value, reason: &str| {
            complete(json!({"choices":[{"finish_reason":reason,"message":{"tool_calls":entries,"content":null}}]}).to_string().as_bytes())
        };
        assert_eq!(
            answer(json!([entry]), "tool_calls")?.call.unwrap().id,
            "one"
        );
        assert!(answer(json!([entry, entry]), "tool_calls").is_err());
        assert!(answer(json!([entry]), "stop").is_err());
        assert!(answer(json!([]), "tool_calls").is_err());
        Ok(())
    }
}
