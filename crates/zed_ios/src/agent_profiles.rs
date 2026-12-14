//! Agent capability sets. The Desktop presets are read from the pinned Zed
//! settings. Only implemented tools are projected into model requests.
use super::*;
use crate::agent_tools::Allowed;
use serde::{Deserialize, Serialize};
use settings::AgentProfileContent as Profile;
use std::{collections::BTreeMap, sync::LazyLock};

actions!(agent, [ToggleProfileSelector]);
#[derive(Clone, Debug, Default, PartialEq, Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace=agent)]
#[serde(deny_unknown_fields)]
pub(super) struct ManageProfiles {
    #[serde(default)]
    pub customize_tools: Option<String>,
}

pub(super) const READ: [(&str, &str); 4] = [
    ("read_file", "Lire un fichier"),
    ("list_directory", "Lister un dossier"),
    ("find_path", "Chercher un chemin"),
    ("grep", "Chercher dans le code"),
];
pub(super) const EDIT: &str = "edit_file";
const BASE: [&str; 3] = ["write", "ask", "minimal"];
static PRESETS: LazyLock<BTreeMap<String, Profile>> = LazyLock::new(|| {
    let mut defaults: serde_json::Value =
        serde_json_lenient::from_str(include_str!("../../../assets/settings/default.json"))
            .expect("Zed default settings");
    serde_json::from_value(defaults["agent"]["profiles"].take()).expect("Zed agent profiles")
});
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Catalog {
    pub default_profile: String,
    pub thinking: crate::thread_store::Thinking,
    profiles: BTreeMap<String, Profile>,
}
// Settings also hold trusted SSH identities. A broken customization must not
// make them unreadable or silently grant a profile additional tools.
pub(crate) fn read_settings<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, Catalog>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut result = BTreeMap::new();
    for (scope, raw) in value.as_object().into_iter().flatten() {
        if scope.len() != 64 || !scope.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let parsed = serde_json::from_value::<Catalog>(raw.clone())
            .ok()
            .filter(|c| {
                c.thinking.valid()
                    && c.profiles.len() <= 35
                    && c.get(c.default_id()).is_some()
                    && c.profiles.iter().all(|(id, p)| {
                        (Catalog::builtin(id) || uuid::Uuid::parse_str(id).is_ok())
                            && !p.name.trim().is_empty()
                            && p.name.chars().count() <= 40
                            && !p.name.chars().any(char::is_control)
                    })
            });
        let restricted = || Catalog {
            default_profile: "minimal".into(),
            thinking: Default::default(),
            profiles: BASE
                .iter()
                .map(|&id| {
                    let mut profile = PRESETS[id].clone();
                    profile.tools.clear();
                    (id.to_owned(), profile)
                })
                .collect(),
        };
        result.insert(scope.clone(), parsed.unwrap_or_else(restricted));
    }
    Ok(result)
}
static EMPTY: LazyLock<Catalog> = LazyLock::new(Catalog::default);
pub(super) fn permits(profile: &Profile, key: &str) -> bool {
    profile.tools.get(key).copied().unwrap_or(false)
}
pub(super) fn readable(p: &Profile) -> bool {
    READ.iter().any(|(key, _)| permits(p, key))
}
impl Catalog {
    pub fn entries(&self) -> Vec<&str> {
        BASE.into_iter()
            .chain(
                self.profiles
                    .keys()
                    .map(String::as_str)
                    .filter(|id| !BASE.contains(id)),
            )
            .collect()
    }
    pub fn builtin(id: &str) -> bool {
        BASE.contains(&id)
    }
    pub fn changed(&self, id: &str) -> bool {
        self.profiles.contains_key(id)
    }
    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.get(id).or_else(|| PRESETS.get(id))
    }
    pub fn default_id(&self) -> &str {
        if self.default_profile.is_empty() {
            "write"
        } else {
            &self.default_profile
        }
    }
    pub(super) fn id<'a>(&'a self, thread: &'a agent::Thread) -> &'a str {
        if thread.record.profile.is_empty() {
            self.default_id()
        } else {
            &thread.record.profile
        }
    }
    fn check_name(&self, name: &str, except: Option<&str>) -> Result<()> {
        ensure!(
            !name.is_empty() && name.chars().count() <= 40 && !name.chars().any(char::is_control),
            "Nom de 1 à 40 caractères"
        );
        ensure!(
            !self.entries().into_iter().any(|id| Some(id) != except
                && self
                    .get(id)
                    .is_some_and(|p| p.name.to_lowercase() == name.to_lowercase())),
            "Ce nom de profil existe déjà"
        );
        Ok(())
    }
}
pub(super) enum Picker {
    Select(usize),
    Manage { id: String, confirm: bool },
}
#[derive(Clone)]
pub(super) enum Op {
    Open,
    Close,
    Choose(String),
    Manage(String),
    Default(String),
    Tool(String, &'static str),
    Name(String, bool),
    Remove(String, bool),
    Cycle,
    Navigate(isize),
    Confirm,
}
impl Workspace {
    pub(super) fn thread_thinking(&self, thread: &agent::Thread) -> crate::thread_store::Thinking {
        thread.record.thinking.unwrap_or_else(|| {
            if thread.record.turns.is_empty() {
                self.agent_catalog().thinking
            } else {
                // Older saved conversations predate explicit model configuration.
                crate::thread_store::Thinking::Automatic
            }
        })
    }

    pub(super) fn agent_catalog(&self) -> &Catalog {
        self.agent_scope()
            .ok()
            .and_then(|key| self.settings.agent_profiles.get(&key))
            .unwrap_or(&EMPTY)
    }
    pub(super) fn profile_policy(&self, edit: bool) -> Result<(String, Allowed)> {
        self.policy_at(self.active, edit)
    }
    pub(super) fn policy_at(&self, index: usize, edit: bool) -> Result<(String, Allowed)> {
        let thread = &self.tabs.get(index).context("Ouvrez un fichier")?.thread;
        let catalog = self.agent_catalog();
        let id = catalog.id(thread);
        let profile = catalog.get(id).context("Choisissez un profil disponible")?;
        ensure!(
            !edit || permits(profile, EDIT),
            "Ce profil ne permet pas de modifier des fichiers"
        );
        Ok((
            id.to_owned(),
            Allowed::from_profile(|key| thread.explore && permits(profile, key)),
        ))
    }
    pub(super) fn can_change_profile(&self) -> Result<()> {
        let t = &self
            .tabs
            .get(self.active)
            .context("Ouvrez un fichier")?
            .thread;
        ensure!(
            !self.busy
                && t.writing == 0
                && !t.failed
                && t.pending.is_none()
                && t.proposal.is_none()
                && !t.deferred()
                && t.library.is_none()
                && !t.record.archived,
            "Terminez l’action en cours avant de changer de profil"
        );
        Ok(())
    }
    pub(super) fn update_catalog(
        &mut self,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Catalog) -> Result<()>,
    ) -> Result<()> {
        self.settings.require_readable()?;
        let key = self.agent_scope()?;
        // Never widen or invalidate a capability set underneath an in-flight turn.
        ensure!(
            self.tabs
                .iter()
                .all(|tab| tab.thread.pending.is_none() && tab.thread.proposal.is_none()),
            "Terminez les demandes et les revues en cours"
        );
        let mut next = self.agent_catalog().clone();
        apply(&mut next)?;
        ensure!(
            self.settings.agent_profiles.contains_key(&key)
                || self.settings.agent_profiles.len() < 256,
            "Limite de projets atteinte"
        );
        self.settings.agent_profiles.insert(key, next);
        for tab in &mut self.tabs {
            tab.thread.rejected = None;
        }
        self.settings.checkpoint(cx);
        Ok(())
    }
    pub(super) fn name_profile(
        &mut self,
        source: String,
        duplicate: bool,
        name: String,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.can_change_profile()?;
        let new_id = if duplicate {
            uuid::Uuid::new_v4().to_string()
        } else {
            source.clone()
        };
        self.update_catalog(cx, |c| {
            ensure!(
                duplicate || !Catalog::builtin(&source),
                "Dupliquez d’abord ce profil"
            );
            ensure!(
                !duplicate || c.entries().len() < 35,
                "Limite de 32 profils personnalisés"
            );
            c.check_name(&name, (!duplicate).then_some(source.as_str()))?;
            let mut profile = c.get(&source).context("Profil introuvable")?.clone();
            profile.name = name.into();
            c.profiles.insert(new_id.clone(), profile);
            Ok(())
        })?;
        self.dismiss(win, cx);
        self.tabs[self.active].thread.profiles = Some(Picker::Manage {
            id: new_id,
            confirm: false,
        });
        cx.notify();
        Ok(())
    }
    pub(super) fn profile_op(&mut self, op: Op, win: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            return;
        }
        if let Err(e) = self.do_profile_op(op, win, cx) {
            self.message(format!("{e:#}"), true, cx)
        }
        cx.notify()
    }
    fn do_profile_op(&mut self, op: Op, win: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        use Op::*;
        self.can_change_profile()?;
        let cat = self.agent_catalog();
        let thread = &self.tabs[self.active].thread;
        let ids = cat.entries();
        let current = cat.id(thread).to_string();
        let picker = match op {
            Open => Some(Picker::Select(
                ids.iter().position(|&id| id == current).unwrap_or(0),
            )),
            Close => None,
            Cycle => {
                ensure!(
                    thread.queue.first().is_none(),
                    "Terminez la file avant de changer de profil"
                );
                let index = ids.iter().position(|id| *id == current);
                let next = index.map_or(0, |index| (index + 1) % ids.len());
                return self.do_profile_op(Choose(ids[next].to_owned()), win, cx);
            }
            Navigate(by) => {
                let Some(Picker::Select(at)) = thread.profiles.as_ref() else {
                    return Ok(());
                };
                Some(Picker::Select(
                    at.saturating_add_signed(by).min(ids.len() - 1),
                ))
            }
            Confirm => {
                let Some(Picker::Select(at)) = thread.profiles.as_ref() else {
                    return Ok(());
                };
                return self.do_profile_op(
                    Choose(ids.get(*at).context("Profil absent")?.to_string()),
                    win,
                    cx,
                );
            }
            Manage(id) => {
                let id = if id.is_empty() { current } else { id };
                ensure!(cat.get(&id).is_some(), "Profil introuvable");
                Some(Picker::Manage { id, confirm: false })
            }
            Choose(id) => {
                let profile = cat.get(&id).context("Profil introuvable")?;
                let read = readable(profile);
                let tab = &mut self.tabs[self.active];
                let owner = tab.editor.entity_id();
                tab.thread.rejected = None;
                tab.thread.record.profile = id;
                tab.thread.explore = read;
                tab.thread.retry = None;
                tab.thread.retry_sources = None;
                tab.thread.error.clear();
                self.save_thread(owner, cx);
                None
            }
            Name(id, duplicate) => {
                let p = cat.get(&id).context("Profil introuvable")?;
                let prefill = if duplicate {
                    String::new()
                } else {
                    p.name.to_string()
                };
                self.present(Form::AgentProfile(id, duplicate), win, cx);
                self.input.update(cx, |e, cx| e.set_text(prefill, win, cx));
                return Ok(());
            }
            Default(id) => {
                self.update_catalog(cx, |c| {
                    ensure!(c.get(&id).is_some(), "Profil introuvable");
                    c.default_profile = id.clone();
                    Ok(())
                })?;
                Some(Picker::Manage { id, confirm: false })
            }
            Tool(id, key) => {
                ensure!(
                    key == EDIT || READ.iter().any(|(k, _)| key == *k),
                    "Outil inconnu"
                );
                self.update_catalog(cx, |c| {
                    let mut p = c.get(&id).context("Profil introuvable")?.clone();
                    let value = !permits(&p, key);
                    p.tools.insert(key.into(), value);
                    c.profiles.insert(id.clone(), p);
                    Ok(())
                })?;
                Some(Picker::Manage { id, confirm: false })
            }
            Remove(id, false) => Some(Picker::Manage { id, confirm: true }),
            Remove(id, true) => {
                ensure!(
                    matches!(&thread.profiles,Some(Picker::Manage{id:target,confirm:true})if target==&id),
                    "Confirmez cette suppression"
                );
                self.update_catalog(cx, |c| {
                    ensure!(c.profiles.remove(&id).is_some(), "Profil non personnalisé");
                    if c.default_id() == id && !Catalog::builtin(&id) {
                        c.default_profile = "minimal".into()
                    }
                    Ok(())
                })?;
                Some(Picker::Select(0))
            }
        };
        let t = &mut self.tabs[self.active].thread;
        t.menu = None;
        if let Some(Picker::Select(at)) = &picker {
            t.profile_scroll.scroll_to_item(*at);
        }
        t.profiles = picker;
        Ok(())
    }
}
