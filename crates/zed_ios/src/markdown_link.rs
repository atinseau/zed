use anyhow::{Result, ensure};

// Resolve relative to the file, never to the host process or the last browsed directory.
// Storage applies its own reserved-name and no-symlink checks before opening the path.
pub(crate) fn resolve(file: &str, href: &str) -> Result<(String, String)> {
    let (path, heading) = href.split_once('#').unwrap_or((href, ""));
    let heading = urlencoding::decode(heading)?.into_owned();
    ensure!(!heading.chars().any(char::is_control), "Titre incorrect");
    if path.is_empty() {
        return Ok((file.to_owned(), heading));
    }
    let path = urlencoding::decode(path)?;
    ensure!(
        !path.starts_with(['/', '~'])
            && !path.contains([':', '\\', '?'])
            && !path.chars().any(char::is_control),
        "Lien externe ou absolu non ouvert"
    );
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    for piece in path.split('/') {
        match piece {
            "" => anyhow::bail!("Chemin incomplet"),
            "." => {}
            ".." => ensure!(parts.pop().is_some(), "Lien hors du projet"),
            _ => parts.push(piece),
        }
    }
    ensure!(!parts.is_empty(), "Lien vers un dossier");
    Ok((parts.join("/"), heading))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headings_and_relative_paths() -> Result<()> {
        assert_eq!(
            resolve("a/guide.md", "#%C3%A9tape")?,
            ("a/guide.md".into(), "étape".into())
        );
        assert_eq!(
            resolve("a/b/guide.md", "../src/./a%20b%23c.md#demo")?,
            ("a/src/a b#c.md".into(), "demo".into())
        );
        Ok(())
    }
    #[test]
    fn no_external_targets_or_escape() {
        for link in [
            "../x",
            "%2E%2e/x",
            "%2Fetc/hosts",
            "//cdn/x",
            "file://test",
            "https%3A//demo",
            "javascript:alert(1)",
            "data:text/html,test",
            "~/secret",
            "a%5Cb",
            "a%00b",
            "a?b",
            "a/%ff",
        ] {
            assert!(resolve("README.md", link).is_err(), "{link}");
        }
    }
}
