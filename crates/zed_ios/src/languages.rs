use anyhow::Result;
use language::{Language, LanguageQueries};
use std::sync::Arc;
use theme::ActiveTheme;

pub fn suffix(file: &str) -> &str {
    let path = std::path::Path::new(file);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    match name {
        "flake.lock" | "deno.lock" | ".prettierrc" => "json",
        "pixi.lock" | ".clang-format" | ".clangd" => "yaml",
        _ if name.ends_with(".json.dist") => "json",
        _ => path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default(),
    }
}

pub fn is_html(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        matches!(
            extension.to_ascii_lowercase().as_str(),
            "html" | "htm" | "shtml"
        )
    })
}

pub fn is_toml(path: &str) -> bool {
    suffix(path).eq_ignore_ascii_case("toml")
        || matches!(
            path.rsplit('/').next(),
            Some("Cargo.lock" | "Pipfile" | "uv.lock")
        )
}

#[derive(Clone)]
pub struct Extensions {
    pub html: Option<Arc<Language>>,
    pub toml: Option<Arc<Language>>,
}
impl Extensions {
    pub fn prepare(&self, path: &str) -> Result<Option<Arc<Language>>> {
        if is_html(path) {
            Ok(self.html.clone())
        } else if is_toml(path) {
            Ok(self.toml.clone())
        } else {
            prepare(path)
        }
    }
}

pub fn markdown(file: &str) -> bool {
    matches!(
        suffix(file).to_ascii_lowercase().as_str(),
        "md" | "mdx" | "mdwn" | "mdc" | "markdown"
    )
}

pub fn name(file: &str) -> &'static str {
    if markdown(file) {
        return "Markdown";
    }
    match suffix(file) {
        "rs" => "Rust",
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript",
        "ts" | "cts" | "mts" => "TypeScript",
        "tsx" => "TSX",
        "py" | "pyi" | "mpy" => "Python",
        "go" => "Go",
        "c" | "h" => "C",
        "json" | "geojson" | "topojson" | "prettierrc" => "JSON",
        "css" | "postcss" | "pcss" => "CSS",
        "yml" | "yaml" | "clang-format" | "clangd" | "bst" => "YAML",
        _ => "Texte",
    }
}

pub fn load(file: &str, cx: &gpui::App) -> Result<Option<Arc<Language>>> {
    let language = prepare(file)?;
    if let Some(language) = &language {
        language.set_theme(cx.theme().syntax());
    }
    Ok(language)
}

pub fn prepare(file: &str) -> Result<Option<Arc<Language>>> {
    macro_rules! query {
        ($directory:literal, $name:literal) => {
            Some(
                include_str!(concat!(
                    "../../grammars/src/",
                    $directory,
                    "/",
                    $name,
                    ".scm"
                ))
                .into(),
            )
        };
    }
    macro_rules! grammar {
        ($directory:literal, $grammar:expr) => {
            grammar!($directory, $grammar, query!($directory, "indents"))
        };
        ($directory:literal, $grammar:expr, $indents:expr) => {
            grammar!(
                $directory,
                $grammar,
                $indents,
                query!($directory, "overrides"),
                None
            )
        };
        ($directory:literal, $grammar:expr, $indents:expr,$overrides:expr,$injections:expr) => {{
            static LANGUAGE: std::sync::LazyLock<Result<Arc<Language>>> =
                std::sync::LazyLock::new(|| {
                    let config = toml::from_str(include_str!(concat!(
                        "../../grammars/src/",
                        $directory,
                        "/config.toml"
                    )))?;
                    Language::new(config, Some($grammar.into()))
                        .with_queries(LanguageQueries {
                            outline: query!($directory, "outline"),
                            highlights: query!($directory, "highlights"),
                            brackets: query!($directory, "brackets"),
                            overrides: $overrides,
                            injections: $injections,
                            text_objects: query!($directory, "textobjects"),
                            indents: $indents,
                            ..Default::default()
                        })
                        .map(Arc::new)
                });
            LANGUAGE
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?
                .clone()
        }};
    }
    let language = match name(file) {
        "Markdown" => grammar!(
            "markdown",
            tree_sitter_md::LANGUAGE,
            query!("markdown", "indents"),
            None,
            query!("markdown", "injections")
        ),
        "Rust" => grammar!("rust", tree_sitter_rust::LANGUAGE),
        "JavaScript" => grammar!("javascript", tree_sitter_typescript::LANGUAGE_TSX),
        "TypeScript" => grammar!("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        "TSX" => grammar!("tsx", tree_sitter_typescript::LANGUAGE_TSX),
        "Python" => grammar!("python", tree_sitter_python::LANGUAGE),
        "Go" => grammar!("go", tree_sitter_go::LANGUAGE),
        "C" => grammar!("c", tree_sitter_c::LANGUAGE),
        "JSON" => grammar!("json", tree_sitter_json::LANGUAGE),
        "CSS" => grammar!("css", tree_sitter_css::LANGUAGE),
        "YAML" => grammar!("yaml", tree_sitter_yaml::LANGUAGE, None),
        _ => return Ok(None),
    };
    Ok(Some(language))
}

pub fn markdown_registry(cx: &gpui::App) -> Arc<language::LanguageRegistry> {
    let registry = Arc::new(language::LanguageRegistry::new(
        cx.background_executor().clone(),
    ));
    for lang in markdown_languages() {
        registry.add(lang.clone());
    }
    registry.set_theme(cx.theme().clone());
    registry
}

// Prime the grammar queries on the storage worker before the editor asks for the registry.
pub fn markdown_languages() -> &'static [Arc<Language>] {
    static LANGUAGES: std::sync::LazyLock<Vec<Arc<Language>>> = std::sync::LazyLock::new(|| {
        let mut result = Vec::new();
        let inline = || -> Result<_> {
            let config = toml::from_str(include_str!(
                "../../grammars/src/markdown-inline/config.toml"
            ))?;
            let lang = Language::new(config, Some(tree_sitter_md::INLINE_LANGUAGE.into()))
                .with_queries(LanguageQueries {
                    highlights: Some(
                        include_str!("../../grammars/src/markdown-inline/highlights.scm").into(),
                    ),
                    injections: Some(
                        include_str!("../../grammars/src/markdown-inline/injections.scm").into(),
                    ),
                    ..Default::default()
                })?;
            Ok(Arc::new(lang))
        };
        match inline() {
            Ok(lang) => result.push(lang),
            Err(e) => eprintln!("Markdown inline: {e:#}"),
        }
        for file in [
            "code.rs",
            "code.js",
            "code.ts",
            "code.tsx",
            "code.py",
            "code.go",
            "code.c",
            "code.json",
            "code.css",
            "code.yaml",
        ] {
            if let Ok(Some(lang)) = prepare(file) {
                result.push(lang);
            }
        }
        result
    });
    &LANGUAGES
}
