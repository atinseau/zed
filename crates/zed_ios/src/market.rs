use super::*;
use cloud_api_types::{ExtensionMetadata, ExtensionProvides, GetExtensionsResponse};
use extension::{ExtensionManifest, SchemaVersion};
use futures::{AsyncReadExt, StreamExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::PathBuf,
    time::Duration,
};
use theme::{ActiveTheme, GlobalTheme, ThemeRegistry};

const LIMIT: u64 = 4 * 1024 * 1024;
const EXPANDED: u64 = 12 * 1024 * 1024;
const API: &str = "https://api.zed.dev/extensions";

#[derive(Default)]
pub(super) struct Market {
    pub html: Option<html::Support>,
    pub html_selection: Option<gpui::Subscription>,
    pub items: Vec<ExtensionMetadata>,
    pub installed: BTreeMap<String, Installed>,
    pub query: String,
    pub status: String,
    pub pending: bool,
    queued_search: Option<String>,
    pub expanded: Option<String>,
    pub shown: usize,
}
pub(super) struct Installed {
    pub name: String,
    pub version: String,
    pub variants: Vec<SharedString>,
}

fn get(url: url::Url) -> Result<Vec<u8>> {
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(22))
        .redirect(reqwest::redirect::Policy::limited(4))
        .user_agent("Zed-iOS/1.0")
        .build()?
        .get(url)
        .send()?
        .error_for_status()?;
    let mut bytes = Vec::new();
    response.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Réponse trop volumineuse");
    Ok(bytes)
}
pub(super) fn supported(item: &ExtensionMetadata) -> bool {
    if item.id.as_ref() == "html" {
        return item.manifest.version.as_ref() == "0.3.2"
            && item.manifest.wasm_api_version.as_deref() == Some("0.7.0");
    }
    valid_id(&item.id)
        && item.manifest.wasm_api_version.is_none()
        && item.manifest.provides == BTreeSet::from([ExtensionProvides::Themes])
        && item.manifest.schema_version == Some(SchemaVersion::CURRENT.0)
}
fn catalog(query: &str) -> Result<Vec<ExtensionMetadata>> {
    let mut url = url::Url::parse(API)?;
    url.query_pairs_mut()
        .append_pair("max_schema_version", &SchemaVersion::CURRENT.to_string());
    if query.is_empty() {
        url.query_pairs_mut().append_pair("provides", "themes");
    } else {
        url.query_pairs_mut().append_pair("filter", query);
    }
    let mut items = serde_json::from_slice::<GetExtensionsResponse>(&get(url)?)?.data;
    items.retain(|i| valid_id(&i.id));
    if query.is_empty() {
        let mut html_url = url::Url::parse(API)?;
        html_url.query_pairs_mut().append_pair("filter", "html");
        if let Ok(html) =
            get(html_url).and_then(|b| Ok(serde_json::from_slice::<GetExtensionsResponse>(&b)?))
        {
            if let Some(item) = html.data.into_iter().find(|i| i.id.as_ref() == "html") {
                items.insert(0, item);
            }
        }
    }
    Ok(items)
}
fn valid_id(id: &str) -> bool {
    storage::valid(id)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn directory() -> PathBuf {
    storage::data().join("extensions")
}
fn file(id: &str) -> Result<PathBuf> {
    ensure!(valid_id(id), "Identifiant incorrect");
    Ok(directory().join(format!("{id}.tgz")))
}

struct Package {
    html: Option<html::Support>,
    bytes: Vec<u8>,
    manifest: ExtensionManifest,
    families: Vec<theme_settings::ThemeFamilyContent>,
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
    Ok(package)
}
const MAX_VARIANTS: usize = 128;

// The lenient settings parser takes DeserializeOwned, so pass the per-package
// budget to its sequence visitor on the synchronous parsing thread.
thread_local! {
    static REMAINING_VARIANTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(serde::Deserialize)]
struct FamilySize {
    #[serde(deserialize_with = "count_variants")]
    themes: usize,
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
            while entries.next_element::<serde::de::IgnoredAny>()?.is_some() {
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

fn read_family(bytes: &[u8], remaining: &mut usize) -> Result<theme_settings::ThemeFamilyContent> {
    REMAINING_VARIANTS.set(*remaining);
    let count: FamilySize = settings::parse_json_with_comments(std::str::from_utf8(bytes)?)?;
    *remaining -= count.themes;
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
    let mut remaining = MAX_VARIANTS;
    ensure!(read_family(family(MAX_VARIANTS + 1).as_bytes(), &mut remaining).is_err());
    read_family(family(1).as_bytes(), &mut remaining)?;
    ensure!(read_family(family(MAX_VARIANTS).as_bytes(), &mut remaining).is_err());
    read_family(family(MAX_VARIANTS - 1).as_bytes(), &mut remaining)?;
    ensure!(remaining == 0);
    Ok(())
}

fn unpack(id: &str, bytes: Vec<u8>) -> Result<Package> {
    ensure!(bytes.len() as u64 <= LIMIT, "Archive trop volumineuse");
    let is_html = id == "html";
    if is_html {
        use sha2::{Digest, Sha256};
        ensure!(
            format!("{:x}", Sha256::digest(&bytes))
                == "92a5f672be05f3c1e5cd9c316c1758a5bd464de0284235311057c7662c5e201f",
            "Archive HTML différente de la version validée"
        );
    }
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(bytes.as_slice())
        .take(EXPANDED + 1)
        .read_to_end(&mut tar)?;
    ensure!(tar.len() as u64 <= EXPANDED, "Archive trop volumineuse");
    // Registry paths stay in memory. Only the pinned HTML archive may carry WASM.
    let mut files = futures::executor::block_on(async {
        let mut files = BTreeMap::new();
        let mut entries = async_tar::Archive::new(futures::io::Cursor::new(tar)).entries()?;
        while let Some(entry) = entries.next().await {
            let mut entry = entry?;
            let ty = entry.header().entry_type();
            if ty.is_dir() {
                continue;
            }
            ensure!(
                ty.is_file() && files.len() < 64,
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
                    || (is_html
                        && (matches!(path.as_str(), "extension.wasm" | "grammars/html.wasm")
                            || path.starts_with("languages/html/")))
                    || (path.starts_with("themes/") && path.ends_with(".json")),
                "Contenu non pris en charge"
            );
            let mut data = Vec::new();
            entry.read_to_end(&mut data).await?;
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
    if is_html {
        let html = html::load(&files)?;
        return Ok(Package {
            html: Some(html),
            bytes,
            manifest,
            families: vec![],
        });
    }
    ensure!(
        manifest.provides() == BTreeSet::from([ExtensionProvides::Themes])
            && manifest.lib.kind.is_none()
            && manifest.capabilities.is_empty(),
        "Seuls les thèmes sans code sont acceptés"
    );
    let mut families = Vec::new();
    let mut remaining = MAX_VARIANTS;
    for path in &manifest.themes {
        let data = files.remove(path.as_unix_str()).context("Thème absent")?;
        families.push(read_family(&data, &mut remaining)?);
    }
    Ok(Package {
        html: None,
        bytes,
        manifest,
        families,
    })
}
impl Market {
    fn submit_search(&mut self, query: String) -> Option<String> {
        self.query = query.clone();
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

    fn register(&mut self, package: Package, persist: bool, cx: &mut App) -> Result<()> {
        let registry = ThemeRegistry::global(cx);
        let mut names = BTreeSet::new();
        let mut variants = Vec::new();
        for entry in package.families.iter().flat_map(|f| &f.themes) {
            ensure!(
                !entry.name.is_empty()
                    && entry.name.len() <= 150
                    && names.insert(entry.name.clone())
                    && registry.get(&entry.name).is_err(),
                "Nom de thème déjà utilisé ou invalide"
            );
            variants.push(SharedString::from(entry.name.clone()));
        }
        ensure!(
            package.html.is_some() || (!variants.is_empty() && variants.len() <= MAX_VARIANTS),
            "Nombre de thèmes invalide"
        );
        let families = package
            .families
            .into_iter()
            .map(theme_settings::refine_theme_family)
            .collect::<Vec<_>>();
        let id = package.manifest.id.to_string();
        if persist {
            storage::atomic(&file(&id)?, &package.bytes)?;
        }
        if let Some(html) = package.html {
            html.language.set_theme(cx.theme().syntax());
            self.html = Some(html);
        }
        registry.insert_theme_families(families);
        self.installed.insert(
            id,
            Installed {
                name: package.manifest.name,
                version: package.manifest.version.to_string(),
                variants,
            },
        );
        Ok(())
    }
    pub(super) fn restore(&mut self, cx: &mut App) -> Result<()> {
        fs::create_dir_all(directory())?;
        for entry in fs::read_dir(directory())? {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_file() || path.extension().is_none_or(|x| x != "tgz") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| valid_id(s))
            else {
                continue;
            };
            let result = (|| -> Result<()> {
                ensure!(entry.metadata()?.len() <= LIMIT, "Archive trop volumineuse");
                self.register(unpack(id, fs::read(path.as_path())?)?, false, cx)
            })();
            if let Err(e) = result {
                self.status = format!("{id} · {e}");
            }
        }
        Ok(())
    }
}
impl Workspace {
    fn finish_market(&mut self, cx: &mut Context<Self>) {
        if let Some(query) = self.market.finish() {
            self.refresh_extensions(query, cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_extensions(&mut self, query: String, cx: &mut Context<Self>) {
        cx.notify();
        let Some(query) = self.market.submit_search(query) else {
            return;
        };
        self.market.status = "Chargement…".into();
        let job = cx.background_spawn(async move { catalog(&query) });
        cx.spawn(async move |this, cx| {
            let response = job.await;
            if let Err(e) = this.update(cx, |this, cx| {
                this.market.shown = 16;
                match response {
                    Ok(items) => {
                        this.market.status = if items.is_empty() {
                            "Aucun résultat".into()
                        } else {
                            String::new()
                        };
                        this.market.items = items;
                    }
                    Err(e) => this.market.status = format!("Catalogue indisponible · {e}"),
                }
                this.finish_market(cx);
            }) {
                eprintln!("Extensions: {e}");
            }
        })
        .detach();
    }
    pub(super) fn install_extension(&mut self, item: ExtensionMetadata, cx: &mut Context<Self>) {
        if self.market.pending {
            self.message("Opération en cours. Réessayez ensuite.", true, cx);
            return;
        }
        self.market.pending = true;
        self.market.status = "Installation…".into();
        let id = item.id.to_string();
        let job = cx.background_spawn(async move { download(&item) });
        cx.spawn(async move |this, cx| {
            let response = job.await;
            if let Err(e) = this.update(cx, |this, cx| {
                match response.and_then(|pkg| this.market.register(pkg, true, cx)) {
                    Ok(()) => {
                        this.market.status.clear();
                        if id == "html" {
                            this.sync_html(cx);
                        }
                        this.market.expanded = Some(id);
                    }
                    Err(e) => this.market.status = format!("Installation impossible · {e}"),
                }
                this.finish_market(cx);
            }) {
                eprintln!("Extensions: {e}");
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn choose_theme(&mut self, name: &str, cx: &mut Context<Self>) -> Result<()> {
        let theme = ThemeRegistry::global(cx).get(name)?;
        if self.settings.editor_theme.as_deref() != Some(name) {
            let previous = self.settings.editor_theme.replace(name.to_owned());
            if let Err(e) = self.settings.save() {
                self.settings.editor_theme = previous;
                return Err(e);
            }
        }
        if let Some(h) = &self.market.html {
            h.language.set_theme(theme.syntax());
        }
        for tab in &self.tabs {
            if let Some(language) = &tab.language {
                language.set_theme(theme.syntax());
            }
        }
        GlobalTheme::update_theme(cx, theme);
        self.market.status.clear();
        cx.refresh_windows();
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
        if names.contains(&cx.theme().name) {
            self.choose_theme("One Dark", cx)?;
        }
        fs::remove_file(file(id)?)?;
        ThemeRegistry::global(cx).remove_user_themes(&names);
        self.market.installed.remove(id);
        if id == "html" {
            self.market.html = None;
            self.sync_html(cx);
        }
        self.market.expanded = None;
        self.market.status.clear();
        cx.notify();
        Ok(())
    }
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
