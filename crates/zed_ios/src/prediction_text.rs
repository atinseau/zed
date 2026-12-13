//! Text-only part of the Duo provider. No file reads and no workspace index.
pub fn allowed(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let padded = format!("/{path}");
    if [
        "/.zed/settings.json",
        "/zed/settings.json",
        "/zed/keymap.json",
    ]
    .iter()
    .any(|name| padded.ends_with(name))
    {
        return false;
    }
    !path.split('/').any(|part| {
        let stem = part.trim_start_matches('.');
        matches!(
            stem,
            "ssh"
                | "gnupg"
                | "aws"
                | "git"
                | "npmrc"
                | "netrc"
                | "pypirc"
                | "kube"
                | "env"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
        ) || part.starts_with(".env")
            || part == ".dev.vars"
            || stem.starts_with("env.")
            || ["secret", "credential", "password", "private_key"]
                .iter()
                .any(|needle| stem.contains(needle))
            || matches!(
                stem.rsplit('.').next(),
                Some(
                    "env"
                        | "key"
                        | "cert"
                        | "crt"
                        | "pem"
                        | "p12"
                        | "pfx"
                        | "jks"
                        | "mobileprovision"
                )
            )
    })
}

#[cfg(any(test, target_env = "sim"))]
pub fn context(text: &str, at: usize) -> (&str, &str) {
    let (left, right) = text.split_at(at);
    (
        &left[left.ceil_char_boundary(at.saturating_sub(4096))..],
        &right[..right.floor_char_boundary(right.len().min(2048))],
    )
}

// Most recent matching lines first. Continue into an indented block only
// when the preceding line opens one. Do not duplicate text after the caret.
pub fn continuations(text: &str, at: usize) -> Vec<String> {
    let (left, right) = text.split_at(at);
    let Some((history, prefix)) = left.rsplit_once('\n') else {
        return Vec::new();
    };
    if prefix.len() > 512 || prefix.trim().chars().count() < 3 {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut end = history.len();
    let tail = right.split('\n').next().unwrap_or_default();
    for line in history.rsplit('\n') {
        let following = &history[end..];
        end = end.saturating_sub(line.len() + 1);
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        if rest.len() > 512 {
            continue;
        }
        let mut candidate = rest.trim_end().to_owned();
        if !tail.is_empty() {
            let Some(shorter) = candidate.strip_suffix(tail) else {
                continue;
            };
            candidate.truncate(shorter.len());
        } else if line.trim_end().ends_with([':', '{']) {
            let indent = line.len() - line.trim_start().len();
            for next in following.split('\n').skip(1).take(4) {
                if next.trim().is_empty()
                    || next.len() - next.trim_start().len() <= indent
                    || candidate.len() + next.len() >= 1024
                {
                    break;
                }
                candidate.push('\n');
                candidate.push_str(next.trim_end());
            }
        }
        if !candidate.trim().is_empty() && !result.contains(&candidate) {
            result.push(candidate);
            if result.len() == 6 {
                break;
            }
        }
    }
    result
}

#[cfg(any(test, target_env = "sim"))]
pub fn clean_model(text: &str, suffix: &str) -> Option<String> {
    let text = text.split("\n\n").next()?.trim_end();
    let tail = suffix.split('\n').next().unwrap_or("");
    let text = if !tail.is_empty() {
        text.split(tail).next()?
    } else {
        text
    };
    if text.trim().is_empty()
        || text.len() > 2048
        || text.contains("<|")
        || text.contains("```")
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return None;
    }
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_choices_keep_context() {
        let text = "🍎 abc(1)\n🍎 abc(2)\n🍎 abc(2)\n🍎 ab)";
        assert_eq!(continuations(text, text.len() - 1), ["c(2", "c(1"]);
        assert!(continuations(text, 4).is_empty());
        let block = "if ready:\n    notify()\n    save()\nexit()\nif re";
        assert_eq!(
            continuations(block, block.len()),
            ["ady:\n    notify()\n    save()"]
        );
    }
    #[test]
    fn model_boundaries() {
        let text = "🍏".repeat(2200) + "x";
        let (p, s) = context(&text, 5000);
        assert!(p.len() <= 4096 && s.len() <= 2048 && p.ends_with('🍏'));
        let text = "a".to_owned() + &text;
        let (p, s) = context(&text, 5001);
        assert_eq!(p.len(), 4096);
        assert!(s.len() <= 2048);
        assert_eq!(
            clean_model("a + b\n\ndef add(", "\n").as_deref(),
            Some("a + b")
        );
        assert_eq!(
            clean_model("a + b);\nlog", ");\n").as_deref(),
            Some("a + b")
        );
        for bad in ["<|fim_pad|>", " \n", "a\rx", "\u{0}"] {
            assert!(clean_model(bad, "").is_none());
        }
    }
    #[test]
    fn sensitive_paths() {
        for p in [
            ".env",
            "apps/.env.test",
            ".envrc",
            ".dev.vars",
            "x/y.crt",
            "base.cert",
            "app/.zed/settings.json",
            "zed/keymap.json",
            "id_rsa",
            "t/.ssh/config",
            "K.PEM",
            "SeCrEtS/db",
            "credentials.json",
            "client.key",
            "aws.env",
        ] {
            assert!(!allowed(p), "{p}");
        }
        assert!(allowed("src/environment.rs"));
    }
}
