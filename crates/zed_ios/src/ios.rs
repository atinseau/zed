use crate::{
    languages, ssh,
    storage::{self, Entry, Operation, Project, Remote, Reply, Settings, join, leaf, parent},
};
use anyhow::{Context as _, Result, ensure};
use assets::Assets;
use editor::{
    Editor, EditorEvent,
    actions::{Redo, Tab, Undo},
    scroll::Autoscroll,
};
use gpui::{
    App, ClipboardItem, Context, Entity, EntityInputHandler, Focusable, KeyBinding, MouseButton,
    SharedString, UpdateGlobal, Window, WindowOptions, actions, div, prelude::*, px, rgb, svg,
};
use language::Buffer;

#[path = "html.rs"]
mod html;
#[path = "html_wasm.rs"]
mod html_wasm;
#[path = "market.rs"]
mod market;
#[cfg(target_env = "sim")]
#[path = "smoke.rs"]
mod smoke;
#[path = "view.rs"]
mod view;
#[cfg(target_env = "sim")]
#[path = "workspace_smoke.rs"]
mod workspace_smoke;

actions!(
    zed_mobile,
    [
        SaveFile,
        FindText,
        NewFile,
        ShowProjects,
        ShowServers,
        ShowActions
    ]
);

struct Document {
    language: Option<std::sync::Arc<language::Language>>,
    path: String,
    editor: Entity<Editor>,
    buffer: Entity<Buffer>,
    base: String,
    dirty: bool,
    _subscription: gpui::Subscription,
}
impl Document {
    fn unchanged(&self, text: &str) -> bool {
        let mut original = self.base.clone();
        language::LineEnding::normalize(&mut original);
        original == text
    }

    fn mixed_endings(&self) -> bool {
        let crlf = self.base.matches("\r\n").count();
        let cr = self.base.matches('\r').count() - crlf;
        let lf = self.base.matches('\n').count() - crlf;
        [crlf, cr, lf]
            .into_iter()
            .filter(|count| *count > 0)
            .count()
            > 1
    }

    fn contents(&self, copy: bool, cx: &App) -> Result<String> {
        let text = self.editor.read(cx).text(cx);
        if self.unchanged(&text) {
            return Ok(self.base.clone());
        }
        if self.mixed_endings() {
            ensure!(copy, "Fins de ligne mixtes · Enregistrez une copie en LF");
            return Ok(text);
        }
        if self.base.contains("\r\n") {
            Ok(text.replace('\n', "\r\n"))
        } else if self.base.contains('\r') {
            Ok(text.replace('\n', "\r"))
        } else {
            Ok(text)
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Extensions,
    Files,
    Projects,
    Servers,
    Actions,
}

#[derive(Clone)]
enum Form {
    Extensions,
    Project,
    File,
    Folder,
    Address,
    Find,
    Trust(Remote, String),
    Discard(Entity<Editor>, String),
    Copy,
}

// Keep the write barrier on the settings object so theme changes, session
// checkpoints and profile updates all honor the same startup failure.
struct WorkspaceSettings {
    values: Settings,
    readable: bool,
}

impl std::ops::Deref for WorkspaceSettings {
    type Target = Settings;
    fn deref(&self) -> &Settings {
        &self.values
    }
}
impl std::ops::DerefMut for WorkspaceSettings {
    fn deref_mut(&mut self) -> &mut Settings {
        &mut self.values
    }
}

impl WorkspaceSettings {
    fn load() -> Result<Self> {
        // Path::exists also returns false for access errors and dangling links.
        match std::fs::symlink_metadata(storage::data().join("settings.json")) {
            Ok(metadata) => ensure!(metadata.is_file(), "Fichier de réglages non valide"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Self {
            values: Settings::load()?,
            readable: true,
        })
    }
    fn require_readable(&self) -> Result<()> {
        ensure!(
            self.readable,
            "Réglages illisibles · Restaurez le fichier et relancez Zed pour réactiver SSH et la sauvegarde des réglages"
        );
        Ok(())
    }
    fn snapshot(&self) -> Settings {
        Settings {
            servers: self.servers.clone(),
            pins: self.pins.clone(),
            recent: self.recent.clone(),
            open_tabs: self.open_tabs.clone(),
            editor_theme: self.editor_theme.clone(),
        }
    }

    fn change(
        &mut self,
        edit: impl FnOnce(&mut Settings),
        persist: impl FnOnce(&Settings) -> Result<()>,
    ) -> Result<()> {
        self.require_readable()?;
        let mut candidate = self.snapshot();
        edit(&mut candidate);
        persist(&candidate)?;
        self.values = candidate;
        Ok(())
    }

    fn save(&self) -> Result<()> {
        self.require_readable()?;
        self.values.save()
    }
}

struct Session {
    project: Project,
    dir: String,
    entries: Vec<Entry>,
    documents: Vec<(String, String)>,
    skipped: Vec<String>,
    active: String,
}

impl Session {
    fn read(name: String, active: String, mut paths: Vec<String>) -> Result<Self> {
        let project = Project::Local(name);
        let mut dir = parent(&active).to_owned();
        let list = |path| storage::perform(&project, path, &Operation::List, None);
        let listing = list(&dir).or_else(|error| {
            if dir.is_empty() {
                return Err(error);
            }
            dir.clear();
            list(&dir)
        })?;
        let Reply::Entries(entries) = listing else {
            anyhow::bail!("Dossier inaccessible")
        };
        if !active.is_empty() && !paths.iter().take(12).any(|path| path == &active) {
            paths.insert(0, active.clone());
        }
        let mut seen = std::collections::HashSet::new();
        let mut documents = Vec::new();
        let mut skipped = Vec::new();
        for path in paths
            .into_iter()
            .filter(|path| seen.insert(path.clone()))
            .take(12)
        {
            match storage::perform(&project, &path, &Operation::Read, None) {
                Ok(Reply::Document(text)) => {
                    // Loading the cached result on the UI thread also reports grammar errors.
                    if let Err(error) = languages::prepare(&path) {
                        eprintln!("Grammar: {error:#}");
                    }
                    documents.push((path, text));
                }
                _ => skipped.push(path),
            }
        }
        Ok(Self {
            project,
            dir,
            entries,
            documents,
            skipped,
            active,
        })
    }
}

struct Workspace {
    html_items: Vec<html::Item>,
    html_generation: u64,
    menu_open: bool,
    file_menu_open: bool,
    market: market::Market,
    settings: WorkspaceSettings,
    project: Option<Project>,
    locals: Vec<String>,
    panel: Panel,
    sidebar: bool,
    compact_panel: bool,
    dir: String,
    entries: Vec<Entry>,
    tabs: Vec<Document>,
    skipped: Vec<String>,
    active: usize,
    busy: bool,
    notice: String,
    clear_notice: Option<gpui::Task<()>>,
    error: bool,
    form: Option<Form>,
    input: Entity<Editor>,
    input_events: Option<gpui::Subscription>,
    query: String,
}

fn take_return(text: &mut String) -> Result<bool> {
    let Some(offset) = text.find('\n') else {
        return Ok(false);
    };
    text.remove(offset);
    ensure!(!text.contains('\n'), "Saisissez une seule ligne");
    Ok(true)
}

impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut notice = String::new();
        let settings = WorkspaceSettings::load().unwrap_or_else(|e| {
            notice = format!("Réglages : {e}");
            WorkspaceSettings {
                values: Settings::default(),
                readable: false,
            }
        });
        let locals = storage::local_projects().unwrap_or_else(|e| {
            notice = e.to_string();
            Vec::new()
        });
        let input = cx.new(|cx| Editor::single_line(window, cx));
        Self {
            settings,
            market: market::Market::default(),
            html_items: vec![],
            html_generation: 0,
            menu_open: false,
            file_menu_open: false,
            project: None,
            locals,
            panel: Panel::Projects,
            sidebar: true,
            compact_panel: false,
            dir: String::new(),
            entries: vec![],
            tabs: vec![],
            skipped: vec![],
            active: 0,
            busy: false,
            error: !notice.is_empty(),
            notice,
            clear_notice: None,
            form: None,
            input,
            input_events: None,
            query: String::new(),
        }
    }
    fn choose_html_item(&mut self, item: &html::Item, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_html(item, window, cx);
        // Only reveal the selection accepted by the HTML handler. Item offsets
        // may refer to a superseded request.
        if item.insert.is_none()
            && let Some(tab) = self.tabs.get(self.active)
        {
            tab.editor.update(cx, |editor, cx| {
                let range = editor.selections.newest_anchor().range();
                editor.unfold_ranges(&[range], false, false, cx);
                editor.request_autoscroll(Autoscroll::center(), cx);
            });
        }
    }

    fn focus(&self, w: &mut Window, cx: &mut App) {
        if let Some(tab) = self.tabs.get(self.active) {
            w.focus(&tab.editor.focus_handle(cx), cx);
        }
    }
    fn message(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.notice = text.into();
        self.error = error;
        self.clear_notice = (!error && !self.busy).then(|| {
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
                if let Err(error) = view.update(cx, |this, cx| {
                    this.notice.clear();
                    cx.notify();
                }) {
                    eprintln!("Notice timer: {error}");
                }
            })
        });
        cx.notify();
    }
    fn present(&mut self, form: Form, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.notice.clear();
        let hint = match &form {
            Form::Address => "utilisateur@serveur:22/chemin",
            Form::Extensions => "Nom ou identifiant de l’extension",
            Form::Find => "Rechercher dans le fichier",
            Form::Project => "Nom du projet",
            Form::File | Form::Copy => "Nom du fichier, par ex. main.rs",
            Form::Folder => "Nom du dossier",
            Form::Trust(..) | Form::Discard(..) => "",
        };
        self.input = cx.new(|cx| {
            let mut field = Editor::single_line(w, cx);
            field.set_placeholder_text(hint, w, cx);
            if matches!(form, Form::Find) {
                field.set_text(self.query.clone(), w, cx);
            }
            field
        });
        self.input_events = None;
        if !matches!(form, Form::Trust(..) | Form::Discard(..)) {
            self.input_events =
                Some(
                    cx.subscribe_in(&self.input, w, |this, ed, event: &EditorEvent, w, c| {
                        if matches!(event, EditorEvent::BufferEdited) && ed == &this.input {
                            let mut text = ed.read(c).text(c);
                            match take_return(&mut text) {
                                Ok(true) => {}
                                Ok(false) => return,
                                Err(error) => return this.message(error.to_string(), true, c),
                            }
                            ed.update(c, |ed, c| ed.set_text(text, w, c));
                            this.submit(w, c);
                        }
                    }),
                );
            w.focus(&self.input.focus_handle(cx), cx);
            w.request_virtual_keyboard();
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.form = Some(form);
        cx.notify();
    }
    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.input_events = None;
        self.notice.clear();
        self.focus(w, cx);
        w.dismiss_virtual_keyboard();
        cx.notify();
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.apply(w, cx) {
            self.message(format!("{e:#}"), true, cx);
        }
    }
    fn apply(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let Some(form) = self.form.clone() else {
            return Ok(());
        };
        let input = self.input.read(cx).text(cx);
        ensure!(!input.contains(['\r', '\n']), "Saisissez une seule ligne");
        let text = if matches!(form, Form::Find) {
            input
        } else {
            input.trim().to_owned()
        };
        if self.busy {
            return Ok(());
        }
        match form {
            Form::Extensions => {
                self.dismiss(w, cx);
                self.refresh_extensions(text, cx);
            }
            Form::Project => {
                self.can_switch()?;
                storage::new_project(&text)?;
                self.locals = storage::local_projects()?;
                self.dismiss(w, cx);
                self.open_project(Project::Local(text), w, cx);
            }
            Form::File | Form::Folder | Form::Copy => {
                ensure!(
                    storage::valid(&text) && text != ".DS_Store",
                    "Nom non valide ou réservé"
                );
                let path = join(&self.dir, &text);
                ensure!(
                    !self.tabs.iter().any(|tab| tab.path == path),
                    "Fichier déjà ouvert"
                );
                let op = if matches!(form, Form::Folder) {
                    Operation::NewFolder
                } else if matches!(form, Form::Copy) {
                    Operation::Copy(
                        self.tabs
                            .get(self.active)
                            .context("Aucun fichier")?
                            .contents(true, cx)?,
                    )
                } else {
                    Operation::NewFile
                };
                self.dismiss(w, cx);
                self.execute(path, op, w, cx);
            }
            Form::Find => {
                ensure!(!text.is_empty(), "Saisissez le texte à rechercher");
                let tab = self.tabs.get(self.active).context("Ouvrez un fichier")?;
                let full = tab.editor.read(cx).text(cx);
                let editor = tab.editor.read(cx);
                let selection = editor
                    .selections
                    .newest::<editor::MultiBufferOffset>(&editor.display_snapshot(cx))
                    .range();
                let start = if text == self.query
                    && full.get(selection.start.0..selection.end.0) == Some(text.as_str())
                {
                    selection.end.0
                } else {
                    0
                };
                let offset = full
                    .get(start..)
                    .and_then(|s| s.find(&text))
                    .map(|n| n + start)
                    .or_else(|| full.find(&text))
                    .context("Aucun résultat")?;
                self.query = text;
                tab.editor.update(cx, |editor, cx| {
                    editor.change_selections(
                        editor::SelectionEffects::scroll(Autoscroll::center()).unfold(),
                        w,
                        cx,
                        |selections| {
                            selections.select_ranges([editor::MultiBufferOffset(offset)
                                ..editor::MultiBufferOffset(offset + self.query.len())]);
                        },
                    );
                });
                self.dismiss(w, cx);
            }
            Form::Address => {
                self.settings.require_readable()?;
                let remote = Remote::parse(&text)?;
                if !self.settings.servers.contains(&remote) {
                    self.settings.change(
                        |settings| settings.servers.push(remote.clone()),
                        Settings::save,
                    )?;
                }
                self.dismiss(w, cx);
                self.open_project(Project::Server(remote), w, cx);
            }
            Form::Discard(editor, _) => {
                self.dismiss(w, cx);
                if let Some(i) = self.tabs.iter().position(|tab| tab.editor == editor) {
                    self.tabs[i].dirty = false;
                    self.close(i, w, cx);
                }
            }
            Form::Trust(remote, key) => {
                self.settings.require_readable()?;
                self.settings.change(
                    |settings| {
                        settings.pins.insert(remote.endpoint(), key);
                    },
                    Settings::save,
                )?;
                self.dismiss(w, cx);
                self.open_project(Project::Server(remote), w, cx);
            }
        }
        Ok(())
    }
    fn can_switch(&self) -> Result<()> {
        ensure!(!self.busy, "Transfert en cours");
        ensure!(
            !self.tabs.iter().any(|d| d.dirty),
            "Enregistrez les onglets modifiés avant de changer de projet"
        );
        Ok(())
    }
    fn open_project(&mut self, project: Project, w: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.can_switch() {
            self.message(e.to_string(), true, cx);
            return;
        }
        self.start(project, String::new(), Operation::List, w, cx);
    }
    fn execute(&mut self, path: String, op: Operation, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.project.clone() {
            self.start(project, path, op, w, cx);
        }
    }
    fn start(
        &mut self,
        project: Project,
        path: String,
        op: Operation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if matches!(project, Project::Server(_))
            && let Err(error) = self.settings.require_readable()
        {
            self.message(error.to_string(), true, cx);
            return;
        }
        self.busy = true;
        self.message(
            if matches!(op, Operation::Save { .. }) {
                format!("Enregistrement de {path}…")
            } else if matches!(project, Project::Server(_)) {
                "SSH…".to_owned()
            } else {
                "Ouverture…".to_owned()
            },
            false,
            cx,
        );
        let pin = match &project {
            Project::Local(_) => None,
            Project::Server(server) => storage::pin(server, &self.settings),
        };
        let saving = if matches!(op, Operation::Save { .. }) {
            self.tabs
                .get(self.active)
                .map(|tab| (tab.editor.clone(), tab.buffer.read(cx).text_snapshot()))
        } else {
            None
        };
        let request = (project.clone(), path.clone(), op.clone());
        let job = cx.background_spawn(async move {
            storage::perform(&request.0, &request.1, &request.2, pin)
        });
        cx.spawn_in(w, async move |this, cx| {
            let response = job.await;
            if let Err(error) = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.notice.clear();
                match response {
                    Ok(Reply::Trust(key)) => {
                        if let Project::Server(remote) = project {
                            this.present(Form::Trust(remote, key), w, cx);
                        }
                    }
                    Ok(Reply::Entries(entries)) => {
                        if this.project.as_ref() != Some(&project) {
                            if let Err(e) = this.can_switch() {
                                this.message(e.to_string(), true, cx);
                                return;
                            }
                            this.tabs.clear();
                            this.skipped.clear();
                            this.active = 0;
                            this.project = Some(project);
                        }
                        this.dir = path;
                        this.entries = entries;
                        this.panel = Panel::Files;
                        this.sidebar = true;
                        this.compact_panel = true;
                        this.remember(cx);
                    }
                    Ok(Reply::Document(text)) => this.open_document(path, text, w, cx),
                    Ok(Reply::Created) => {
                        let folder = matches!(op, Operation::NewFolder);
                        if !this.entries.iter().any(|e| e.name == leaf(&path)) {
                            this.entries.push(Entry {
                                name: leaf(&path).into(),
                                folder,
                            });
                            this.entries = storage::sorted(std::mem::take(&mut this.entries));
                        }
                        if !folder {
                            let text = if let Operation::Copy(data) = op {
                                data
                            } else {
                                String::new()
                            };
                            this.open_document(path, text, w, cx);
                        }
                    }
                    Ok(Reply::Saved) => {
                        if let Operation::Save { text, .. } = op
                            && let Some((editor, snapshot)) = saving
                        {
                            this.saved(&editor, snapshot, text, cx);
                        }
                    }
                    Err(e) => this.message(format!("{e:#}"), true, cx),
                }
                cx.notify();
            }) {
                eprintln!("View closed: {error}");
            }
        })
        .detach();
    }
    fn remember(&mut self, cx: &mut Context<Self>) {
        if !self.settings.readable {
            return;
        }
        if let Some(Project::Local(name)) = &self.project {
            self.settings.open_tabs = self
                .skipped
                .iter()
                .cloned()
                .chain(self.tabs.iter().map(|tab| tab.path.clone()))
                .take(12)
                .collect();
            self.settings.recent = Some((
                name.clone(),
                self.tabs
                    .get(self.active)
                    .map(|t| t.path.clone())
                    .unwrap_or_default(),
            ));
            if let Err(e) = self.settings.save() {
                self.message(e.to_string(), true, cx);
            }
        }
    }
    fn activate(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.html_generation += 1;
        self.html_items.clear();
        self.menu_open = false;
        self.file_menu_open = false;
        self.active = index;
        self.compact_panel = false;
        self.focus(w, cx);
        if !self.busy && !self.error {
            self.notice.clear();
        }
        self.remember(cx);
        cx.notify();
    }
    fn close(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].dirty {
            self.present(
                Form::Discard(
                    self.tabs[index].editor.clone(),
                    self.tabs[index].path.clone(),
                ),
                w,
                cx,
            );
            return;
        }
        self.html_generation += 1;
        self.html_items.clear();
        self.tabs.remove(index);
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.tabs.is_empty() {
            self.panel = Panel::Files;
            self.sidebar = true;
        }
        self.focus(w, cx);
        self.remember(cx);
        cx.notify();
    }
    fn choose(&mut self, path: String, folder: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !folder && let Some(i) = self.tabs.iter().position(|tab| tab.path == path) {
            self.activate(i, w, cx);
            return;
        }
        self.execute(
            path,
            if folder {
                Operation::List
            } else {
                Operation::Read
            },
            w,
            cx,
        );
    }
    fn open_document(
        &mut self,
        path: String,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            self.activate(index, w, cx);
            return;
        }
        self.skipped.retain(|skipped| skipped != &path);
        self.add_document(path, text, w, cx);
        self.activate(self.tabs.len() - 1, w, cx);
    }

    fn add_document(&mut self, path: String, text: String, w: &mut Window, cx: &mut Context<Self>) {
        let language = if html::matches(&path) {
            self.market.html.as_ref().map(|h| h.language.clone())
        } else {
            languages::load(&path, cx).unwrap_or_else(|err| {
                self.message(format!("Grammaire : {err}"), true, cx);
                None
            })
        };
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(text.clone(), cx);
            if let Some(language) = language.clone() {
                buffer.set_language(Some(language), cx);
            }
            buffer
        });
        let editor = cx.new(|cx| Editor::for_buffer(buffer.clone(), None, w, cx));
        let subscription = cx.subscribe_in(&editor, w, |this, ed, event: &EditorEvent, w, cx| {
            if !matches!(event, EditorEvent::BufferEdited) {
                return;
            }
            let Some(tab) = this.tabs.iter_mut().find(|tab| tab.editor == *ed) else {
                return;
            };
            let buffer = tab.buffer.read(cx);
            tab.dirty = buffer.is_dirty();
            let auto = buffer.len() <= 64 * 1024;
            if this
                .tabs
                .get(this.active)
                .is_some_and(|tab| tab.editor == *ed && html::matches(&tab.path))
            {
                this.html_items.clear();
                this.html_generation += 1;
                if auto {
                    this.html_command("auto", w, cx);
                }
            }
            cx.notify();
        });
        self.tabs.push(Document {
            language,
            path,
            editor,
            buffer,
            base: text,
            dirty: false,
            _subscription: subscription,
        });
    }
    fn saved(
        &mut self,
        editor: &Entity<Editor>,
        snapshot: language::TextBufferSnapshot,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.editor == *editor) {
            tab.base = text;
            // Mark only the version sent to storage. Later edits must stay dirty.
            tab.buffer.update(cx, |buffer, cx| {
                buffer.did_save(snapshot.version().clone(), None, cx)
            });
            tab.dirty = tab.buffer.read(cx).is_dirty();
            let notice = if tab.dirty {
                format!("{} · Modifications récentes non enregistrées", tab.path)
            } else {
                format!("{} · Enregistré", tab.path)
            };
            let dirty = tab.dirty;
            self.message(notice, dirty, cx);
        }
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            self.message(
                "Transfert en cours · Réessayez d’enregistrer ensuite",
                true,
                cx,
            );
            return;
        }
        if let Some(tab) = self.tabs.get(self.active) {
            let path = tab.path.clone();
            let text = match tab.contents(false, cx) {
                Ok(text) => text,
                Err(error) => return self.message(error.to_string(), true, cx),
            };
            let base = tab.base.clone();
            self.execute(path, Operation::Save { base, text }, w, cx);
        }
    }
    fn toggle(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            self.dismiss(w, cx);
        }
        if panel == Panel::Projects
            && let Ok(locals) = storage::local_projects()
        {
            self.locals = locals;
        }
        self.menu_open = false;
        self.file_menu_open = false;
        let same = self.panel == panel;
        if Self::wide(w) {
            self.sidebar = !same || !self.sidebar;
        } else {
            self.compact_panel = !same || !self.compact_panel;
        }
        self.panel = panel;
        if panel == Panel::Extensions && self.market.items.is_empty() && !same {
            self.refresh_extensions(String::new(), cx);
        }
        if !self.busy && !self.error {
            self.notice.clear();
        }
        w.dismiss_virtual_keyboard();
        cx.notify();
    }
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, active)) = self.settings.recent.clone() else {
            return;
        };
        let paths = self.settings.open_tabs.clone();
        self.busy = true;
        self.message("Restauration des onglets…", false, cx);
        let job = cx.background_spawn(async move { Session::read(name, active, paths) });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = job.await;
            if let Err(error) = workspace.update_in(cx, |workspace, window, cx| {
                workspace.busy = false;
                workspace.notice.clear();
                match result {
                    Ok(session) => workspace.restore_session(session, window, cx),
                    Err(error) => workspace.message(format!("Restauration · {error:#}"), true, cx),
                }
            }) {
                eprintln!("Session: {error}");
            }
        })
        .detach();
    }

    fn restore_session(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.project = Some(session.project);
        self.panel = Panel::Files;
        self.dir = session.dir;
        self.entries = session.entries;
        self.skipped = session.skipped;
        // The persisted session is already the checkpoint. Rewriting it while
        // restoring could discard a temporarily unavailable file or active path.
        for (path, text) in session.documents {
            self.add_document(path, text, window, cx);
        }
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.path == session.active)
            .unwrap_or_default();
        self.focus(window, cx);
        if !self.skipped.is_empty() {
            self.message(
                format!(
                    "{} fichier(s) inaccessible(s) · {}",
                    self.skipped.len(),
                    self.skipped.join(", ")
                ),
                true,
                cx,
            );
        }
        cx.notify();
    }
}
pub fn run() -> Result<()> {
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            gpui_platform_ios::ios::set_status_bar_style(
                gpui_platform_ios::StatusBarContentStyle::Light,
            );
            zed_actions::init();
            release_channel::init(semver::Version::new(1, 34, 0), cx);
            settings::init(cx);
            settings::SettingsStore::update_global(cx, |store, cx| {
                let result = store.set_user_settings(include_str!("../settings.json"), cx);
                if let settings::ParseStatus::Failed { error } = result.parse_status {
                    eprintln!("iOS settings failed: {error}");
                }
            });
            if let Err(error) = Assets.load_fonts(cx) {
                eprintln!("Font loading failed: {error:#}");
            }
            theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
            editor::init(cx);
            match settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            ) {
                Ok(bindings) => cx.bind_keys(bindings),
                Err(error) => eprintln!("Keymap failed: {error:#}"),
            }
            let opening = cx.open_window(WindowOptions::default(), move |window, cx| {
                cx.bind_keys([
                    KeyBinding::new("cmd-s", SaveFile, None),
                    KeyBinding::new("cmd-f", FindText, None),
                    KeyBinding::new("cmd-n", NewFile, None),
                    KeyBinding::new("cmd-shift-o", ShowProjects, None),
                    KeyBinding::new("cmd-shift-r", ShowServers, None),
                    KeyBinding::new("cmd-shift-p", ShowActions, None),
                ]);
                let view = cx.new(|cx| Workspace::new(window, cx));
                view.update(cx, |this, cx| {
                    if let Err(e) = this.market.restore(cx) {
                        this.message(format!("Extensions · {e}"), true, cx);
                    }
                    if let Some(name) = this.settings.editor_theme.clone()
                        && let Err(e) = this.choose_theme(&name, cx)
                    {
                        this.message(format!("Thème · {e}"), true, cx);
                    }
                    #[cfg(target_env = "sim")]
                    if std::env::var_os("ZED_IOS_SMOKE").is_some() {
                        if let Err(e) = smoke::check(window, cx)
                            .and_then(|()| workspace_smoke::check(window, cx))
                        {
                            eprintln!("Smoke failed: {e:#}");
                        }
                    }
                    this.restore(window, cx);
                    #[cfg(target_env = "sim")]
                    smoke::market_test(this, window, cx);
                    if let Err(e) = ssh::public_key().and_then(|s| {
                        storage::atomic(&storage::data().join("id_ed25519.pub"), s.as_bytes())
                    }) {
                        this.message(format!("SSH : {e:#}"), true, cx);
                    }
                });
                view
            });
            cx.spawn(async move |_| match opening.await {
                Ok(_) => eprintln!("ZED_IOS_WINDOW_OK"),
                Err(error) => eprintln!("Window failed: {error:#}"),
            })
            .detach();
            cx.activate(true);
        });
    Ok(())
}
