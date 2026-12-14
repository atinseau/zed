use super::*;
use semver::Version;

actions!(
    zed,
    [CopyInstalledExtensionsIntoClipboard, ReloadExtensions]
);

fn newer(item: &ExtensionMetadata, installed: &str) -> Result<bool> {
    Ok(Version::parse(&item.manifest.version)?
        .cmp_precedence(&Version::parse(installed)?)
        .is_gt())
}

fn available(
    versions: BTreeMap<String, String>,
) -> Result<(BTreeMap<String, ExtensionMetadata>, usize)> {
    let ids = versions
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",");
    ensure!(!ids.is_empty(), "Aucune extension installée");
    let schema = SchemaVersion::CURRENT.to_string();
    let mut url = url::Url::parse(&format!("{API}/updates"))?;
    url.query_pairs_mut()
        .append_pair("min_schema_version", &schema)
        .append_pair("max_schema_version", &schema)
        .append_pair("min_wasm_api_version", "0.7.0")
        .append_pair("max_wasm_api_version", "0.7.0")
        .append_pair("ids", &ids);
    let response: GetExtensionsResponse = serde_json::from_slice(&get(url)?)?;
    let mut seen = BTreeSet::new();
    let mut result = BTreeMap::new();
    let mut checked = 0;
    for item in response.data {
        let id = item.id.to_string();
        let Some(old) = versions.get(&id) else {
            continue;
        };
        ensure!(seen.insert(id.clone()), "Réponse ambiguë pour {id}");
        if supported(&item) {
            if newer(&item, old)? {
                result.insert(id, item);
            }
            checked += 1;
        }
    }
    Ok((result, versions.len() - checked))
}

struct Replacement {
    enabled: bool,
    digest: [u8; 32],
    old: Vec<SharedString>,
    active: Option<SharedString>,
    capacity: Capacity,
}
impl Replacement {
    fn persist(
        &self,
        mut package: Package,
        registry: &ThemeRegistry,
        path: &std::path::Path,
    ) -> Result<Package> {
        ensure!(
            self.enabled || (!package.snippets.is_empty() && package.families.is_empty()),
            "La nouvelle version ne peut pas rester désactivée"
        );
        package.enabled = self.enabled;
        package.validate_replacement(registry, self.capacity, &self.old, self.active.as_ref())?;
        let alternate = path.with_extension(if self.enabled { "inactive" } else { "tgz" });
        ensure!(
            !alternate.try_exists()?,
            "Deux archives pour la même extension"
        );
        let digest: [u8; 32] = Sha256::digest(read_archive(path)?).into();
        ensure!(
            digest == self.digest,
            "L’archive a changé. Rechargez les extensions."
        );
        storage::atomic(path, &package.bytes)?;
        Ok(package)
    }
}

impl Market {
    pub(in crate::ios) fn installed_text(&self) -> String {
        let mut lines: Vec<_> = self
            .installed
            .iter()
            .map(|(id, entry)| format!("- {} ({id}) v{}", entry.name, entry.version))
            .collect();
        lines.sort();
        if lines.is_empty() {
            return "No extensions installed.".into();
        }
        format!(
            "Installed extensions ({}):\n{}",
            lines.len(),
            lines.join("\n")
        )
    }

    fn replacement(&self, item: &ExtensionMetadata, cx: &App) -> Result<Replacement> {
        let id = item.id.as_ref();
        let old = self.installed.get(id).context("Extension absente")?;
        ensure!(
            supported(item) && newer(item, &old.version)?,
            "Version non compatible ou déjà installée"
        );
        Ok(Replacement {
            enabled: old.enabled,
            digest: old.digest,
            old: old.variants.clone(),
            active: old
                .variants
                .contains(&cx.theme().name)
                .then(|| cx.theme().name.clone()),
            capacity: self.capacity_except(Some(id))?,
        })
    }
}
impl Workspace {
    pub(in crate::ios) fn copy_extensions(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.market.installed_text()));
        self.market.management = false;
        self.message("Liste des extensions copiée", false, cx);
    }
    pub(in crate::ios) fn reload_extensions(&mut self, cx: &mut Context<Self>) {
        self.market.management = false;
        if let Err(error) = self.market.restore(cx) {
            self.message(error.to_string(), true, cx);
        }
    }
    pub(in crate::ios) fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.market.pending {
            self.message("Opération en cours", true, cx);
            return;
        }
        let versions = self
            .market
            .installed
            .iter()
            .map(|(id, e)| (id.clone(), e.version.clone()))
            .collect();
        self.market.management = false;
        self.market.pending = true;
        self.market.updates.clear();
        self.market.update_status.clear();
        self.market.status = "Recherche de mises à jour…".into();
        let job = cx.background_spawn(async move { available(versions) });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                w.market.status.clear();
                match result {
                    Ok((updates, unavailable)) => {
                        let count = updates.len();
                        w.market.updates = updates;
                        w.market.update_status = match count {
                            0 if unavailable == 0 => "Toutes les extensions sont à jour".into(),
                            0 => "Aucune mise à jour compatible".into(),
                            1 => "1 mise à jour disponible".into(),
                            n => format!("{n} mises à jour disponibles"),
                        };
                        if unavailable > 0 {
                            w.market
                                .update_status
                                .push_str(&format!(" · {unavailable} non vérifiée(s)"));
                        }
                    }
                    Err(error) => {
                        w.market_failure(format!("Vérification impossible · {error}"), cx)
                    }
                }
                w.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ios) fn upgrade_extensions(
        &mut self,
        only: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.market.pending {
            self.message("Opération en cours", true, cx);
            return;
        }
        let items: Vec<_> = self
            .market
            .updates
            .values()
            .filter(|item| only.is_none_or(|id| id == item.id.as_ref()))
            .cloned()
            .collect();
        if items.is_empty() {
            return;
        }
        self.market.pending = true;
        self.market.update_status.clear();
        self.market.management = false;
        let count = items.len();
        let single = items.first().filter(|_| count == 1).map(|item| {
            format!(
                "{} · v{} installée",
                item.manifest.name, item.manifest.version
            )
        });
        cx.spawn(async move |view, cx| {
            let mut failed = Vec::new();
            for (index, item) in items.into_iter().enumerate() {
                let id = item.id.to_string();
                let Ok((plan, registry)) = view.update(cx, |w, cx| {
                    w.market.status = format!("Mise à jour de {id} · {}/{count}", index + 1);
                    cx.notify();
                    (w.market.replacement(&item, cx), ThemeRegistry::global(cx))
                }) else {
                    return;
                };
                // Recompute the available capacity after each committed package.
                let result = cx
                    .background_spawn(async move {
                        let plan = plan?;
                        let mut path = file(&item.id)?;
                        if !plan.enabled {
                            path.set_extension("inactive");
                        }
                        plan.persist(download(&item)?, &registry, &path)
                    })
                    .await;
                match result {
                    Ok(package) => {
                        if view
                            .update(cx, |w, cx| w.activate_package(package, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(error) => failed.push(format!("{id} · {error:#}")),
                }
            }
            if let Err(error) = view.update(cx, |w, cx| {
                w.market.status.clear();
                let done = count - failed.len();
                w.market.update_status = if done == 1 {
                    single.unwrap_or_else(|| "1 extension mise à jour".into())
                } else {
                    format!("{done} extensions mises à jour")
                };
                if !failed.is_empty() {
                    w.market_failure(
                        format!("Mise à jour impossible · {}", failed.join(" · ")),
                        cx,
                    );
                }
                w.finish_market(cx);
            }) {
                eprintln!("Extensions: {error}");
            }
        })
        .detach();
        cx.notify();
    }
}

impl Workspace {
    pub(in crate::ios) fn open_extensions(
        &mut self,
        action: &zed_actions::Extensions,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use zed_actions::ExtensionCategoryFilter::*;
        let filter = action.category_filter.map(|category| match category {
            Themes => ("themes", "Thèmes"),
            IconThemes => ("icon-themes", "Icônes"),
            Languages => ("languages", "Langages"),
            Grammars => ("grammars", "Grammaires"),
            LanguageServers => ("language-servers", "Serveurs de langage"),
            ContextServers => ("context-servers", "Serveurs MCP"),
            Snippets => ("snippets", "Extraits"),
            DebugAdapters => ("debug-adapters", "Débogueurs"),
        });
        let id = action.id.clone().unwrap_or_default();
        let same =
            self.market.category == filter && self.market.query == id && self.market.shown > 0;
        self.market.category = filter;
        self.market.management = false;
        self.market.snippets_only = false;
        self.market.expanded = self.market.installed.contains_key(&id).then(|| id.clone());
        self.market.shown = 16;
        let visible = if self.wide_layout(win) {
            self.sidebar
        } else {
            self.compact_panel
        };
        if self.panel != Panel::Extensions || !visible {
            self.toggle(Panel::Extensions, win, cx);
        }
        if !same {
            self.refresh_extensions(id, cx);
        }
        cx.notify();
    }
}
