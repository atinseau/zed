use super::*;
#[path = "market_updates.rs"]
mod updates;
#[path = "market_versions.rs"]
mod versions;
use cloud_api_types::{ExtensionMetadata, ExtensionProvides, GetExtensionsResponse};
use extension::{ExtensionManifest, SchemaVersion};
use futures::{AsyncReadExt, StreamExt};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::PathBuf,
    time::Duration,
};
use theme::{ActiveTheme, GlobalTheme, ThemeRegistry};
pub(super) use updates::{CopyInstalledExtensionsIntoClipboard, ReloadExtensions};
use versions::{Preferences, Versions};

const LIMIT: u64 = 4 * 1024 * 1024;
const EXPANDED: u64 = 12 * 1024 * 1024;
const MANIFEST_LIMIT: usize = 64 * 1024;
const MAX_PACKAGES: usize = 32;
const MAX_INSTALLED_VARIANTS: usize = 512;
const MAX_INSTALLED_SNIPPETS: usize = 4096;
#[derive(Clone, Copy)]
struct Capacity {
    themes: usize,
    snippets: usize,
}
const API: &str = "https://api.zed.dev/extensions";

#[derive(Default)]
pub(super) struct Market {
    pub html: Option<language_tools::Support>,
    pub toml: Option<language_tools::Support>,
    pub service: language_tools::Service,
    pub items: Vec<ExtensionMetadata>,
    pub installed: BTreeMap<String, Installed>,
    pub query: String,
    pub status: String,
    pub warnings: BTreeMap<String, String>,
    pub pending: bool,
    queued_search: Option<String>,
    pub expanded: Option<String>,
    pub shown: usize,
    pub snippets_only: bool,
    pub management: bool,
    pub preferences: Option<Preferences>,
    pub versions: Option<Versions>,
    pub launch_pending: bool,
    pub category: Option<(&'static str, &'static str)>,
    pub updates: BTreeMap<String, ExtensionMetadata>,
    pub update_status: String,
}
pub(super) struct Installed {
    digest: [u8; 32],
    pub name: String,
    pub version: String,
    pub variants: Vec<SharedString>,
    pub snippets: snippets::Bundle,
    pub enabled: bool,
}

fn network_error(error: reqwest::Error) -> anyhow::Error {
    if let Some(status) = error.status() {
        anyhow::anyhow!("Erreur HTTP {}. Réessayez plus tard.", status.as_u16())
    } else if error.is_timeout() {
        anyhow::anyhow!("Délai dépassé. Vérifiez la connexion et réessayez.")
    } else {
        anyhow::anyhow!("Connexion impossible. Vérifiez le réseau et réessayez.")
    }
}

fn run_transfer<T>(request: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(request);
    // A cancelled DNS lookup can outlive the request.
    runtime.shutdown_background();
    result
}

async fn transfer(request: reqwest::RequestBuilder, timeout: Duration) -> Result<Vec<u8>> {
    // The async request deadline covers the body, even if chunks keep arriving.
    let mut response = request
        .timeout(timeout)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(network_error)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        ensure!(
            bytes.len() + chunk.len() <= LIMIT as usize,
            "Réponse trop volumineuse"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn get(url: url::Url) -> Result<Vec<u8>> {
    run_transfer(async move {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::limited(4))
            .user_agent("Zed-iOS/1.0")
            .build()
            .map_err(network_error)?;
        transfer(client.get(url), Duration::from_secs(22)).await
    })
}

fn data_only(features: &BTreeSet<ExtensionProvides>) -> bool {
    !features.is_empty()
        && features.iter().all(|feature| {
            matches!(
                feature,
                ExtensionProvides::Themes | ExtensionProvides::Snippets
            )
        })
}

pub(super) fn has_snippets(item: &ExtensionMetadata) -> bool {
    item.manifest
        .provides
        .contains(&ExtensionProvides::Snippets)
}

// Allow code only for packages whose component ABI and grammar were tested
// with the built-in adapter. The catalogue alone cannot enable execution.
fn pinned_language(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "html" => Some((
            "0.3.2",
            "92a5f672be05f3c1e5cd9c316c1758a5bd464de0284235311057c7662c5e201f",
        )),
        "toml" => Some((
            "1.1.0",
            "bd8d0386f2619f0739c0a52dd772283986c13499a47e48927c3aedd08be96665",
        )),
        _ => None,
    }
}

pub(super) fn supported(item: &ExtensionMetadata) -> bool {
    if let Some((version, _)) = pinned_language(&item.id) {
        return item.manifest.version.as_ref() == version
            && item.manifest.wasm_api_version.as_deref() == Some("0.7.0");
    }
    valid_id(&item.id)
        && item.manifest.wasm_api_version.is_none()
        && data_only(&item.manifest.provides)
        && item.manifest.schema_version == Some(SchemaVersion::CURRENT.0)
}
struct Catalog {
    items: Vec<ExtensionMetadata>,
    warning: Option<String>,
}

impl Catalog {
    fn include_snippets(&mut self, response: Result<Vec<u8>>) {
        let catalog = response
            .and_then(|bytes| Ok(serde_json::from_slice::<GetExtensionsResponse>(&bytes)?.data));
        match catalog {
            Ok(items) => {
                let mut seen: BTreeSet<_> = self.items.iter().map(|item| item.id.clone()).collect();
                self.items.extend(items.into_iter().filter(|item| {
                    has_snippets(item) && supported(item) && seen.insert(item.id.clone())
                }));
                self.items
                    .sort_by_key(|item| std::cmp::Reverse(item.download_count));
            }
            Err(error) => {
                let message =
                    format!("Catalogue d’extraits indisponible · {error}. Actualisez la liste.");
                self.warning = Some(match self.warning.take() {
                    Some(old) => format!("{old} {message}"),
                    None => message,
                });
            }
        }
    }

    fn include_languages(&mut self, response: Result<Vec<u8>>) {
        let result = response
            .and_then(|data| Ok(serde_json::from_slice::<GetExtensionsResponse>(&data)?.data));
        match result {
            Ok(items) => {
                let mut seen: BTreeSet<_> = self.items.iter().map(|item| item.id.clone()).collect();
                self.items.extend(items.into_iter().filter(|item| {
                    pinned_language(&item.id).is_some() && seen.insert(item.id.clone())
                }));
                if ["html", "toml"]
                    .iter()
                    .any(|id| !self.items.iter().any(|item| item.id.as_ref() == *id))
                {
                    self.warning =
                        Some("Catalogue des langages incomplet. Actualisez la liste.".into());
                }
            }
            Err(error) => {
                self.warning = Some(format!(
                    "Catalogue des langages indisponible · {error}. Actualisez la liste."
                ))
            }
        }
    }
}

fn catalog(query: &str, category: Option<(&str, &str)>) -> Result<Catalog> {
    let mut url = url::Url::parse(API)?;
    url.query_pairs_mut()
        .append_pair("max_schema_version", &SchemaVersion::CURRENT.to_string());
    if let Some((key, _)) = category {
        url.query_pairs_mut().append_pair("provides", key);
    } else if query.is_empty() {
        url.query_pairs_mut().append_pair("provides", "themes");
    }
    if !query.is_empty() {
        url.query_pairs_mut().append_pair("filter", query);
    }
    let mut items = serde_json::from_slice::<GetExtensionsResponse>(&get(url)?)?.data;
    items.retain(|item| valid_id(&item.id));
    let mut catalog = Catalog {
        items,
        warning: None,
    };
    if query.is_empty() && category.is_none() {
        let mut languages = url::Url::parse(API)?;
        languages
            .query_pairs_mut()
            .append_pair("max_schema_version", &SchemaVersion::CURRENT.to_string())
            .append_pair("provides", "language-servers");
        catalog.include_languages(get(languages));
        let mut snippets_url = url::Url::parse(API)?;
        snippets_url
            .query_pairs_mut()
            .append_pair("max_schema_version", &SchemaVersion::CURRENT.to_string())
            .append_pair("provides", "snippets");
        catalog.include_snippets(get(snippets_url));
    }
    Ok(catalog)
}
fn valid_id(id: &str) -> bool {
    storage::valid(id)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
pub(super) fn directory() -> PathBuf {
    #[cfg(target_env = "sim")]
    if let Some(id) = std::env::var("ZED_MARKET_CACHE_ID")
        .ok()
        .and_then(|s| uuid::Uuid::parse_str(&s).ok())
    {
        return storage::data().join(format!("qa-extensions-{id}"));
    }
    storage::data().join("extensions")
}
fn file(id: &str) -> Result<PathBuf> {
    ensure!(valid_id(id), "Identifiant incorrect");
    Ok(directory().join(format!("{id}.tgz")))
}

pub(super) struct Package {
    language: Option<language_tools::Support>,
    bytes: Vec<u8>,
    manifest: ExtensionManifest,
    families: Vec<theme::ThemeFamily>,
    snippets: snippets::Bundle,
    enabled: bool,
}
fn download(item: &ExtensionMetadata) -> Result<Package> {
    ensure!(supported(item), "Extension incompatible avec le moteur iOS");
    ensure!(valid_id(&item.id), "Identifiant incorrect");
    let version = semver::Version::parse(&item.manifest.version)?;
    let url = url::Url::parse(&format!("{API}/{}/{version}/download", item.id))?;
    let package = unpack(&item.id, get(url)?)?;
    ensure!(
        package.manifest.version == item.manifest.version,
        "Version inattendue"
    );
    ensure!(
        package.language.is_some() || package.manifest.provides() == item.manifest.provides,
        "Le contenu ne correspond pas au catalogue"
    );
    Ok(package)
}
const MAX_VARIANTS: usize = 128;
const MAX_STYLE_ENTRIES: usize = 1024;
const STYLE_BUDGET: usize = 2 * 1024 * 1024;

// The lenient settings parser takes DeserializeOwned, so pass the per-package
// budget to its sequence visitor on the synchronous parsing thread.
thread_local! {
    static REMAINING_VARIANTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static REMAINING_STYLE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(serde::Deserialize)]
struct FamilySize {
    #[serde(deserialize_with = "count_variants")]
    themes: usize,
}

struct ThemeBudget {
    variants: usize,
    style: usize,
}

impl ThemeBudget {
    fn new() -> Self {
        Self {
            variants: MAX_VARIANTS,
            style: STYLE_BUDGET,
        }
    }
}

// Walk the whole variant, including flattened style fields, without allocating
// a Value tree. Charge keys and strings by byte and reserve space per entry
// even for empty objects, which can become full player colors after refinement.
struct StyleValue;

impl StyleValue {
    fn charge<E: serde::de::Error>(bytes: usize) -> Result<Self, E> {
        let remaining = REMAINING_STYLE
            .get()
            .checked_sub(bytes)
            .ok_or_else(|| E::custom("Données de thème trop volumineuses"))?;
        REMAINING_STYLE.set(remaining);
        Ok(Self)
    }

    fn entry<E: serde::de::Error>(count: usize) -> Result<(), E> {
        if count > MAX_STYLE_ENTRIES {
            return Err(E::custom("Trop d’éléments dans le style du thème"));
        }
        Self::charge(64)?;
        Ok(())
    }
}

impl<'de> serde::Deserialize<'de> for StyleValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> serde::de::Visitor<'de> for StyleValue {
    type Value = Self;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("une valeur de thème")
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut entries: A) -> Result<Self, A::Error> {
        let mut count = 0;
        while entries.next_element::<Self>()?.is_some() {
            count += 1;
            Self::entry::<A::Error>(count)?;
        }
        Ok(self)
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut entries: A) -> Result<Self, A::Error> {
        let mut count = 0;
        while entries.next_key::<Self>()?.is_some() {
            count += 1;
            Self::entry::<A::Error>(count)?;
            entries.next_value::<Self>()?;
        }
        Ok(self)
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self, E> {
        Self::charge(value.len())
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
}

fn count_variants<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    struct Variants;
    impl<'de> serde::de::Visitor<'de> for Variants {
        type Value = usize;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("une liste de thèmes")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut entries: A,
        ) -> Result<usize, A::Error> {
            let remaining = REMAINING_VARIANTS.get();
            let mut count = 0;
            while entries.next_element::<StyleValue>()?.is_some() {
                if count == remaining {
                    return Err(serde::de::Error::custom("Plus de 128 thèmes"));
                }
                count += 1;
            }
            Ok(count)
        }
    }
    deserializer.deserialize_seq(Variants)
}

fn read_family(
    bytes: &[u8],
    remaining: &mut ThemeBudget,
) -> Result<theme_settings::ThemeFamilyContent> {
    REMAINING_VARIANTS.set(remaining.variants);
    REMAINING_STYLE.set(remaining.style);
    let count: FamilySize = settings::parse_json_with_comments(std::str::from_utf8(bytes)?)?;
    remaining.variants -= count.themes;
    remaining.style = REMAINING_STYLE.get();
    theme_settings::deserialize_user_theme(bytes)
}

#[cfg(target_env = "sim")]
fn check_variant_limit() -> Result<()> {
    let family = |count| {
        format!(
            r#"{{"name":"test","author":"Zed","themes":[{}]}}"#,
            vec![r#"{"name":"test","appearance":"dark","style":{}}"#; count].join(",")
        )
    };
    let mut remaining = ThemeBudget::new();
    ensure!(read_family(family(MAX_VARIANTS + 1).as_bytes(), &mut remaining).is_err());
    read_family(family(1).as_bytes(), &mut remaining)?;
    ensure!(read_family(family(MAX_VARIANTS).as_bytes(), &mut remaining).is_err());
    read_family(family(MAX_VARIANTS - 1).as_bytes(), &mut remaining)?;
    ensure!(remaining.variants == 0);
    check_style_limit()?;
    Ok(())
}

#[cfg(target_env = "sim")]
fn check_style_limit() -> Result<()> {
    let family = |style| {
        format!(
            r#"{{"name":"test","author":"Zed","themes":[{{"name":"test","appearance":"dark","style":{{{style}}}}}]}}"#
        )
    };
    let count = MAX_STYLE_ENTRIES + 1;
    let syntax = (0..count)
        .map(|index| format!(r#""key{index}":{{}}"#))
        .collect::<Vec<_>>()
        .join(",");
    for style in [
        format!(r#""players":[{}]"#, vec!["{}"; count].join(",")),
        format!(r#""accents":[{}]"#, vec!["null"; count].join(",")),
        format!(r#""syntax":{{{syntax}}}"#),
    ] {
        let error = read_family(family(style).as_bytes(), &mut ThemeBudget::new())
            .err()
            .context("collection accepted")?;
        ensure!(error.to_string().contains("Trop d’éléments"));
    }
    let bytes = family(r#""players":[{}],"accents":[null],"syntax":{"keyword":{}}"#.to_owned());
    let mut remaining = ThemeBudget::new();
    read_family(bytes.as_bytes(), &mut remaining)?;
    let cost = STYLE_BUDGET - remaining.style;
    remaining.style = cost;
    read_family(bytes.as_bytes(), &mut remaining)?;
    ensure!(remaining.style == 0);
    ensure!(read_family(bytes.as_bytes(), &mut remaining).is_err());
    Ok(())
}

fn snippet_scope(path: &str) -> Option<&str> {
    let name = if path == "snippets.json" {
        path
    } else {
        path.strip_prefix("snippets/")?
    };
    name.strip_suffix(".json")
        .filter(|name| storage::valid(name))
}

fn read_snippets(
    manifest: &ExtensionManifest,
    files: &mut BTreeMap<String, Vec<u8>>,
) -> Result<snippets::Bundle> {
    let mut bundle = snippets::Bundle::new();
    let Some(paths) = manifest.snippets.as_ref() else {
        return Ok(bundle);
    };
    let mut bytes = 0;
    let mut total = 0;
    for path in paths.paths() {
        let path = path.to_str().context("Nom de fichier invalide")?;
        let path = path.strip_prefix("./").unwrap_or(path);
        let scope = snippet_scope(path).context("Chemin d’extraits non pris en charge")?;
        let data = files
            .remove(path)
            .with_context(|| format!("Extraits absents ou répétés · {path}"))?;
        bytes += data.len();
        ensure!(bytes <= 1024 * 1024, "Plus de 1 Mio d’extraits");
        let entries = snippets::parse(std::str::from_utf8(&data)?)
            .with_context(|| format!("Extraits invalides · {path}"))?;
        total += entries.len();
        ensure!(total <= 1024, "Plus de 1 024 extraits dans l’extension");
        ensure!(
            bundle.insert(scope.to_owned(), entries).is_none(),
            "Portée d’extraits répétée"
        );
    }
    ensure!(total > 0, "Aucun extrait dans l’extension");
    Ok(bundle)
}

fn unpack(id: &str, bytes: Vec<u8>) -> Result<Package> {
    ensure!(bytes.len() as u64 <= LIMIT, "Archive trop volumineuse");
    let pin = pinned_language(id);
    if let Some((_, digest)) = pin {
        use sha2::{Digest, Sha256};
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == digest,
            "Archive {} différente de la version validée",
            id.to_ascii_uppercase()
        );
    }
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(bytes.as_slice())
        .take(EXPANDED + 1)
        .read_to_end(&mut tar)?;
    ensure!(tar.len() as u64 <= EXPANDED, "Archive trop volumineuse");
    // Registry paths stay in memory. Only pinned language archives may carry WASM.
    let mut files = futures::executor::block_on(async {
        let mut files = BTreeMap::new();
        let mut entries = async_tar::Archive::new(futures::io::Cursor::new(tar)).entries()?;
        while let Some(entry) = entries.next().await {
            let mut entry = entry?;
            let entry_type = entry.header().entry_type();
            if entry_type.is_dir() {
                continue;
            }
            ensure!(
                entry_type.is_file() && files.len() < 64,
                "Entrée non prise en charge"
            );
            let path = entry.path()?;
            let path = path
                .strip_prefix(".")
                .unwrap_or(&path)
                .to_str()
                .context("Nom de fichier invalide")?
                .to_owned();
            storage::validate(&path)?;
            ensure!(
                path == "extension.toml"
                    || (pin.is_some()
                        && (path == "extension.wasm"
                            || path == format!("grammars/{id}.wasm")
                            || path.starts_with(&format!("languages/{id}/"))))
                    || (path.starts_with("themes/") && path.ends_with(".json"))
                    || snippet_scope(&path).is_some(),
                "Contenu non pris en charge"
            );
            let mut data = Vec::new();
            if path == "extension.toml" {
                // TOML allocates tokens and events even for fields we don't use.
                entry
                    .take(MANIFEST_LIMIT as u64 + 1)
                    .read_to_end(&mut data)
                    .await?;
                ensure!(data.len() <= MANIFEST_LIMIT, "Manifeste supérieur à 64 Kio");
            } else {
                entry.read_to_end(&mut data).await?;
            }
            ensure!(files.insert(path, data).is_none(), "Fichier en double");
        }
        Ok::<_, anyhow::Error>(files)
    })?;
    let manifest: ExtensionManifest = toml::from_str(std::str::from_utf8(
        &files.remove("extension.toml").context("Manifeste absent")?,
    )?)?;
    ensure!(
        manifest.id.as_ref() == id && manifest.schema_version == SchemaVersion::CURRENT,
        "Manifeste incorrect"
    );
    if let Some((version, _)) = pin {
        ensure!(
            manifest.version.as_ref() == version,
            "Version de langage incorrecte"
        );
        return Ok(Package {
            language: Some(language_tools::load(id, &files)?),
            bytes,
            manifest,
            families: vec![],
            snippets: Default::default(),
            enabled: true,
        });
    }
    ensure!(
        data_only(&manifest.provides())
            && manifest.lib.kind.is_none()
            && manifest.lib.version.is_none()
            && manifest.capabilities.is_empty()
            && manifest.slash_commands.is_empty()
            && manifest.debug_locators.is_empty()
            && manifest.language_model_providers.is_empty(),
        "Seuls les thèmes et extraits sans code sont acceptés"
    );
    let mut families = Vec::new();
    let mut remaining = ThemeBudget::new();
    for path in &manifest.themes {
        let data = files.remove(path.as_unix_str()).context("Thème absent")?;
        families.push(theme_settings::refine_theme_family(read_family(
            &data,
            &mut remaining,
        )?));
    }
    let snippets = read_snippets(&manifest, &mut files)?;
    ensure!(
        !files.keys().any(|path| snippet_scope(path).is_some()),
        "Fichier d’extraits non déclaré"
    );
    Ok(Package {
        snippets,
        enabled: true,
        language: None,
        bytes,
        manifest,
        families,
    })
}
impl Market {
    pub(super) fn support(&self, path: &str) -> Option<&language_tools::Support> {
        if languages::is_html(path) {
            self.html.as_ref()
        } else if languages::is_toml(path) {
            self.toml.as_ref()
        } else {
            None
        }
    }

    pub(super) fn languages(&self) -> languages::Extensions {
        languages::Extensions {
            html: self.html.as_ref().map(|s| s.language.clone()),
            toml: self.toml.as_ref().map(|s| s.language.clone()),
        }
    }

    fn submit_search(&mut self, query: String) -> Option<String> {
        self.versions = None;
        self.query = query.clone();
        self.snippets_only = false;
        self.items.clear();
        if self.pending {
            self.queued_search = Some(query);
            return None;
        }
        self.pending = true;
        Some(query)
    }

    fn finish(&mut self) -> Option<String> {
        self.pending = false;
        self.queued_search.take()
    }

    fn capacity(&self) -> Result<Capacity> {
        self.capacity_except(None)
    }
    fn capacity_except(&self, replace: Option<&str>) -> Result<Capacity> {
        let others = self
            .installed
            .iter()
            .filter(|(id, _)| Some(id.as_str()) != replace)
            .map(|(_, entry)| entry);
        ensure!(
            others.clone().count() < MAX_PACKAGES,
            "Limite de 32 extensions atteinte"
        );
        let used = others
            .clone()
            .map(|package| package.variants.len())
            .sum::<usize>();
        let used_snippets: usize = others
            .flat_map(|package| package.snippets.values())
            .map(Vec::len)
            .sum();
        Ok(Capacity {
            themes: MAX_INSTALLED_VARIANTS.saturating_sub(used),
            snippets: MAX_INSTALLED_SNIPPETS.saturating_sub(used_snippets),
        })
    }

    fn register(&mut self, package: Package, library: &snippets::Library, cx: &mut App) {
        if package.enabled && !package.snippets.is_empty() {
            library.install(package.manifest.id.to_string(), package.snippets.clone());
        }
        let variants = package
            .families
            .iter()
            .flat_map(|family| &family.themes)
            .map(|theme| theme.name.clone())
            .collect();
        if let Some(support) = package.language {
            support.language.set_theme(cx.theme().syntax());
            if package.manifest.id.as_ref() == "toml" {
                self.toml = Some(support);
            } else {
                self.html = Some(support);
            }
        }
        ThemeRegistry::global(cx).insert_theme_families(package.families);
        self.installed.insert(
            package.manifest.id.to_string(),
            Installed {
                digest: Sha256::digest(&package.bytes).into(),
                name: package.manifest.name,
                version: package.manifest.version.to_string(),
                variants,
                snippets: package.snippets,
                enabled: package.enabled,
            },
        );
    }

    pub(super) fn restore(&mut self, cx: &mut Context<Workspace>) -> Result<()> {
        ensure!(!self.pending, "Opération en cours");
        self.pending = true;
        self.updates.clear();
        self.update_status.clear();
        self.versions = None;
        self.preferences = None;
        self.status = "Restauration des extensions…".into();
        let scan = cx.background_spawn(async { scan_cache(&directory()) });
        cx.spawn(async move |view, cx| {
            let result = async {
                let cache = scan.await?;
                view.update(cx, |workspace, _| {
                    let warnings = &mut workspace.market.warnings;
                    warnings.retain(|key, _| {
                        key == "catalog"
                            || key
                                .strip_prefix("archive/")
                                .is_some_and(|id| cache.ids.contains(id))
                    });
                    match cache.preferences {
                        Ok(prefs) => workspace.market.preferences = Some(prefs),
                        Err(error) => {
                            warnings.insert(
                                "preferences".into(),
                                format!("Mises à jour automatiques suspendues · {error}"),
                            );
                        }
                    }
                    if cache.truncated {
                        warnings.insert(
                            "cache".into(),
                            "Trop de fichiers dans le cache. Seule une partie a été lue.".into(),
                        );
                    }
                })?;
                view.update(cx, |workspace, cx| {
                    if !cache.truncated {
                        let gone: Vec<_> = workspace
                            .market
                            .installed
                            .iter()
                            .filter(|(id, _)| !cache.ids.contains(*id))
                            .map(|(id, entry)| (id.clone(), entry.variants.clone()))
                            .collect();
                        for (id, names) in gone {
                            if names.contains(&cx.theme().name)
                                && let Ok(default) = ThemeRegistry::global(cx).get("One Dark")
                            {
                                workspace.activate_theme(default, cx);
                            }
                            workspace.unregister(&id, &names, cx);
                        }
                    }
                })?;
                for id in cache.ids {
                    let (capacity, registry, old, active) =
                        view.read_with(cx, |workspace, cx| {
                            let names = workspace
                                .market
                                .installed
                                .get(&id)
                                .map(|entry| entry.variants.clone())
                                .unwrap_or_default();
                            let active = names
                                .contains(&cx.theme().name)
                                .then(|| cx.theme().name.clone());
                            (
                                workspace.market.capacity_except(Some(&id)),
                                ThemeRegistry::global(cx),
                                names,
                                active,
                            )
                        })?;
                    let package = cx
                        .background_spawn({
                            let id = id.clone();
                            async move {
                                let available = capacity?;
                                let path = file(&id)?;
                                let inactive = path.with_extension("inactive");
                                let enabled = !inactive.try_exists()?;
                                ensure!(
                                    enabled || !path.try_exists()?,
                                    "Deux archives pour la même extension"
                                );
                                let mut package = unpack(
                                    &id,
                                    read_archive(if enabled { &path } else { &inactive })?,
                                )?;
                                ensure!(
                                    enabled
                                        || (!package.snippets.is_empty()
                                            && package.families.is_empty()),
                                    "Extension suspendue non reconnue"
                                );
                                package.enabled = enabled;
                                package.validate_replacement(
                                    &registry,
                                    available,
                                    &old,
                                    active.as_ref(),
                                )?;
                                Ok::<_, anyhow::Error>(package)
                            }
                        })
                        .await;
                    view.update(cx, |workspace, cx| {
                        match package {
                            Ok(package) => workspace.activate_package(package, cx),
                            Err(error) => {
                                workspace.market.warnings.insert(
                                    format!("archive/{id}"),
                                    format!(
                                        "{id} · {error}. Réessayez ou réinstallez l’extension."
                                    ),
                                );
                            }
                        }
                        cx.notify();
                    })?;
                }
                cache.theme
            }
            .await;
            if let Err(error) = view.update(cx, |workspace, cx| {
                workspace.market.status.clear();
                match result {
                    Ok(saved) => {
                        if let Some(name) =
                            saved.or_else(|| workspace.settings.editor_theme.clone())
                        {
                            match ThemeRegistry::global(cx).get(&name) {
                                Ok(theme) => workspace.activate_theme(theme, cx),
                                Err(_) => {
                                    workspace.market.warnings.insert(
                                        "theme".into(),
                                        format!("Thème indisponible · {name}"),
                                    );
                                }
                            }
                        }
                    }
                    Err(error) => {
                        workspace.market.warnings.insert(
                            "restore".into(),
                            format!("Restauration incomplète · {error}"),
                        );
                    }
                }
                workspace.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }
}

impl Package {
    fn validate(&self, registry: &ThemeRegistry, capacity: Capacity) -> Result<()> {
        self.validate_replacement(registry, capacity, &[], None)
    }
    fn validate_replacement(
        &self,
        registry: &ThemeRegistry,
        capacity: Capacity,
        old: &[SharedString],
        active: Option<&SharedString>,
    ) -> Result<()> {
        let mut names = BTreeSet::new();
        for entry in self.families.iter().flat_map(|family| &family.themes) {
            ensure!(
                !entry.name.is_empty()
                    && entry.name.len() <= 150
                    && names.insert(entry.name.clone())
                    && (old.contains(&entry.name) || registry.get(&entry.name).is_err()),
                "Nom de thème déjà utilisé ou invalide"
            );
        }
        ensure!(
            active.is_none_or(|name| names.contains(name)),
            "Le thème actif disparaîtrait. Choisissez un autre thème avant de continuer."
        );
        ensure!(
            self.language.is_some()
                || ((!names.is_empty() || !self.snippets.is_empty())
                    && names.len() <= MAX_VARIANTS),
            "Nombre de thèmes invalide"
        );
        ensure!(
            names.len() <= capacity.themes,
            "Limite de 512 thèmes atteinte"
        );
        ensure!(
            self.snippets.values().map(Vec::len).sum::<usize>() <= capacity.snippets,
            "Limite de 4 096 extraits d’extensions atteinte"
        );
        Ok(())
    }

    fn persist(
        self,
        registry: &ThemeRegistry,
        capacity: Capacity,
        path: &std::path::Path,
    ) -> Result<Self> {
        self.validate(registry, capacity)?;
        storage::atomic(path, &self.bytes)?;
        Ok(self)
    }
}

struct Cache {
    preferences: Result<Preferences>,
    ids: BTreeSet<String>,
    theme: Result<Option<String>>,
    truncated: bool,
}

fn read_archive(path: &std::path::Path) -> Result<Vec<u8>> {
    ensure!(fs::symlink_metadata(path)?.is_file(), "Archive invalide");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Archive trop volumineuse");
    Ok(bytes)
}

fn scan_cache(root: &std::path::Path) -> Result<Cache> {
    fs::create_dir_all(root)?;
    let mut ids = BTreeSet::new();
    let mut entries = fs::read_dir(root)?;
    for entry in entries.by_ref().take(MAX_PACKAGES * 4) {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "tgz" || extension == "inactive")
            && let Some(id) = path
                .file_stem()
                .and_then(|name| name.to_str())
                .filter(|id| valid_id(id))
        {
            ids.insert(id.to_owned());
        }
    }
    // A separate preference lets the market serialize its own writes without
    // ever replacing a newer settings snapshot containing SSH pins or tabs.
    let truncated = entries.next().is_some();
    Ok(Cache {
        preferences: Preferences::read(root),
        ids,
        theme: read_theme(root),
        truncated,
    })
}

fn read_theme(root: &std::path::Path) -> Result<Option<String>> {
    let path = root.join("theme.json");
    let theme = if path.try_exists()? {
        let mut bytes = Vec::new();
        fs::File::open(path)?.take(1024).read_to_end(&mut bytes)?;
        Some(serde_json::from_slice(&bytes)?)
    } else {
        None
    };
    Ok(theme)
}

fn remove_archive(
    path: &std::path::Path,
    reset: bool,
    unlink: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
    save_fallback: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if !reset {
        return Ok(unlink(path)?);
    }
    // Keep an extra link until the preference has been committed. A failed
    // unlink cannot change the active or saved theme.
    let backup = path.with_extension(format!("{}.removing", uuid::Uuid::new_v4()));
    fs::hard_link(path, &backup)?;
    let result = unlink(path);
    if result.is_ok()
        && let Err(error) = save_fallback()
    {
        fs::rename(&backup, path).context("Impossible de restaurer l’archive")?;
        return Err(error);
    }
    if let Err(error) = fs::remove_file(backup) {
        eprintln!("Extension cleanup: {error}");
    }
    Ok(result?)
}

fn save_theme(name: &str) -> Result<()> {
    storage::atomic(&directory().join("theme.json"), &serde_json::to_vec(name)?)
}

impl Workspace {
    pub(super) fn retry_extensions(&mut self, cx: &mut Context<Self>) -> Result<()> {
        self.market.restore(cx)?;
        if self.market.warnings.contains_key("catalog") {
            self.refresh_extensions(String::new(), cx);
        }
        Ok(())
    }

    pub(super) fn activate_package(&mut self, package: Package, cx: &mut Context<Self>) {
        let language = package.language.is_some();
        self.market
            .warnings
            .remove(&format!("archive/{}", package.manifest.id));
        let id = package.manifest.id.to_string();
        let mut active = None;
        if let Some(old) = self.market.installed.get(&id) {
            active = old
                .variants
                .contains(&cx.theme().name)
                .then(|| cx.theme().name.clone());
            ThemeRegistry::global(cx).remove_user_themes(&old.variants);
            self.snippets.uninstall(&id);
        }
        self.market.updates.remove(&id);
        self.market.update_status.clear();
        self.market.register(package, &self.snippets, cx);
        if let Some(name) = active {
            match ThemeRegistry::global(cx).get(&name) {
                Ok(theme) => self.activate_theme(theme, cx),
                Err(error) => self.message(format!("Thème indisponible · {error}"), true, cx),
            }
        }
        if language {
            self.sync_extension_languages(cx);
        }
    }

    fn market_failure(&mut self, message: String, cx: &mut Context<Self>) {
        // Starting a queued search replaces the catalogue status in this update.
        if self.market.queued_search.is_some() {
            self.message(message, true, cx);
        } else {
            self.market.status = message;
        }
    }

    fn finish_market(&mut self, cx: &mut Context<Self>) {
        if let Some(query) = self.market.finish() {
            self.refresh_extensions(query, cx);
        } else if std::mem::take(&mut self.market.launch_pending)
            && self.market.warnings.is_empty()
            && self
                .market
                .preferences
                .as_ref()
                .is_some_and(|s| s.check_on_startup)
        {
            self.scan_updates(true, cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_extensions(&mut self, query: String, cx: &mut Context<Self>) {
        cx.notify();
        let Some(query) = self.market.submit_search(query) else {
            return;
        };
        self.market.status = "Chargement…".into();
        let category = self.market.category;
        let job = cx.background_spawn(async move { catalog(&query, category) });
        cx.spawn(async move |this, cx| {
            let response = job.await;
            if let Err(error) = this.update(cx, |this, cx| {
                this.market.shown = 16;
                match response {
                    Ok(Catalog { items, warning }) => {
                        if let Some(message) = warning {
                            this.market.warnings.insert("catalog".into(), message);
                        } else if this.market.query.is_empty()
                            && this.market.category.is_none()
                            && this.market.queued_search.is_none()
                        {
                            this.market.warnings.remove("catalog");
                        }
                        this.market.status = if items.is_empty() {
                            "Aucun résultat".into()
                        } else {
                            String::new()
                        };
                        this.market.items = items;
                    }
                    Err(error) => this.market.status = format!("Catalogue indisponible · {error}"),
                }
                this.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
    }
    pub(super) fn install_extension(&mut self, item: ExtensionMetadata, cx: &mut Context<Self>) {
        if self.market.pending {
            self.message("Opération en cours. Réessayez ensuite.", true, cx);
            return;
        }
        if self.market.installed.contains_key(item.id.as_ref()) {
            return;
        }
        let capacity = self.market.capacity();
        let registry = ThemeRegistry::global(cx);
        self.market.pending = true;
        self.market.status = "Installation…".into();
        let id = item.id.to_string();
        let job = cx.background_spawn(async move {
            let capacity = capacity?;
            let path = file(&item.id)?;
            ensure!(
                !path.with_extension("inactive").try_exists()?,
                "Une archive suspendue existe déjà"
            );
            download(&item)?.persist(&registry, capacity, &path)
        });
        cx.spawn(async move |this, cx| {
            let response = job.await;
            if let Err(error) = this.update(cx, |this, cx| {
                match response {
                    Ok(package) => {
                        this.activate_package(package, cx);
                        this.market.status.clear();
                        this.market.expanded = Some(id);
                    }
                    Err(error) => {
                        this.market_failure(format!("Installation impossible · {error}"), cx)
                    }
                }
                this.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn choose_theme(&mut self, name: &str, cx: &mut Context<Self>) -> Result<()> {
        ensure!(
            !self.market.pending,
            "Opération en cours. Réessayez ensuite."
        );
        let theme = ThemeRegistry::global(cx).get(name)?;
        self.market.pending = true;
        self.market.status = "Application du thème…".into();
        let name = name.to_owned();
        let job = cx.background_spawn(async move { save_theme(&name) });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |workspace, cx| {
                match result {
                    Ok(()) => {
                        workspace.activate_theme(theme, cx);
                        workspace.market.status.clear();
                    }
                    Err(error) => {
                        workspace.market_failure(format!("Thème non enregistré · {error}"), cx)
                    }
                }
                workspace.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }

    pub(super) fn syntax_languages(&self) -> impl Iterator<Item = &language::Language> {
        let mut seen = BTreeSet::new();
        self.market
            .html
            .iter()
            .chain(self.market.toml.iter())
            .map(|support| support.language.as_ref())
            .chain(self.tabs.iter().filter_map(|tab| tab.language.as_deref()))
            .filter(move |language| seen.insert(language.id()))
    }

    fn activate_theme(&mut self, theme: std::sync::Arc<theme::Theme>, cx: &mut Context<Self>) {
        self.market.warnings.remove("theme");
        self.settings.editor_theme = Some(theme.name.to_string());
        for language in self.syntax_languages() {
            language.set_theme(theme.syntax());
        }
        self.preview.set_theme(theme.clone());
        GlobalTheme::update_theme(cx, theme);
        cx.refresh_windows();
        cx.notify();
    }
    pub(super) fn toggle_snippet_pack(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        ensure!(!self.market.pending, "Opération en cours");
        let entry = self.market.installed.get(id).context("Extension absente")?;
        ensure!(
            !entry.snippets.is_empty() && entry.variants.is_empty(),
            "Extension mixte"
        );
        let enable = !entry.enabled;
        let active = file(id)?;
        let inactive = active.with_extension("inactive");
        let (source, destination) = if enable {
            (inactive, active)
        } else {
            (active, inactive)
        };
        self.market.pending = true;
        self.market.status = "Mise à jour des extraits…".into();
        let id = id.to_owned();
        let job = cx.background_spawn(async move {
            ensure!(
                !destination.try_exists()?,
                "Une seconde archive existe déjà"
            );
            fs::rename(source, destination)?;
            Ok::<(), anyhow::Error>(())
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                match result {
                    Ok(()) => {
                        if let Some(entry) = w.market.installed.get_mut(&id) {
                            entry.enabled = enable;
                            if enable {
                                w.snippets.install(id, entry.snippets.clone());
                            } else {
                                w.snippets.uninstall(&id);
                            }
                        }
                        w.market.status.clear();
                    }
                    Err(e) => w.market_failure(format!("Modification impossible · {e}"), cx),
                }
                w.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }

    pub(super) fn remove_extension(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let names = self
            .market
            .installed
            .get(id)
            .context("Extension absente")?
            .variants
            .clone();
        ensure!(
            !self.market.pending,
            "Opération en cours. Réessayez ensuite."
        );
        let fallback = names
            .contains(&cx.theme().name)
            .then(|| ThemeRegistry::global(cx).get("One Dark"))
            .transpose()?;
        let mut path = file(id)?;
        if !self.market.installed[id].enabled {
            path.set_extension("inactive");
        }
        let id = id.to_owned();
        let reset = fallback.is_some();
        self.market.pending = true;
        self.market.status = "Suppression…".into();
        let preferences = self.market.preferences.clone();
        let removed = id.clone();
        let job = cx.background_spawn(async move {
            let previous = preferences.context("Rechargez les préférences d’extensions")?;
            let mut next = previous.clone();
            if next.auto_install_extensions.contains_key(&removed) {
                next.auto_install_extensions.insert(removed, false);
            }
            next.commit(&previous, || {
                remove_archive(
                    &path,
                    reset,
                    |path| fs::remove_file(path),
                    || save_theme("One Dark"),
                )
            })?;
            Ok::<_, anyhow::Error>(next)
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |workspace, cx| {
                match result {
                    Ok(next) => {
                        workspace.market.preferences = Some(next);
                        if let Some(theme) = fallback {
                            workspace.activate_theme(theme, cx);
                        }
                        workspace.unregister(&id, &names, cx);
                        workspace.market.status.clear();
                    }
                    Err(error) => {
                        workspace.market_failure(format!("Suppression impossible · {error}"), cx)
                    }
                }
                workspace.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }

    #[cfg(target_env = "sim")]
    pub(super) fn check_market_failures(&mut self, cx: &mut Context<Self>) -> Result<()> {
        for failure in ["Thème non enregistré", "Suppression impossible"] {
            self.market.pending = true;
            ensure!(self.market.submit_search("html".into()).is_none());
            self.market_failure(failure.into(), cx);
            let query = self.market.finish().context("missing search")?;
            ensure!(self.market.submit_search(query).as_deref() == Some("html"));
            self.market.status = "Chargement…".into();
            ensure!(self.error && self.notice == failure);
            ensure!(self.market.finish().is_none());
        }
        self.message("", false, cx);
        self.market.status.clear();
        Ok(())
    }

    pub(super) fn unregister(&mut self, id: &str, names: &[SharedString], cx: &mut Context<Self>) {
        ThemeRegistry::global(cx).remove_user_themes(names);
        self.market.installed.remove(id);
        self.market.updates.remove(id);
        self.market.update_status.clear();
        self.snippets.uninstall(id);
        if pinned_language(id).is_some() {
            if id == "toml" {
                self.market.toml = None;
            } else {
                self.market.html = None;
            }
            self.sync_extension_languages(cx);
        }
        self.market.expanded = None;
        cx.notify();
    }
}

#[cfg(target_env = "sim")]
fn check_transfer_deadline() -> Result<()> {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    // Allow for simulator scheduling and connection setup while keeping the
    // full response five times longer than the total request deadline.
    let deadline = Duration::from_secs(1);
    let mut market = Market::default();
    ensure!(market.submit_search("cat".into()).is_some());
    ensure!(market.submit_search("html".into()).is_none());
    run_transfer(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/", listener.local_addr()?);
        let request = reqwest::Client::builder().no_proxy().build()?.get(url);
        let mut sent = 0;
        let server = async {
            let (mut socket, _) = listener.accept().await?;
            socket.set_nodelay(true)?;
            // An unsolicited response can race the client's first request.
            let mut headers = BufReader::new(&mut socket).lines();
            loop {
                let line = headers
                    .next_line()
                    .await?
                    .context("Incomplete HTTP request")?;
                if line.is_empty() {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n")
                .await?;
            for _ in 0..100 {
                socket.write_all(b"x").await?;
                sent += 1;
                tokio::time::sleep(deadline / 20).await;
            }
            Ok::<_, anyhow::Error>(())
        };
        let response = tokio::select! {
            result = transfer(request, deadline) => result,
            result = server => {
                result?;
                anyhow::bail!("transfer exceeded deadline")
            }
        };
        let error = response
            .err()
            .context("Transfer completed despite deadline")?;
        ensure!(
            error.to_string().contains("Délai"),
            "Unexpected transfer error after {sent} bytes: {error:#}"
        );
        ensure!(sent > 1 && sent < 100, "Deadline after {sent}/100 bytes");
        eprintln!("Extension transfer timed out after {sent}/100 bytes");
        Ok(())
    })?;
    let query = market.finish().context("missing queued search")?;
    ensure!(!market.pending);
    ensure!(market.submit_search(query).as_deref() == Some("html"));
    Ok(())
}

#[cfg(target_env = "sim")]
fn check_pending_search() -> Result<()> {
    for installing in [false, true] {
        let mut market = Market::default();
        if installing {
            market.pending = true;
        } else {
            ensure!(market.submit_search(String::new()).is_some());
        }
        ensure!(market.submit_search("cat".into()).is_none());
        ensure!(market.submit_search("html".into()).is_none());
        ensure!(market.query == "html");
        let latest = market.finish().context("missing search")?;
        ensure!(market.submit_search(latest).as_deref() == Some("html"));
        ensure!(market.finish().is_none());
    }
    Ok(())
}

#[cfg(target_env = "sim")]
fn check_capacity() -> Result<()> {
    let mut market = Market::default();
    for index in 0..MAX_PACKAGES {
        ensure!(market.capacity()?.themes == MAX_INSTALLED_VARIANTS - index);
        market.installed.insert(
            index.to_string(),
            Installed {
                digest: [0; 32],
                name: index.to_string(),
                version: "1".into(),
                variants: vec!["test".into()],
                snippets: Default::default(),
                enabled: true,
            },
        );
    }
    ensure!(market.capacity().is_err());
    ensure!(market.capacity_except(Some("0"))?.themes == MAX_INSTALLED_VARIANTS - MAX_PACKAGES + 1);
    Ok(())
}

#[cfg(target_env = "sim")]
const TEST_MANIFEST: &str = r#"id = "test"
name = "Test"
version = "1.0.0"
schema_version = 1
themes = ["themes/test.json"]
"#;

#[cfg(target_env = "sim")]
fn theme_archive(name: &str, extra: Option<&str>) -> Result<Vec<u8>> {
    theme_archive_with_manifest(name, extra, TEST_MANIFEST)
}

#[cfg(target_env = "sim")]
fn theme_archive_with_manifest(name: &str, extra: Option<&str>, manifest: &str) -> Result<Vec<u8>> {
    let family = serde_json::json!({
        "name":"Test","author":"Test",
        "themes":[{"name":name,"appearance":"dark","style":{}}]
    })
    .to_string();
    let mut files = vec![
        ("extension.toml", manifest),
        ("themes/test.json", family.as_str()),
    ];
    if let Some(path) = extra {
        files.push((path, "unexpected"));
    }
    fixture_archive(files)
}

#[cfg(target_env = "sim")]
fn fixture_archive(files: Vec<(&str, &str)>) -> Result<Vec<u8>> {
    use std::io::Write;
    let tar = futures::executor::block_on(async {
        let mut archive = async_tar::Builder::new(Vec::new());
        for (path, data) in files {
            let mut header = async_tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, path, data.as_bytes())
                .await?;
        }
        archive.into_inner().await
    })?;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&tar)?;
    Ok(encoder.finish()?)
}

#[cfg(target_env = "sim")]
fn check_partial_results(root: &std::path::Path) -> Result<()> {
    let mut catalog = Catalog {
        items: vec![serde_json::from_value(serde_json::json!({
            "id":"test","name":"test","version":"1.0.0","repository":"","authors":[],
            "published_at":"2020-01-01T00:00:00Z","download_count":0
        }))?],
        warning: None,
    };
    catalog.include_languages(Err(anyhow::anyhow!("hors ligne")));
    ensure!(catalog.warning.take().is_some() && catalog.items.len() == 1);
    catalog.include_languages(Ok(b"invalid".to_vec()));
    ensure!(catalog.warning.is_some() && catalog.items.len() == 1);

    fs::write(root.join("broken.tgz"), b"invalid")?;
    fs::write(root.join("test.tgz"), theme_archive("Test", None)?)?;
    let cache = scan_cache(root)?;
    ensure!(cache.ids.len() == 2);
    for id in cache.ids {
        let package = unpack(&id, read_archive(&root.join(format!("{id}.tgz")))?);
        ensure!(package.is_ok() == (id == "test"));
    }
    Ok(())
}

#[cfg(target_env = "sim")]
pub(super) fn installed_html() -> Result<Package> {
    unpack("html", read_archive(&file("html")?)?)
}

#[cfg(target_env = "sim")]
pub(super) fn check_fixtures(cx: &App) -> Result<()> {
    let signed = url::Url::parse("https://example.invalid/?signature=secret")?;
    let error = reqwest::Client::builder()
        .build()?
        .get("://")
        .build()
        .err()
        .context("missing URL error")?
        .with_url(signed);
    ensure!(error.is_builder() && error.url().is_some());
    let message = format!("{:#}", network_error(error));
    ensure!(
        !message.contains("secret")
            && !message.contains("example.invalid")
            && message.contains("réessayez")
    );
    check_capacity()?;
    check_snippet_archive(cx)?;
    check_variant_limit()?;
    check_pending_search()?;
    check_transfer_deadline()?;
    ensure!(unpack("html", vec![0]).is_err());
    ensure!(unpack("toml", vec![0]).is_err());
    ensure!(extension_wasm::start_toml(b"invalid component").is_err());
    ensure!(extension_wasm::start(b"invalid component").is_err());
    ensure!(unpack("test", vec![0; LIMIT as usize + 1]).is_err());
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::copy(&mut std::io::repeat(0).take(EXPANDED + 1), &mut encoder)?;
    let oversized = unpack("test", encoder.finish()?)
        .err()
        .context("expanded archive accepted")?;
    ensure!(oversized.to_string().contains("trop volumineuse"));
    let mut manifest = TEST_MANIFEST.to_owned();
    manifest.push_str(&" ".repeat(MANIFEST_LIMIT - manifest.len()));
    unpack(
        "test",
        theme_archive_with_manifest("Test", None, &manifest)?,
    )?;
    manifest.push(' ');
    let oversized = unpack(
        "test",
        theme_archive_with_manifest("Test", None, &manifest)?,
    )
    .err()
    .context("oversized manifest accepted")?;
    ensure!(oversized.to_string().contains("Manifeste supérieur"));
    ensure!(unpack("test", theme_archive("Test", Some("unexpected.js"))?).is_err());
    ensure!(unpack("test", theme_archive("Test", Some("themes/test.json"))?).is_err());
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root)?;
    let result = (|| -> Result<()> {
        check_partial_results(&root)?;
        let archive = root.join("test.tgz");
        let bytes = fs::read(&archive)?;
        let preference = root.join("theme.json");
        fs::write(&preference, serde_json::to_vec("Test")?)?;
        let failed = remove_archive(
            &archive,
            true,
            |_| Err(std::io::ErrorKind::PermissionDenied.into()),
            || Ok(fs::write(&preference, serde_json::to_vec("One Dark")?)?),
        );
        ensure!(failed.is_err() && read_theme(&root)?.as_deref() == Some("Test"));
        ensure!(fs::read(&archive)? == bytes);
        let failed = remove_archive(
            &archive,
            true,
            |path| fs::remove_file(path),
            || anyhow::bail!("preference write failed"),
        );
        ensure!(failed.is_err() && read_theme(&root)?.as_deref() == Some("Test"));
        ensure!(fs::read(&archive)? == bytes);
        let registry = ThemeRegistry::global(cx);
        let before = registry.list_names();
        let collision = unpack("test", theme_archive("One Dark", None)?)?;
        let path = root.join("collision.tgz");
        ensure!(
            collision
                .persist(&registry, Market::default().capacity()?, &path)
                .is_err()
        );
        ensure!(!path.try_exists()?);
        let package = unpack("test", theme_archive("Zed iOS fixture", None)?)?;
        package.validate(&registry, Market::default().capacity()?)?;
        let missing = root.join("missing").join("test.tgz");
        ensure!(
            package
                .persist(&registry, Market::default().capacity()?, &missing)
                .is_err()
        );
        ensure!(!missing.try_exists()? && registry.list_names() == before);
        Ok(())
    })();
    fs::remove_dir_all(root)?;
    result
}

#[cfg(target_env = "sim")]
fn check_snippet_archive(cx: &App) -> Result<()> {
    const META: &str = r#"id = "test"
name = "Extraits"
version = "1.0.0"
schema_version = 1
"#;
    let archive = |decl: &str, entries: &[(&str, &str)]| -> Result<Package> {
        let manifest = format!("{META}snippets = {decl}\n");
        let mut files = vec![("extension.toml", manifest.as_str())];
        files.extend_from_slice(entries);
        unpack("test", fixture_archive(files)?)
    };
    let one = r#""./snippets/python.json""#;
    let python = (
        "snippets/python.json",
        r#"{"Value":{"body":"def $1():$0","prefix":"fn"}}"#,
    );
    let global = (
        "snippets.json",
        r#"{"Remark":{"body":"// $1","prefix":"remark"}}"#,
    );
    let list = r#"["snippets.json","./snippets/python.json"]"#;
    let registry = ThemeRegistry::global(cx);
    let package = archive(list, &[global, python])?;
    package.validate(
        &registry,
        Capacity {
            themes: 0,
            snippets: 2,
        },
    )?;
    ensure!(
        package
            .validate(
                &registry,
                Capacity {
                    themes: 512,
                    snippets: 1
                }
            )
            .is_err()
    );
    let library = snippets::Library::default();
    library.install("both".into(), package.snippets);
    ensure!(library.entries("python").len() == 2 && library.entries("rust").len() == 1);
    let second = archive(one, &[python])?;
    library.install("python".into(), second.snippets);
    ensure!(library.entries("python").len() == 2, "Duplicate template");
    library.uninstall("both");
    ensure!(library.entries("python").len() == 1 && library.entries("rust").is_empty());
    library.uninstall("python");
    ensure!(library.entries("python").is_empty());
    for (decl, entries) in [
        (one, vec![]),
        (one, vec![python, global]),
        (one, vec![python, python]),
        (one, vec![(python.0, "{}")]),
        (one, vec![(python.0, "{")]),
        (one, vec![(python.0, r#"{"Invalid":{"body":"$invalid"}}"#)]),
        (one, vec![python, ("extension.wasm", "unsupported")]),
        (
            r#""snippets/a/b.json""#,
            vec![("snippets/a/b.json", python.1)],
        ),
        (
            r#"["snippets/python.json","./snippets/python.json"]"#,
            vec![python],
        ),
        (
            r#""snippets/python.json"
[lib]
kind = "Rust""#,
            vec![python],
        ),
    ] {
        ensure!(
            archive(decl, &entries).is_err(),
            "Invalid snippet archive accepted {decl}"
        );
    }
    let mut catalog = Catalog {
        items: vec![],
        warning: None,
    };
    catalog.include_snippets(Err(anyhow::anyhow!("offline")));
    ensure!(catalog.warning.is_some());
    eprintln!(
        "ZED_MARKET_SNIPPET_FIXTURES_OK single · multiple · global · limits · duplicate · malformed · removal"
    );
    Ok(())
}
