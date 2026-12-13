//! Unified recent projects. Only an explicit selection can start a connection.
//! Keep the current local layout in the legacy startup fields, moving it to
//! its entry when another local workspace takes over.
use super::*;
use serde::{Deserialize, Serialize};
use storage::DirectoryIdentity;
use tab_session::Layout;

// The desktop actions live in recent_projects, whose window manager isn't
// linked on iOS. Use the same GPUI names and picker context.
actions!(recent_projects, [RemoveSelected, ToggleActionsMenu]);
const LIMIT: usize = 32;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct LocalState {
    active: String,
    paths: Vec<String>,
    layout: Option<Layout>,
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub(crate) enum Key {
    Local(String),
    Ssh(String),
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(super) key: Key,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<DirectoryIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local: Option<Box<LocalState>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    title: String,
}

impl Record {
    fn new(key: Key) -> Self {
        Self {
            key,
            identity: None,
            local: None,
            title: String::new(),
        }
    }
    fn valid(&self) -> bool {
        match &self.key {
            Key::Ssh(id) => {
                id.len() == 64
                    && id.bytes().all(|c| c.is_ascii_hexdigit())
                    && self.local.is_none()
                    && self.title.len() <= 1024
                    && !self.title.chars().any(char::is_control)
            }
            Key::Local(name) => {
                storage::valid(name)
                    && self.local.as_ref().is_none_or(|s| {
                        s.paths.len() <= MAX_RESTORED_TABS
                            && s.paths
                                .iter()
                                .all(|p| !p.is_empty() && storage::validate(p).is_ok())
                            && (s.active.is_empty() || s.paths.contains(&s.active))
                            && s.layout.as_ref().is_none_or(|l| l.project == *name)
                    })
            }
        }
    }
}

pub(crate) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Record>, D::Error> {
    let serde_json::Value::Array(items) = serde_json::Value::deserialize(d)? else {
        return Ok(vec![]);
    };
    let mut keys = std::collections::HashSet::new();
    Ok(items
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Record>(v).ok())
        .filter(|r| r.valid() && keys.insert(r.key.clone()))
        .take(LIMIT)
        .collect())
}

impl Settings {
    pub(super) fn migrate_recents(&mut self) {
        if let Some((name, _)) = &self.recent
            && storage::valid(name)
        {
            let key = Key::Local(name.clone());
            if !self.recent_projects.iter().any(|r| r.key == key) {
                self.recent_projects.insert(0, Record::new(key));
            }
        }
        // Old SSH sessions have no reliable last-use order relative to local
        // sessions. Add them once, never resurrect entries removed by the user.
        if self
            .recent_projects
            .iter()
            .all(|r| matches!(r.key, Key::Local(_)))
            && !self.recents_initialized
        {
            for s in &self.ssh_sessions {
                self.recent_projects
                    .push(Record::new(Key::Ssh(s.layout.project.clone())));
            }
        }
        self.recents_initialized = true;
        self.trim_recents();
    }
    fn trim_recents(&mut self) {
        while self.recent_projects.len() > LIMIT {
            // The local startup item must retain its directory identity.
            let startup = self
                .recent
                .as_ref()
                .map(|(name, _)| Key::Local(name.clone()));
            let index = self
                .recent_projects
                .iter()
                .rposition(|r| Some(&r.key) != startup.as_ref())
                .unwrap_or(LIMIT);
            self.recent_projects.remove(index);
        }
    }
    fn promote(&mut self, record: Record) {
        self.recent_projects.retain(|r| r.key != record.key);
        self.recent_projects.insert(0, record);
        self.trim_recents();
    }
    pub(super) fn visit_local(&mut self, project: &storage::LocalProject) {
        if let Some((name, active)) = &self.recent
            && *name != project.name
            && let Some(previous) = self
                .recent_projects
                .iter_mut()
                .find(|r| matches!(&r.key,Key::Local(n) if n==name))
        {
            previous.local = Some(Box::new(LocalState {
                active: active.clone(),
                paths: std::mem::take(&mut self.open_tabs),
                layout: self.layout.take(),
            }));
        }
        let mut current = Record::new(Key::Local(project.name.clone()));
        current.identity = project.identity();
        self.promote(current);
    }
    pub(super) fn visit_remote(&mut self, remote: &Remote) {
        if let Some(id) = remote.session_id(self) {
            let mut r = Record::new(Key::Ssh(id));
            r.title = view::remote_title(remote);
            self.promote(r);
        }
    }
    pub(super) fn forget_recent_remote(&mut self, remote: &Remote) {
        if let Some(id) = remote.session_id(self) {
            self.recent_projects
                .retain(|r| !matches!(&r.key,Key::Ssh(k) if k==&id));
        }
    }
    fn local_record(&self, name: &str) -> Option<&Record> {
        self.recent_projects
            .iter()
            .find(|r| matches!(&r.key,Key::Local(n) if n==name))
    }
    pub(super) fn recent_local(&self, name: &str) -> Project {
        Project::resume_local(
            name.into(),
            self.local_record(name).and_then(|r| r.identity),
        )
    }
    pub(super) fn local_layout(&self, name: &str) -> Option<&Layout> {
        self.layout
            .as_ref()
            .filter(|l| l.project == name)
            .or_else(|| self.local_record(name)?.local.as_ref()?.layout.as_ref())
    }
    fn session(&self, name: &str) -> Option<(String, Vec<String>)> {
        if let Some((n, active)) = &self.recent
            && n == name
        {
            return Some((active.clone(), self.open_tabs.clone()));
        }
        let state = self.local_record(name)?.local.as_ref()?;
        Some((state.active.clone(), state.paths.clone()))
    }
}

#[derive(Default)]
pub(super) struct Picker {
    pub previous: Option<(bool, bool)>,
    pub selected: usize,
    pub menu: Option<usize>,
    pub scroll: gpui::ScrollHandle,
}

pub(super) struct Item {
    pub key: Key,
    pub title: String,
    pub detail: String,
    pub remote: bool,
    pub available: bool,
}

impl Workspace {
    fn current_key(&self) -> Option<Key> {
        match self.project.as_ref()? {
            Project::Local(local) => Some(Key::Local(local.name.clone())),
            Project::Server(remote) => remote.session_id(&self.settings).map(Key::Ssh),
        }
    }
    fn recent_server(&self, id: &str) -> Option<&Remote> {
        self.profiles
            .rows
            .iter()
            .map(|(r, _)| r)
            .find(|r| r.session_id(&self.settings).as_deref() == Some(id))
    }
    pub(super) fn recent_rows(&self, cx: &App) -> Vec<Item> {
        let current = self.current_key();
        let servers: std::collections::HashMap<_, _> = self
            .profiles
            .rows
            .iter()
            .filter_map(|(r, _)| Some((r.session_id(&self.settings)?, r)))
            .collect();
        let mut rows = Vec::new();
        for r in &self.settings.recent_projects {
            if current.as_ref() == Some(&r.key) {
                continue;
            }
            let (title, detail, available) = match &r.key {
                Key::Local(name) => {
                    let active = self
                        .settings
                        .recent
                        .as_ref()
                        .filter(|(n, _)| n == name)
                        .map(|(_, a)| a.as_str())
                        .or_else(|| r.local.as_ref().map(|s| s.active.as_str()))
                        .unwrap_or("");
                    (
                        name.clone(),
                        if active.is_empty() {
                            "Sur mon iPhone".into()
                        } else {
                            format!("Sur mon iPhone · {active}")
                        },
                        true,
                    )
                }
                Key::Ssh(id) => {
                    if let Some(&remote) = servers.get(id) {
                        let detail = if remote.is_paired() {
                            format!(
                                "SSH · Jumelage Mac · {}",
                                self.settings
                                    .remote_session(remote)
                                    .map(|s| s.layout.active.as_str())
                                    .unwrap_or("/")
                            )
                        } else {
                            format!(
                                "SSH · {}@{}:{} {}",
                                remote.user, remote.host, remote.port, remote.root
                            )
                        };
                        (view::remote_title(remote), detail, true)
                    } else {
                        let title = if r.title.is_empty() {
                            "Projet SSH".into()
                        } else {
                            r.title.clone()
                        };
                        (title, "SSH · Profil indisponible".to_string(), false)
                    }
                }
            };
            rows.push(Item {
                key: r.key.clone(),
                title,
                detail,
                available,
                remote: matches!(r.key, Key::Ssh(_)),
            });
        }
        let query = self.input.read(cx).text(cx);
        let query = query.trim();
        if query.is_empty() {
            return rows;
        }
        if query.len() > 256 {
            return vec![];
        }
        let candidates: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(id, r)| {
                fuzzy_nucleo::StringMatchCandidate::new(id, format!("{} {}", r.title, r.detail))
            })
            .collect();
        let mut items: Vec<_> = rows.into_iter().map(Some).collect();
        fuzzy_nucleo::match_strings(&candidates, query, Default::default())
            .into_iter()
            .filter_map(|m| items[m.candidate_id].take())
            .collect()
    }
    pub(super) fn open_recents(
        &mut self,
        action: &zed_actions::OpenRecent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.form, Some(Form::Recents)) {
            return self.dismiss(window, cx);
        }
        if self.busy || self.form.is_some() {
            return;
        }
        if action.create_new_window == Some(true) {
            return self.message(
                "Les fenêtres multiples ne sont pas encore disponibles",
                false,
                cx,
            );
        }
        // Flush the old selection before a quick switch cancels its debounce.
        self.remember(cx);
        self.recents = Picker {
            previous: Some((self.sidebar, self.compact_panel)),
            ..Default::default()
        };
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Recents, window, cx);
        self.refresh_profiles(cx);
    }
    pub(super) fn filter_recents(&mut self, cx: &mut Context<Self>) {
        self.recents.menu = None;
        self.recents.selected = 0;
        self.recents.scroll.scroll_to_item(0);
        cx.notify();
    }
    pub(super) fn toggle_recent_menu(&mut self, cx: &mut Context<Self>) {
        self.recents.menu = if self.recents.menu.is_none() {
            Some(0)
        } else {
            None
        };
        cx.notify();
    }
    pub(super) fn recent_source(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.form, Some(Form::Recents)) || self.recents.menu.is_none() {
            return;
        }
        self.dismiss(window, cx);
        self.sidebar = true;
        self.compact_panel = true;
        if index == 0 {
            self.panel = Panel::Projects;
            self.refresh_projects(cx);
        } else {
            self.panel = Panel::Servers;
            self.refresh_profiles(cx);
        }
        self.focus(window, cx);
        cx.notify();
    }
    pub(super) fn recent_key(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self.recents.menu {
            match command {
                Command::Confirm => self.recent_source(i, window, cx),
                Command::Dismiss => self.toggle_recent_menu(cx),
                Command::Next | Command::Previous => {
                    self.recents.menu = Some(1 - i);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if command == Command::Dismiss {
            return self.dismiss(window, cx);
        }
        let rows = self.recent_rows(cx);
        if rows.is_empty() {
            return;
        }
        let n = rows.len();
        let i = self.recents.selected.min(n - 1);
        self.recents.selected = match command {
            Command::Confirm => return self.select_recent(&rows[i].key, window, cx),
            Command::Previous => (i + n - 1) % n,
            Command::Next => (i + 1) % n,
            _ => return,
        };
        self.recents.scroll.scroll_to_item(self.recents.selected);
        cx.notify();
    }
    pub(super) fn remove_selected_recent(&mut self, cx: &mut Context<Self>) {
        if self.recents.menu.is_none()
            && let Some(item) = self.recent_rows(cx).get(self.recents.selected)
        {
            self.remove_recent(&item.key, cx);
        }
    }
    pub(super) fn remove_recent(&mut self, key: &Key, cx: &mut Context<Self>) {
        if self.busy || !self.settings.readable || !matches!(self.form, Some(Form::Recents)) {
            return;
        }
        let rows = self.recent_rows(cx);
        let Some(i) = rows.iter().position(|r| &r.key == key) else {
            return;
        };
        self.settings.recent_projects.retain(|r| &r.key != key);
        if let Key::Local(name) = key
            && self
                .settings
                .recent
                .as_ref()
                .is_some_and(|(n, _)| n == name)
        {
            self.settings.recent = None;
            self.settings.layout = None;
            self.settings.open_tabs.clear();
        }
        let selected = self.recents.selected;
        self.recents.selected = if i < selected {
            selected - 1
        } else {
            selected.min(rows.len().saturating_sub(2))
        };
        self.settings.checkpoint(cx);
        cx.notify();
    }
    pub(super) fn select_recent(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || !matches!(self.form, Some(Form::Recents))
            || !self.recent_rows(cx).iter().any(|r| &r.key == key)
        {
            return;
        }
        if let Err(e) = self.can_switch() {
            return self.message(e.to_string(), true, cx);
        }
        match key {
            Key::Local(name) => {
                self.dismiss(window, cx);
                self.open_local(name, window, cx);
            }
            Key::Ssh(id) => {
                let Some(remote) = self.recent_server(id).cloned() else {
                    self.refresh_profiles(cx);
                    return self.message(
                        "Profil SSH indisponible · Vérifiez le jumelage ou le serveur",
                        true,
                        cx,
                    );
                };
                self.dismiss(window, cx);
                if self.settings.remote_session(&remote).is_some() {
                    self.resume_remote(remote, window, cx)
                } else {
                    self.open_project(Project::Server(remote), window, cx)
                }
            }
        }
    }
    pub(super) fn open_local(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(&self.project,Some(Project::Local(p)) if p.name==name) {
            self.panel = Panel::Files;
            self.compact_panel = self.tabs.is_empty();
            self.focus(window, cx);
            cx.notify();
            return;
        }
        if let Err(e) = self.can_switch() {
            return self.message(e.to_string(), true, cx);
        }
        if let Some((active, paths)) = self.settings.session(name) {
            self.load_local_session(
                self.settings.recent_local(name),
                active,
                paths,
                true,
                window,
                cx,
            );
        } else {
            self.open_project(Project::local(name.into()), window, cx)
        }
    }
}
