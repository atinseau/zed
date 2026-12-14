use super::*;
use semver::Version;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub(in crate::ios) struct Preferences {
    pub check_on_startup: bool,
    pub auto_update_extensions: BTreeMap<String, bool>,
    pub auto_install_extensions: BTreeMap<String, bool>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            check_on_startup: true,
            auto_update_extensions: Default::default(),
            auto_install_extensions: BTreeMap::from([("html".into(), true)]),
        }
    }
}
impl Preferences {
    pub(in crate::ios) fn automatic(&self, id: &str) -> bool {
        self.auto_update_extensions.get(id).copied().unwrap_or(true)
    }
    pub(super) fn read(root: &std::path::Path) -> Result<Self> {
        let path = root.join("preferences.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_file() && meta.len() <= MANIFEST_LIMIT as u64,
            "Préférences d’extensions invalides"
        );
        let prefs: Self = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            prefs
                .auto_update_extensions
                .keys()
                .chain(prefs.auto_install_extensions.keys())
                .all(|id| valid_id(id))
                && prefs.auto_install_extensions.len() <= MAX_PACKAGES,
            "Identifiant ou nombre d’extensions invalide"
        );
        Ok(prefs)
    }
    fn save(&self, previous: &Self) -> Result<()> {
        let root = directory();
        ensure!(
            &Self::read(&root)? == previous,
            "Réglages modifiés. Rechargez les extensions."
        );
        let bytes = serde_json::to_vec_pretty(self)?;
        ensure!(
            bytes.len() <= MANIFEST_LIMIT,
            "Trop de préférences d’extensions"
        );
        storage::atomic(&root.join("preferences.json"), &bytes)
    }
    // A pin must survive termination immediately after the archive is committed.
    pub(super) fn commit<T>(
        &self,
        previous: &Self,
        change: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        if self == previous {
            ensure!(
                &Self::read(&directory())? == previous,
                "Réglages modifiés. Rechargez les extensions."
            );
            return change();
        }
        self.save(previous)?;
        match change() {
            Ok(value) => Ok(value),
            Err(error) => {
                previous
                    .save(self)
                    .with_context(|| format!("{error} · Rechargez les préférences"))?;
                Err(error)
            }
        }
    }
}

pub(in crate::ios) struct Versions {
    pub id: String,
    pub name: String,
    pub items: Vec<ExtensionMetadata>,
    pub filter: String,
    pub error: Option<String>,
}
fn versions(id: &str) -> Result<Vec<ExtensionMetadata>> {
    ensure!(valid_id(id), "Identifiant incorrect");
    let bytes = get(url::Url::parse(&format!("{API}/{id}"))?)?;
    let response: GetExtensionsResponse = serde_json::from_slice(&bytes)?;
    let mut sorted = BTreeMap::new();
    for item in response.data {
        ensure!(item.id.as_ref() == id, "Réponse d’une autre extension");
        if let Ok(v) = Version::parse(&item.manifest.version) {
            ensure!(sorted.insert(v, item).is_none(), "Version en double");
        }
    }
    ensure!(!sorted.is_empty(), "Aucune version disponible");
    Ok(sorted.into_values().rev().collect())
}

impl Workspace {
    pub(in crate::ios) fn toggle_auto_update(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.market.pending {
            return;
        }
        let Some(previous) = self.market.preferences.clone() else {
            self.message("Rechargez les préférences d’extensions", true, cx);
            return;
        };
        let mut next = previous.clone();
        if let Some(id) = id {
            if !self.market.installed.contains_key(id) {
                return;
            }
            next.auto_update_extensions
                .insert(id.into(), !previous.automatic(id));
        } else {
            next.check_on_startup = !previous.check_on_startup;
        }
        self.market.pending = true;
        let job = cx.background_spawn(async move {
            next.save(&previous)?;
            Ok::<_, anyhow::Error>(next)
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                match result {
                    Ok(saved) => {
                        w.market.preferences = Some(saved);
                        w.market.updates.clear();
                        w.market.update_status.clear();
                        w.market.status.clear();
                    }
                    Err(error) => {
                        w.message(format!("Préférences non enregistrées · {error}"), true, cx)
                    }
                }
                w.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}")
            }
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ios) fn show_versions(
        &mut self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if self.market.pending {
            return;
        }
        self.market.versions = Some(Versions {
            id: id.clone(),
            name,
            items: Vec::new(),
            filter: String::new(),
            error: None,
        });
        self.market.management = false;
        self.market.pending = true;
        self.market.status.clear();
        let job = cx.background_spawn(async move { versions(&id) });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                if let Some(list) = w.market.versions.as_mut() {
                    match result {
                        Ok(items) => list.items = items,
                        Err(error) => list.error = Some(format!("{error:#}")),
                    }
                }
                w.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}")
            }
        })
        .detach();
        cx.notify();
    }
}
