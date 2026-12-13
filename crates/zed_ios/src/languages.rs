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

pub fn name(file: &str) -> &'static str {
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
    macro_rules! grammar {
        ($directory:literal,$grammar:expr) => {{
            static LANGUAGE: std::sync::LazyLock<Result<Arc<Language>>> =
                std::sync::LazyLock::new(|| {
                    let config = toml::from_str(include_str!(concat!(
                        "../../grammars/src/",
                        $directory,
                        "/config.toml"
                    )))?;
                    Language::new(config, Some($grammar.into()))
                        .with_queries(LanguageQueries {
                            outline: Some(
                                include_str!(concat!(
                                    "../../grammars/src/",
                                    $directory,
                                    "/outline.scm"
                                ))
                                .into(),
                            ),
                            highlights: Some(
                                include_str!(concat!(
                                    "../../grammars/src/",
                                    $directory,
                                    "/highlights.scm"
                                ))
                                .into(),
                            ),
                            brackets: Some(
                                include_str!(concat!(
                                    "../../grammars/src/",
                                    $directory,
                                    "/brackets.scm"
                                ))
                                .into(),
                            ),
                            overrides: Some(
                                include_str!(concat!(
                                    "../../grammars/src/",
                                    $directory,
                                    "/overrides.scm"
                                ))
                                .into(),
                            ),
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
        "Rust" => grammar!("rust", tree_sitter_rust::LANGUAGE),
        "JavaScript" => grammar!("javascript", tree_sitter_typescript::LANGUAGE_TSX),
        "TypeScript" => grammar!("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        "TSX" => grammar!("tsx", tree_sitter_typescript::LANGUAGE_TSX),
        "Python" => grammar!("python", tree_sitter_python::LANGUAGE),
        "Go" => grammar!("go", tree_sitter_go::LANGUAGE),
        "C" => grammar!("c", tree_sitter_c::LANGUAGE),
        "JSON" => grammar!("json", tree_sitter_json::LANGUAGE),
        "CSS" => grammar!("css", tree_sitter_css::LANGUAGE),
        "YAML" => grammar!("yaml", tree_sitter_yaml::LANGUAGE),
        _ => return Ok(None),
    };
    Ok(Some(language))
}
