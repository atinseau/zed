use crate::source_control::{
    self, Command as GitCommand,
    sync::{Destination, Mode as SyncMode, Transfer},
};
use crate::{
    languages, ssh,
    storage::{
        self, DocumentParent, Entry, Operation, Project, Remote, Reply, Settings, join, leaf,
        parent,
    },
};
#[path = "agent.rs"]
mod agent;
#[path = "agent_access.rs"]
mod agent_access;
#[path = "agent_queue.rs"]
mod agent_queue;
#[path = "agent_profiles.rs"]
pub(crate) mod agent_profiles;
#[path = "debug.rs"]
pub(crate) mod debug;
#[path = "notebook.rs"]
pub(crate) mod notebook;
#[path = "predictions.rs"]
mod predictions;
#[path = "recents.rs"]
pub(crate) mod recents;
#[path = "remote_session.rs"]
pub(crate) mod remote_session;
#[path = "repl.rs"]
pub(crate) mod repl;
#[path = "session_wire.rs"]
pub(crate) mod session_wire;
#[path = "tab_session.rs"]
pub(crate) mod tab_session;
use zed_actions::debugger;
#[path = "tasks.rs"]
pub(crate) mod tasks;
#[path = "thread_exchange.rs"]
mod thread_exchange;
#[path = "thread_history.rs"]
mod thread_history;
#[path = "thread_markdown.rs"]
mod thread_markdown;
use thread_markdown::AfterDraft;
#[path = "toolchains.rs"]
pub(crate) mod toolchains;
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
use std::collections::VecDeque;
use theme::ActiveTheme;

#[path = "directory_context.rs"]
mod directory_context;
#[path = "context_picker.rs"]
mod context_picker;
#[path = "diagnostic_context.rs"]
mod diagnostic_context;
#[path = "thread_mention.rs"]
mod thread_mention;
#[path = "composer.rs"]
mod composer;
#[path = "blame.rs"]
mod blame;
#[path = "branch_switch.rs"]
mod branch_switch;
#[path = "clone_project.rs"]
mod clone_project;
#[path = "editor_commands.rs"]
mod editor_commands;
#[path = "modal.rs"]
pub(crate) mod modal;
use editor_commands::{Command, EditorCommands};
#[path = "entry_rename.rs"]
mod entry_rename;
#[path = "ex.rs"]
mod ex;
#[path = "finder.rs"]
mod finder;
#[path = "language_tools.rs"]
mod language_tools;
#[path = "extension_wasm.rs"]
mod extension_wasm;
#[path = "market.rs"]
mod market;
#[path = "modal_find.rs"]
mod modal_find;
#[path = "navigation.rs"]
mod navigation;
#[path = "document_selectors.rs"]
mod document_selectors;
#[path = "palette.rs"]
mod palette;
#[path = "project_find.rs"]
mod project_find;
#[path = "recovery.rs"]
mod recovery;
#[path = "save_all.rs"]
mod save_all;
#[path = "search.rs"]
mod search;
#[path = "semantic.rs"]
pub(crate) mod semantic;
#[cfg(target_env = "sim")]
#[path = "smoke.rs"]
mod smoke;
#[path = "snippets.rs"]
mod snippets;
#[path = "bookmarks.rs"]
pub(crate) mod bookmarks;
#[path = "symbol_context.rs"]
mod symbol_context;
#[path = "symbols.rs"]
mod symbols;
#[path = "trash.rs"]
mod trash;
use semantic::{Method, diagnostics, rename};
#[path = "view.rs"]
mod view;
#[cfg(target_env = "sim")]
#[path = "workspace_smoke.rs"]
mod workspace_smoke;

actions!(
    zed_mobile,
    [FindText, NewFile, ShowProjects, ShowServers, ShowActions]
);

enum Completion {
    TreeOpen(view::entry_open::Request),
    Markdown(view::preview::Mode, String),
    PrepareEntry(entry_rename::Intent),
    BrowseTree(Option<String>),
    ReplayEntry(entry_rename::Direction),
    Reopen(Box<tab_session::Closed>),
    RevealTab(gpui::EntityId),
    Navigate(Box<navigation::Move>),
    Jump(finder::Position),
    Save(PendingSave, Option<language::LineEnding>),
    SaveDraft(Entity<Editor>, language::TextBufferSnapshot, AfterDraft),
    Call(Box<semantic::calls::Jump>),
    Reveal(project_find::Destination, Option<Box<diagnostics::Pending>>),
}
struct PendingSave {
    editor: Entity<Editor>,
    snapshot: language::TextBufferSnapshot,
    close: Option<tab_session::Batch>,
}

#[derive(Clone, Copy)]
enum LineEndings {
    Lf,
    Cr,
    CrLf,
    Mixed,
}

impl LineEndings {
    fn detect(text: &str) -> Self {
        if !text.contains('\r') {
            return Self::Lf;
        }
        let pairs = text.matches("\r\n").count();
        match (
            pairs,
            text.matches('\r').count(),
            text.matches('\n').count(),
        ) {
            (0, _, 0) => Self::Cr,
            (_, cr, lf) if pairs == cr && pairs == lf => Self::CrLf,
            _ => Self::Mixed,
        }
    }
}

struct Document {
    marks: bookmarks::Marks,
    draft_title: Option<String>,
    notebook: Option<notebook::State>,
    conflicts: Option<view::conflicts::Review>,
    predictions: Option<predictions::Handle>,
    format_on_save: bool,
    pinned: bool,
    blame: blame::State,
    journal: recovery::Journal,
    thread: agent::Thread,
    parent: DocumentParent,
    language: Option<std::sync::Arc<language::Language>>,
    language_override: Option<&'static str>,
    path: String,
    editor: Entity<Editor>,
    buffer: Entity<Buffer>,
    base: String,
    // Saving a single line removes all separators from the conflict base.
    line_endings: LineEndings,
    dirty: bool,
    query: String,
    find_draft: Option<Entity<Editor>>,
    find: search::Controls,
    ex_history: crate::buffer_find::History,
    _subscription: gpui::Subscription,
    _completion_observer: gpui::Subscription,
}
impl Document {
    fn language_name(&self) -> SharedString {
        self.language
            .as_ref()
            .map(|language| language.name().into())
            .unwrap_or_else(|| "Texte".into())
    }

    fn unchanged(&self, text: &str) -> bool {
        let mut original = self.base.clone();
        language::LineEnding::normalize(&mut original);
        original == text
    }

    fn contents(&self, copy: bool, cx: &App) -> Result<String> {
        let editor = self.editor.read(cx);
        ensure!(copy || !editor.read_only(cx), storage::READ_ONLY);
        let text = editor.text(cx);
        if self.unchanged(&text) {
            return Ok(self.base.clone());
        }
        match self.line_endings {
            LineEndings::Lf => Ok(text),
            LineEndings::Cr => Ok(text.replace('\n', "\r")),
            LineEndings::CrLf => Ok(text.replace('\n', "\r\n")),
            LineEndings::Mixed => {
                ensure!(copy, "Fins de ligne mixtes · Enregistrez une copie en LF");
                Ok(text)
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Environments,
    Repl,
    Debug,
    Tasks,
    Search,
    Outline,
    Git,
    Agent,
    Extensions,
    Files,
    Projects,
    Servers,
    Actions,
}

#[derive(Clone)]
enum Form {
    SwitchTabs,
    QuickOpen,
    Recents,
    Symbols,
    Bookmark(bookmarks::Prompt),
    Rename,
    RenameEntry(std::sync::Arc<storage::RenameSource>),
    Download(std::sync::Arc<view::download::Plan>),
    AddToolchain,
    GoToLine,
    ProjectFind(workspace::DeploySearch),
    ProjectReplace,
    ProjectFilter,
    GitFilter,
    Stash(source_control::stash::Kind),
    StashFilter,
    CloneUrl,
    CloneName(String),
    CloneConfirm(String, String),
    RemoteName,
    RemoteUrl(String),
    GitTransfer(SyncMode, Destination, String),
    BranchFilter,
    RenameBranch(String, String),
    TrackBranch(String, String),
    Commit,
    Merge(String),
    Branch,
    ThreadFilter(String),
    ThreadName(String, String),
    Trash(storage::TrashRequest, Option<entry_rename::Direction>),
    TrashList(std::sync::Arc<[storage::TrashItem]>),
    ThreadDelete(String, String),
    ThreadImport(std::sync::Arc<thread_exchange::Import>),
    AgentProfile(String, bool),
    Prompt(bool),
    Follow(agent_queue::Composer),
    Provider,
    Model,
    ActionFilter,
    ExtensionVersion,
    Extensions,
    Project,
    File,
    Folder,
    Address,
    Find,
    ModalFind,
    Ex,
    Trust(Remote, String),
    Close(Entity<Editor>, String, tab_session::Batch),
    Copy,
    Draft(Entity<Editor>, AfterDraft),
}

#[path = "workspace_settings.rs"]
mod workspace_settings;
use workspace_settings::{Profiles, WorkspaceSettings};

pub(crate) const MAX_RESTORED_TABS: usize = 12;

fn prepare_document(path: &str, operation: &Operation) {
    // The UI applies the current theme and surfaces any cached grammar error.
    if matches!(
        operation,
        Operation::Read | Operation::NewFile | Operation::Copy(_)
    ) {
        if let Err(error) = languages::prepare(path) {
            eprintln!("Grammar: {error:#}");
        }
        if languages::markdown(path) {
            languages::markdown_languages();
        }
    }
}

fn list_directory(project: &Project, path: &str, pin: Option<String>) -> Result<Vec<Entry>> {
    let Reply::Entries(entries) = storage::perform(project, path, &Operation::List, pin)? else {
        anyhow::bail!("Dossier inaccessible")
    };
    Ok(entries)
}

struct PreparedText {
    read_only: bool,
    parent: DocumentParent,
    base: String,
    line_endings: LineEndings,
    normalized: language::Rope,
    buffer_ending: language::LineEnding,
}

impl PreparedText {
    fn new(base: String, parent: DocumentParent) -> Self {
        Self::from_file(base, parent, false)
    }

    fn from_file(base: String, parent: DocumentParent, read_only: bool) -> Self {
        let mut text = base.clone();
        let line_endings = LineEndings::detect(&base);
        let buffer_ending = match line_endings {
            LineEndings::CrLf => language::LineEnding::Windows,
            _ => language::LineEnding::detect(&text),
        };
        language::LineEnding::normalize(&mut text);
        Self {
            parent,
            read_only,
            line_endings,
            base,
            normalized: language::Rope::from(text.as_str()),
            buffer_ending,
        }
    }
}

struct Session {
    project: Project,
    directory: String,
    entries: Vec<Entry>,
    listing_error: Option<String>,
    documents: VecDeque<(String, PreparedText)>,
    skipped: Vec<String>,
    active: String,
}

impl Session {
    #[cfg(target_env = "sim")]
    fn read(name: String, active: String, paths: Vec<String>) -> Result<Self> {
        Self::read_in(Project::local(name), active, paths)
    }
    fn read_in(project: Project, active: String, mut paths: Vec<String>) -> Result<Self> {
        let mut directory = parent(&active).to_owned();
        let list = |path: &str| list_directory(&project, path, None);
        let listing = list(&directory).or_else(|error| {
            if directory.is_empty() {
                return Err(error);
            }
            directory.clear();
            list(&directory)
        });
        if !active.is_empty()
            && !paths
                .iter()
                .take(MAX_RESTORED_TABS)
                .any(|path| path == &active)
        {
            paths.insert(0, active.clone());
        }
        let mut seen = std::collections::HashSet::new();
        let mut documents = VecDeque::new();
        let mut skipped = Vec::new();
        for path in paths
            .into_iter()
            .filter(|path| seen.insert(path.clone()))
            .take(MAX_RESTORED_TABS)
        {
            match storage::perform(&project, &path, &Operation::Read, None) {
                Ok(Reply::Document(text, parent, read_only)) => {
                    prepare_document(&path, &Operation::Read);
                    documents.push_back((path, PreparedText::from_file(text, parent, read_only)));
                }
                _ => skipped.push(path),
            }
        }
        // A rescue copy can take the root over the listing limit. Direct reads
        // still validate each saved path and pin its parent independently.
        let (entries, listing_error) = match listing {
            Ok(entries) => (entries, None),
            Err(error) if documents.is_empty() => return Err(error),
            Err(error) => (Vec::new(), Some(format!("Fichiers · {error:#}"))),
        };
        Ok(Self {
            project,
            directory,
            entries,
            listing_error,
            documents,
            skipped,
            active,
        })
    }
}

struct Workspace {
    previous_drafts: Vec<std::path::PathBuf>,
    environments: toolchains::Selector,
    environment_focus: gpui::FocusHandle,
    repl: repl::State,
    debug: debug::State,
    debug_focus: gpui::FocusHandle,
    jobs: tasks::Jobs,
    git_report: Option<source_control::Report>,
    git_error: String,
    git_options: bool,
    git_tabs: view::git_tabs::Tabs,
    review: view::comparison_view::Review,
    graph: view::git_graph::Graph,
    stash: view::stash_view::State,
    git_selection: crate::git_listing::Selection,
    git_scroll: gpui::ScrollHandle,
    language_items: Vec<language_tools::Item>,
    language_generation: u64,
    menu_open: bool,
    file_menu_open: bool,
    submenu: view::panes::Menu,
    split: Option<view::panes::Split>,
    picture: Option<view::picture::Picture>,
    preview: view::preview::State,
    market: market::Market,
    history_queue: thread_history::Queue,
    position_task: Option<gpui::Task<()>>,
    settings: WorkspaceSettings,
    profiles: Profiles,
    recents: recents::Picker,
    project: Option<Project>,
    locals: Vec<String>,
    project_refresh: Option<gpui::Task<()>>,
    panel: Panel,
    sidebar: bool,
    compact_panel: bool,
    pending_command: Option<(Entity<Editor>, Box<dyn gpui::Action>)>,
    #[cfg(target_env = "sim")]
    touch_test: bool,
    directory: String,
    entries: Vec<Entry>,
    tabs: Vec<Document>,
    closed: VecDeque<tab_session::Closed>,
    tab_history: Vec<gpui::EntityId>,
    tab_picker: Option<view::tab_switcher::Picker>,
    alternate: Option<gpui::EntityId>,
    trash_focus: gpui::FocusHandle,
    tree_focus: gpui::FocusHandle,
    tabs_focus: gpui::FocusHandle,
    diagnostic_focus: gpui::FocusHandle,
    diagnostic_generation: usize,
    include_warnings: bool,
    ending_focus: gpui::FocusHandle,
    tree_selection: Option<String>,
    tree_menu: bool,
    tree_open_menu: bool,
    tree_nav: view::tree_navigation::State,
    tree_preview: Option<gpui::EntityId>,
    entry_history: entry_rename::History,
    file_scroll: gpui::ScrollHandle,
    tab_scroll: gpui::ScrollHandle,
    palette: palette::Palette,
    action_scroll: gpui::ScrollHandle,
    skipped: Vec<String>,
    active: usize,
    busy: bool,
    cloning: Option<std::sync::Arc<source_control::clone::Progress>>,
    notice: String,
    notice_expanded: bool,
    clear_notice: Option<gpui::Task<()>>,
    error: bool,
    form: Option<Form>,
    git_focus: gpui::FocusHandle,
    agent_focus: gpui::FocusHandle,
    composer: Option<composer::Session>,
    input: Entity<Editor>,
    input_events: Option<gpui::Subscription>,
    history: navigation::History,
    snippets: snippets::Library,
    snippet_sheet: Option<snippets::Sheet>,
    finder: finder::Finder,
    symbols: Option<symbols::Picker>,
    outline: view::outline_panel::State,
    rename: Option<rename::Session>,
    rename_history: VecDeque<rename::Group>,
    project_find: project_find::State,
    search: Option<search::Search>,
    modal_find: Option<modal_find::Session>,
    ex: Option<ex::Session>,
}

impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut notice = String::new();
        let settings = WorkspaceSettings::load().unwrap_or_else(|error| {
            notice = format!("Réglages : {error}");
            WorkspaceSettings::default()
        });
        modal::configure(settings.editing_mode, cx);
        let input = cx.new(|cx| Editor::single_line(window, cx));
        let previous_drafts = recovery::previous().unwrap_or_else(|error| {
            notice = format!("{notice} Reprise · {error}");
            vec![]
        });
        Self {
            previous_drafts,
            history_queue: Default::default(),
            snippets: Default::default(),
            snippet_sheet: None,
            settings,
            position_task: None,
            environments: toolchains::Selector::default(),
            environment_focus: cx.focus_handle(),
            repl: repl::State::default(),
            debug: debug::State::default(),
            debug_focus: cx.focus_handle(),
            jobs: tasks::Jobs::default(),
            git_report: None,
            git_error: String::new(),
            git_options: false,
            git_tabs: Default::default(),
            review: Default::default(),
            graph: Default::default(),
            stash: Default::default(),
            git_selection: Default::default(),
            git_scroll: Default::default(),
            profiles: Profiles::default(),
            recents: Default::default(),
            market: market::Market::default(),
            language_items: vec![],
            language_generation: 0,
            menu_open: false,
            file_menu_open: false,
            submenu: Default::default(),
            split: None,
            picture: None,
            preview: Default::default(),
            project: None,
            locals: Vec::new(),
            project_refresh: None,
            panel: Panel::Projects,
            sidebar: true,
            compact_panel: false,
            pending_command: None,
            #[cfg(target_env = "sim")]
            touch_test: false,
            directory: String::new(),
            entries: vec![],
            tabs: vec![],
            closed: VecDeque::new(),
            tab_history: Vec::new(),
            tab_picker: None,
            alternate: None,
            trash_focus: cx.focus_handle(),
            tree_focus: cx.focus_handle(),
            tabs_focus: cx.focus_handle(),
            diagnostic_focus: cx.focus_handle(),
            diagnostic_generation: 0,
            include_warnings: true,
            ending_focus: cx.focus_handle(),
            tree_selection: None,
            tree_menu: false,
            tree_open_menu: false,
            tree_nav: Default::default(),
            tree_preview: None,
            entry_history: Default::default(),
            file_scroll: gpui::ScrollHandle::new(),
            tab_scroll: gpui::ScrollHandle::new(),
            palette: Default::default(),
            action_scroll: gpui::ScrollHandle::new(),
            skipped: vec![],
            active: 0,
            busy: false,
            cloning: None,
            error: !notice.is_empty(),
            notice,
            notice_expanded: false,
            clear_notice: None,
            form: None,
            git_focus: cx.focus_handle(),
            agent_focus: cx.focus_handle(),
            input,
            composer: None,
            input_events: None,
            history: Default::default(),
            finder: Default::default(),
            symbols: None,
            outline: view::outline_panel::State::new(window, cx),
            rename: None,
            rename_history: Default::default(),
            project_find: Default::default(),
            search: None,
            modal_find: None,
            ex: None,
        }
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.form.is_some() {
            return;
        }
        if let Some(tab) = self.tabs.get(self.active)
            && (self.wide_layout(window) || !self.compact_panel)
        {
            if let Some(nb) = tab.notebook.as_ref().filter(|n| !n.raw) {
                nb.focus(window, cx)
            } else if let Some(focus) = self.preview.single_focus(tab) {
                window.focus(focus, cx);
            } else {
                window.focus(&tab.editor.focus_handle(cx), cx);
            }
        } else {
            // Keyboard dismissal is deferred. Invalidate the last painted UIKit handler now.
            window.blur(cx);
        }
    }
    fn message(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.notice = text.into();
        self.notice_expanded = false;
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
    fn suspend_find(&mut self) {
        if matches!(self.form, Some(Form::Find))
            && let Some(tab) = self.tabs.get_mut(self.active)
        {
            // Keep the native field, including its selection and undo history, with its document.
            tab.find_draft = Some(self.input.clone());
        }
    }

    fn present(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.present_with_text(form,None,window,cx);
    }
    fn present_with_text(&mut self, form: Form, initial: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.notice.clear();
        if matches!(
            self.form,
            Some(Form::Recents | Form::SwitchTabs | Form::QuickOpen | Form::Symbols | Form::Rename)
        ) {
            self.dismiss(window, cx);
        }
        let form = match form {
            Form::Copy if self.tabs.get(self.active).is_some_and(|t| t.draft_title.is_some()) => {
                Form::Draft(self.tabs[self.active].editor.clone(), AfterDraft::Stay)
            }
            other => other,
        };
        let prefill = match &form {
            Form::Draft(..) => Some("conversation.md"),
            Form::Bookmark(p) => Some(p.label.as_str()),
            Form::RenameEntry(source) => Some(leaf(&source.path)),
            Form::CloneName(url) => Some(clone_project::suggestion(url)),
            Form::RemoteName => Some("origin"),
            Form::ProjectReplace => self.project_find.query.replacement.as_deref(),
            Form::ProjectFind(options) => Some(
                options
                    .query
                    .as_deref()
                    .unwrap_or(&self.project_find.query.text),
            ),
            Form::ProjectFilter => Some(self.project_find.query.filters.as_str()),
            Form::StashFilter => self.stash_page().map(|p|p.query.filter.as_str()),
            Form::BranchFilter => self
                .git_report
                .as_ref()
                .and_then(|r| r.picker.as_ref())
                .map(|p| p.query.filter.as_str()),
            Form::TrackBranch(remote, _) => remote.split_once('/').map(|(_, name)| name),
            Form::RenameBranch(name, _) => Some(name.as_str()),
            Form::GitFilter => self
                .git_report
                .as_ref()
                .and_then(|r| r.log.as_ref())
                .map(|page| page.query.filter.as_str()),
            Form::Provider => Some(self.settings.endpoint()),
            Form::Model => Some(self.settings.model()),
            Form::ThreadName(_, name) | Form::ThreadFilter(name) => Some(name.as_str()),
            _ => None,
        }
        .map(str::to_owned);
        let hint = match &form {
            Form::Bookmark(_) => "Nom du signet",
            Form::Download(_) => "Nom du nouveau projet",
            Form::RenameEntry(_) => "Nouveau nom ou chemin relatif",
            Form::StashFilter => "Message, SHA ou numéro",
            Form::Stash(_) => "Message facultatif",
            Form::GitFilter => "Message, auteur ou SHA",
            Form::Commit => "Message du commit",
            Form::Merge(_) => "Message du commit de fusion",
            Form::CloneUrl => "https://forge/organisation/projet.git",
            Form::CloneName(_) => "Nom du projet sur l’iPhone",
            Form::RemoteName => "Nom du distant",
            Form::RemoteUrl(_) => "https://forge/organisation/projet.git",
            Form::GitTransfer(..) | Form::CloneConfirm(..) => "Utilisateur:jeton · facultatif",
            Form::TrackBranch(..) => "Nom de la branche locale",
            Form::RenameBranch(..) => "Nouveau nom ou chemin relatif",
            Form::BranchFilter => "Nom de branche ou distant",
            Form::Branch => "Nom de la nouvelle branche",
            Form::ThreadName(..) => "Titre de la conversation",
            Form::ThreadFilter(_) => "Titre, chemin ou contenu",
            Form::Trash(..) | Form::TrashList(_) | Form::ThreadDelete(..) | Form::ThreadImport(_) => "",
            Form::AgentProfile(..) => "Nom du profil",
            Form::Follow(_) => "Message suivant",
            Form::Prompt(false) => "Question sur le fichier actif",
            Form::Prompt(true) => "Modification souhaitée",
            Form::Provider => "URL complète de chat/completions",
            Form::Model => "Identifiant du modèle",
            Form::Symbols if self.symbols.as_ref().is_some_and(|s| s.bookmarks.is_some()) => "Chercher un signet",
            Form::Symbols if self.symbols.as_ref().is_some_and(|s| s.lookup.is_some()) => {
                "Filtrer les résultats"
            }
            Form::Symbols => "Chercher un symbole",
            Form::Recents => "Nom, chemin ou serveur",
            Form::SwitchTabs => "Rechercher un onglet",
            Form::QuickOpen => "Nom ou chemin:ligne",
            Form::Rename => "Nouveau nom ou chemin relatif",
            Form::AddToolchain => "Dossier du projet, par ex. outils/.venv",
            Form::GoToLine => "Ligne:colonne, +10 ou -5",
            Form::ActionFilter => self.palette.selector.map_or("Filtrer les actions", |s| s.title()),
            Form::Address => "utilisateur@serveur:22/chemin",
            Form::Extensions => "Nom ou identifiant de l’extension",
            Form::ExtensionVersion => "Version, par ex. 0.2.26",
            Form::ProjectReplace => "Vide pour supprimer",
            Form::ProjectFind(_) => "Rechercher dans le projet",
            Form::ProjectFilter => "*.rs, src/**, !tests/",
            Form::Find => "Rechercher dans le fichier",
            Form::Ex => "Commande Vim",
            Form::ModalFind => "Motif de recherche",
            Form::Project => "Nom du projet",
            Form::File | Form::Copy | Form::Draft(..) => "Nom du fichier, par ex. main.rs",
            Form::Folder => "Nom du dossier",
            Form::Trust(..) | Form::Close(..) => "",
        };
        self.tree_menu = false;
        if matches!(
            form,
            Form::Find | Form::ModalFind | Form::Ex | Form::GoToLine
        ) {
            self.preview.hide_single();
        }
        self.suspend_find();
        self.clear_ex(window, cx);
        self.clear_modal_find(window, cx);
        self.clear_find(cx);
        let mut target = self
            .tabs
            .get_mut(self.active)
            .filter(|_| matches!(form, Form::Find));
        if let Some(tab) = target.as_deref_mut()
            && tab.find_draft.is_none()
        {
            tab.find.begin(tab.editor.read(cx), cx);
        }
        self.composer = None;
        self.input =
            if form.composing() {
                self.begin_composer(&form, initial, hint, window, cx)
            } else if let Some(field) = target.as_deref_mut().and_then(|tab| tab.find_draft.take()) {
                field
            } else {
                cx.new(|cx| {
                    let mut field = Editor::single_line(window, cx);
                    if matches!(form, Form::GitTransfer(..) | Form::CloneConfirm(..)) {
                        field.set_masked(true, cx);
                    }
                    field.set_placeholder_text(hint, window, cx);
                    if let Some(value) = prefill {
                        field.set_text(value, window, cx);
                    }
                    if let Some(tab) = target {
                        field.set_text(tab.query.clone(), window, cx);
                    }
                    field
                })
            };
        self.input_events = None;
        if matches!(
            form,
            Form::Trust(..)
                | Form::Close(..)
                | Form::Trash(..)
                | Form::TrashList(_)
                | Form::Bookmark(bookmarks::Prompt { clear: true, .. }) | Form::ThreadDelete(..) | Form::ThreadImport(_)
        ) {
            // UIKit can still deliver edits to the last painted handler until focus changes.
            if matches!(form, Form::Trash(..) | Form::TrashList(_)) {
                window.focus(&self.trash_focus, cx)
            } else {
                window.blur(cx)
            }
            window.dismiss_virtual_keyboard();
        } else {
            self.input_events = Some(cx.subscribe_in(
                &self.input,
                window,
                |this, editor, event: &EditorEvent, window, cx| {
                    if editor != &this.input {
                        return;
                    }
                    match event {
                        EditorEvent::BufferEdited => {
                            if this.composer.is_some() || matches!(this.form,Some(Form::ExtensionVersion)) {
                                cx.notify();
                            } else if matches!(this.form, Some(Form::SwitchTabs)) {
                                this.filter_tabs(cx);
                            } else if matches!(this.form, Some(Form::QuickOpen)) {
                                this.filter_paths(cx);
                            } else if matches!(this.form, Some(Form::Recents)) {
                                this.filter_recents(cx);
                            } else if matches!(this.form, Some(Form::Symbols)) {
                                this.filter_symbols(cx);
                                this.follow_bookmark(window,cx);
                            } else if matches!(this.form, Some(Form::Rename)) {
                                this.rename_input_changed(cx);
                            } else if matches!(this.form, Some(Form::ActionFilter)) {
                                this.palette.selected = None;
                                this.action_scroll.scroll_to_item(0);
                                cx.notify();
                            } else if matches!(this.form, Some(Form::Ex)) {
                                this.ex_changed(window, cx);
                            } else if matches!(this.form, Some(Form::ModalFind)) {
                                this.update_modal_find(false, window, cx);
                            } else {
                                this.refresh_find(window, cx);
                            }
                        }
                        // UIKit sends Return as text. The single-line editor intercepted it
                        // before it could replace the selection.
                        EditorEvent::InputIgnored { text }
                            if this.composer.is_none() && matches!(text.as_ref(), "\n" | "\r") =>
                        {
                            this.submit_return(window, cx);
                        }
                        EditorEvent::InputHandled { text, .. } if this.composer.is_none() && text.contains(['\r', '\n']) => {
                            this.message("Saisissez une seule ligne", true, cx);
                        }
                        _ => {}
                    }
                },
            ));
            let lookup = matches!(form, Form::Symbols)
                .then(|| self.symbols.as_ref()?.lookup.as_ref().map(|l| l.method))
                .flatten();
            // Focusing a new text field makes UIKit open its keyboard during paint.
            // Keep the diagnostic list readable until the user taps the filter.
            let defer_keyboard = matches!(form, Form::Download(_))
                || matches!(form, Form::ActionFilter)
                    && self.palette.selector.is_some_and(document_selectors::Selector::is_ending);
            if defer_keyboard {
                window.focus(&self.ending_focus, cx);
            } else if self.browsing_marks() || lookup.is_some_and(|method|method.diagnostic() || method.hierarchy()) {
                window.focus(&self.diagnostic_focus, cx);
            } else {
                window.focus(&self.input.focus_handle(cx), cx);
            }
            if self.browsing_marks() || lookup.is_some() || defer_keyboard || matches!(form, Form::SwitchTabs) {
                window.dismiss_virtual_keyboard();
            } else {
                window.request_virtual_keyboard();
            }
        }
        self.menu_open = false;
        self.file_menu_open = false;
        if matches!(form, Form::Find) {
            self.compact_panel = false;
        } else if matches!(form, Form::ActionFilter) {
            // Keep the focused field visible across a fold in either direction.
            self.panel = Panel::Actions;
            self.sidebar = true;
            self.compact_panel = true;
            self.palette.selected = None;
            self.action_scroll.scroll_to_item(0);
        }
        self.form = Some(form);
        self.refresh_find(window, cx);
        cx.notify();
    }
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_ex(window, cx);
        self.clear_modal_find(window, cx);
        if let Some(selector) = self.palette.selector.take() {
            (self.panel, self.sidebar, self.compact_panel) = selector.previous;
        }
        if matches!(self.form, Some(Form::Find))
            && let Some(tab) = self.tabs.get_mut(self.active)
        {
            tab.find.finish(&self.input.read(cx).text(cx));
        }
        self.clear_find(cx);
        if matches!(self.form, Some(Form::QuickOpen))
            && let Some((sidebar, compact)) = self.finder.close()
        {
            self.sidebar = sidebar;
            self.compact_panel = compact;
        }
        self.leave_tab_picker();
        if let Some(previous) = self.recents.previous.take() {
            (self.sidebar, self.compact_panel) = previous;
        }
        if let Some(state) = self.rename.take() {
            (self.sidebar, self.compact_panel) = state.previous;
        }
        if let Some(state) = self.symbols.take() {
            (self.sidebar, self.compact_panel) = state.previous;
        }
        self.composer = None;
        if matches!(
            self.form,
            Some(Form::Prompt(_) | Form::Follow(_) | Form::GitTransfer(..) | Form::CloneConfirm(..))
        ) {
            self.input = cx.new(|cx| Editor::single_line(window, cx));
        }
        let focus_graph = matches!(self.form, Some(Form::GitFilter | Form::Stash(_) | Form::StashFilter)) && self.panel == Panel::Git;
        let focus_tree = self.panel == Panel::Files
            && matches!(
                self.form,
                Some(
                    Form::Trash(..)
                        | Form::TrashList(_)
                        | Form::Download(_)
                        | Form::RenameEntry(_)
                        | Form::File
                        | Form::Folder
                )
            )
            && if self.wide_layout(window) {
                self.sidebar
            } else {
                self.compact_panel || self.tabs.is_empty()
            };
        let follow = match self.form {
            Some(Form::Follow(c)) => Some(c.owner),
            _=>None,
        };
        self.form = None;
        self.input_events = None;
        if let Some(owner)=follow { self.advance_queue(owner,cx); }
        self.notice.clear();
        if focus_graph {
            window.focus(&self.git_focus, cx);
        } else if focus_tree {
            window.focus(&self.tree_focus, cx);
        } else {
            self.focus(window, cx);
        }
        window.dismiss_virtual_keyboard();
        cx.notify();
    }
    fn submit_return(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.selector.is_some() && matches!(self.form, Some(Form::ActionFilter)) {
            return self.palette_key(Command::Confirm, window, cx);
        }
        if self.busy {
            return;
        }
        if matches!(
            self.form,
            Some(
                Form::GitTransfer(SyncMode::Push, ..)
                    | Form::Trash(..)
                    | Form::TrashList(_)
                    | Form::Bookmark(bookmarks::Prompt { clear: true, .. }) | Form::ThreadDelete(..) | Form::ThreadImport(_)
            )
        ) {
            window.dismiss_virtual_keyboard();
            return;
        }
        match self.apply(window, cx) {
            Ok(()) if matches!(self.form, Some(Form::Find)) => {
                if !self
                    .search
                    .as_mut()
                    .is_some_and(search::Search::dismiss_when_ready)
                {
                    self.dismiss(window, cx);
                }
            }
            Ok(()) => {}
            Err(error) => self.message(format!("{error:#}"), true, cx),
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.apply(window, cx) {
            self.message(format!("{error:#}"), true, cx);
        }
    }
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let Some(form) = self.form.clone() else {
            return Ok(());
        };
        let input = self.input.read(cx).text(cx);
        if form.composing() {
            if !self.check_composer(cx) {
                return Ok(());
            }
        } else {
            ensure!(!input.contains(['\r', '\n']), "Saisissez une seule ligne");
        }
        if matches!(form, Form::Project | Form::File | Form::Folder | Form::Copy | Form::Draft(..)) {
            // Trimming would silently turn a pasted tab into a different name.
            ensure!(
                !input.chars().any(char::is_control),
                "Nom non valide ou réservé"
            );
        }
        let text = if form.composing() {
            input.clone()
        } else {
            input.trim().to_owned()
        };
        if self.busy {
            return Ok(());
        }
        match form {
            Form::Bookmark(p) => self.submit_bookmark(p,text,window,cx)?,
            Form::Download(plan) => self.submit_download(plan, input, window, cx)?,
            Form::RenameEntry(source) => self.submit_entry_rename(source, input, window, cx)?,
            Form::Stash(kind) => {
                ensure!(text.len()<=1024 && !text.chars().any(char::is_control),"Message de 1 024 octets maximum");
                self.dismiss(window,cx);
                self.submit_stash(source_control::stash::Operation::Save{kind,message:text},window,cx);
            }
            Form::StashFilter => {
                ensure!(text.len()<=256 && !text.chars().any(char::is_control),"Filtre de 256 octets maximum");
                self.dismiss(window,cx);
                self.stash=Default::default();
                self.run_git(GitCommand::Stashes(source_control::stash::Query{filter:text,..Default::default()}),cx);
            }
            Form::GitFilter => {
                ensure!(
                    text.len() <= 256 && !text.chars().any(char::is_control),
                    "Filtre de 256 octets maximum"
                );
                let previous = &self.git_report.as_ref().and_then(|r| r.log.as_ref())
                    .context("Historique fermé")?.query;
                let path = previous.path.clone();
                let all_refs = previous.all_refs;
                self.dismiss(window, cx);
                window.dismiss_virtual_keyboard();
                self.run_git(
                    GitCommand::History(source_control::history::Query {
                        path,
                        all_refs,
                        filter: text,
                        ..Default::default()
                    }),
                    cx,
                );
            }
            Form::CloneUrl => {
                source_control::http::check(&text)?;
                self.present(Form::CloneName(text), window, cx);
            }
            Form::CloneName(url) => {
                storage::check_clone_name(&text)?;
                self.present(Form::CloneConfirm(url, text), window, cx);
            }
            Form::CloneConfirm(url, name) => self.run_clone(url, name, text, window, cx)?,
            Form::RemoteName => {
                ensure!(!text.is_empty(), "Nom du distant requis");
                self.present(Form::RemoteUrl(text), window, cx);
            }
            Form::RemoteUrl(name) => {
                source_control::http::check(&text)?;
                self.dismiss(window, cx);
                self.run_git(GitCommand::AddRemote { name, url: text }, cx);
            }
            Form::GitTransfer(mode, destination, revision) => {
                ensure!(
                    self.git_report
                        .as_ref()
                        .is_some_and(|r| r.revision == revision
                            && r.sync
                                .as_ref()
                                .is_some_and(|s| s.remotes.contains(&destination))),
                    "Actualisez les distants"
                );
                let project = self.project.clone().context("Projet fermé")?;
                let dirty = if mode == SyncMode::Pull {
                    self.tabs
                        .iter()
                        .filter(|t| t.dirty || t.buffer.read(cx).is_dirty())
                        .map(|t| t.path.clone())
                        .collect()
                } else {
                    Vec::new()
                };
                let command = GitCommand::Transfer(Transfer {
                    mode,
                    destination,
                    dirty,
                    auth: text,
                });
                self.dismiss(window, cx);
                if mode == SyncMode::Pull {
                    self.update_worktree(project, command, revision, window, cx);
                } else {
                    self.run_git(command, cx);
                }
            }
            Form::BranchFilter => {
                let mut query = self
                    .git_report
                    .as_ref()
                    .and_then(|r| r.picker.as_ref())
                    .context("Sélecteur fermé")?
                    .query
                    .clone();
                ensure!(text.len() <= 256, "Filtre trop long");
                query.filter = text;
                query.page = 0;
                self.dismiss(window, cx);
                self.run_git(GitCommand::Branches(query), cx);
            }
            Form::TrackBranch(remote, tip) => {
                let name = git::normalize_branch_name(&text);
                ensure!(!name.is_empty(), "Nom local requis");
                self.dismiss(window, cx);
                self.run_git(GitCommand::TrackBranch { name, remote, tip }, cx);
            }
            Form::RenameBranch(name, tip) => {
                let new_name = git::normalize_branch_name(&text);
                ensure!(
                    new_name != name && !new_name.is_empty(),
                    "Choisissez un autre nom"
                );
                self.dismiss(window, cx);
                self.run_git(
                    GitCommand::RenameBranch {
                        name,
                        tip,
                        new_name,
                    },
                    cx,
                );
            }
            Form::Merge(revision) => {
                ensure!(!text.is_empty(), "Saisissez le message de fusion");
                ensure!(
                    self.git_report
                        .as_ref()
                        .is_some_and(|r| r.revision == revision),
                    "Actualisez Git."
                );
                self.dismiss(window, cx);
                self.run_git(GitCommand::FinishMerge(text), cx);
            }
            Form::Branch | Form::Commit => {
                ensure!(!text.is_empty(), "Saisissez un texte");
                let action = if matches!(form, Form::Commit) {
                    GitCommand::Commit(text)
                } else {
                    GitCommand::Branch(git::normalize_branch_name(&text))
                };
                self.dismiss(window, cx);
                self.run_git(action, cx);
            }
            Form::ThreadName(id, _) => {
                ensure!(
                    !text.is_empty() && text.len() <= 360 && !text.chars().any(char::is_control),
                    "Titre invalide (360 octets maximum)"
                );
                self.change_thread(&id, thread_history::Edit::Rename(text), cx)?;
                self.dismiss(window, cx);
            }
            Form::Trash(request, direction) => {
                self.confirm_trash(request, direction, window, cx)?
            }
            Form::TrashList(_) => {}
            Form::ThreadImport(import) => self.confirm_import(&import, window, cx)?,
            Form::ThreadDelete(id, _) => {
                self.change_thread(&id, thread_history::Edit::Remove, cx)?;
                self.dismiss(window, cx);
            }
            Form::ThreadFilter(_) => {
                ensure!(text.len() <= 256, "Recherche limitée à 256 octets");
                let mut filter = self.current_filter();
                filter.query = text;
                filter.page = 0;
                self.dismiss(window, cx);
                self.browse_threads(filter, cx);
            }
            Form::AgentProfile(id, duplicate) => {
                self.name_profile(id, duplicate, text, window, cx)?
            }
            Form::Follow(composer) => self.submit_follow(composer,text,false,window,cx)?,
            Form::Prompt(edit) => {
                self.ask_agent(text, edit, cx)?;
                self.dismiss(window, cx);
            }
            Form::Provider | Form::Model => {
                self.require_empty_queues()?;
                self.settings.require_readable()?;
                if matches!(form, Form::Provider) {
                    agent::endpoint(&text)?;
                    self.settings.agent_endpoint = Some(text);
                } else {
                    ensure!(
                        !text.is_empty()
                            && text.len() <= 160
                            && !text.chars().any(char::is_control),
                        "Modèle invalide"
                    );
                    self.settings.agent_model = Some(text);
                }
                for tab in &mut self.tabs {
                    tab.thread = Default::default();
                }
                self.settings.checkpoint(cx);
                self.dismiss(window, cx);
            }
            Form::ExtensionVersion => {
                ensure!(text.len()<=128,"Numéro de version trop long");
                self.market.versions.as_mut().context("Versions indisponibles")?.filter=text;
                self.dismiss(window,cx);
                window.dismiss_virtual_keyboard();
            }
            Form::Extensions => {
                self.dismiss(window, cx);
                self.refresh_extensions(text, cx);
            }
            Form::Project => {
                self.can_switch()?;
                self.busy = true;
                self.message("Création du projet…", false, cx);
                let job = cx.background_spawn(async move {
                    let result = storage::new_project(&text);
                    (text, result)
                });
                cx.spawn_in(window, async move |workspace, cx| {
                    let (name, result) = job.await;
                    if let Err(error) = workspace.update_in(cx, |workspace, window, cx| {
                        workspace.project_created(name, result, window, cx);
                    }) {
                        eprintln!("Project creation: {error}");
                    }
                })
                .detach();
            }
            Form::File | Form::Folder | Form::Copy | Form::Draft(..) => {
                ensure!(
                    storage::valid(&text) && text != ".DS_Store",
                    "Nom non valide ou réservé"
                );
                ensure!(
                    matches!(form, Form::Copy | Form::Draft(..)) || self.entries.len() < storage::MAX_ENTRIES,
                    "Limite de {} entrées atteinte dans ce dossier",
                    storage::MAX_ENTRIES
                );
                let path = join(&self.directory, &text);
                ensure!(
                    !self.tabs.iter().any(|tab| tab.path == path),
                    "Fichier déjà ouvert"
                );
                ensure!(
                    !matches!(form, Form::Copy) || !self.local_format_pending(),
                    "Formatage en cours. Réessayez ensuite."
                );
                if let Form::Draft(owner, after) = form {
                    return self.save_draft(owner, after, path, window, cx);
                }
                let operation = if matches!(form, Form::Folder) {
                    Operation::NewFolder
                } else if matches!(form, Form::Copy) {
                    Operation::Copy(
                        self.tabs
                            .get(self.active)
                            .context("Aucun fichier")?
                            .contents(true, cx)?,
                    )
                } else if notebook::matches(&path) {
                    Operation::Copy(crate::notebook_file::Book::new_file())
                } else {
                    Operation::NewFile
                };
                self.dismiss(window, cx);
                self.execute(path, operation, window, cx);
            }
            // Return reveals more results. Only a tap should run an action.
            Form::Rename => self.submit_rename(input, window, cx)?,
            Form::Symbols => self.symbol_key(Command::Confirm, window, cx),
            Form::Recents => self.recent_key(Command::Confirm, window, cx),
            Form::SwitchTabs => self.tab_key(Command::Confirm, window, cx),
            Form::QuickOpen => self.finder_key(Command::Confirm, window, cx),
            Form::AddToolchain => {
                ensure!(
                    !text.is_empty() && text.len() <= 1024,
                    "Indiquez le chemin de l’environnement"
                );
                self.dismiss(window, cx);
                self.open_toolchains(Some(text), window, cx);
            }
            Form::GoToLine => {
                let target = finder::Position::parse_line(&text)?;
                self.record_location(cx);
                self.compact_panel = false;
                self.dismiss(window, cx);
                self.jump(target, window, cx);
            }
            Form::ActionFilter => window.dismiss_virtual_keyboard(),
            Form::ProjectReplace => {
                self.project_find.query.replacement = Some(input);
                self.dismiss(window, cx);
                self.run_project_find(cx);
            }
            Form::ProjectFind(options) => {
                ensure!(!input.is_empty(), "Saisissez un motif");
                self.project_find.configure(input, &options);
                if options.replace_enabled {
                    self.present(Form::ProjectReplace, window, cx);
                } else {
                    self.dismiss(window, cx);
                    self.run_project_find(cx);
                }
            }
            Form::ProjectFilter => {
                self.project_find.query.filters = text;
                self.dismiss(window, cx);
                self.run_project_find(cx);
            }
            Form::Ex => self.submit_ex(window, cx)?,
            Form::ModalFind => self.update_modal_find(true, window, cx),
            Form::Find => self.navigate_find(search::Direction::Next, window, cx)?,
            Form::Address => {
                self.settings.require_readable()?;
                let remote = Remote::parse(&input)?;
                if !Profiles::is_saved(&self.settings, &remote) {
                    return self.change_profile(
                        |settings| settings.servers.push(remote.clone()),
                        Some(remote.clone()),
                        window,
                        cx,
                    );
                }
                self.dismiss(window, cx);
                self.open_project(Project::Server(remote), window, cx);
            }
            Form::Close(..) => self.save_and_close(window, cx),
            Form::Trust(remote, key) => {
                let endpoint = remote.endpoint();
                self.change_profile(
                    |settings| {
                        settings.pins.insert(endpoint, key);
                    },
                    Some(remote),
                    window,
                    cx,
                )?;
            }
        }
        Ok(())
    }
    fn save_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Form::Close(editor, _, remaining)) = self.form.clone() else {
            return;
        };
        self.dismiss(window, cx);
        if let Some(index) = self.tabs.iter().position(|tab| tab.editor == editor) {
            if index != self.active {
                self.activate(index, window, cx);
            }
            self.save_document(Some(remaining), window, cx);
        }
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(Form::Close(editor, _, remaining)) = self.form.clone() else {
            return;
        };
        self.dismiss(window, cx);
        if let Some(index) = self.tabs.iter().position(|tab| tab.editor == editor) {
            self.tabs[index].dirty = false;
            self.tabs[index].checkpoint(matches!(self.project, Some(Project::Server(_))), cx);
            self.close(index, window, cx);
            self.continue_close(remaining, window, cx);
        }
    }

    fn project_created(
        &mut self,
        name: String,
        result: Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        if let Err(error) = result {
            self.message(format!("Création du projet · {error:#}"), true, cx);
            return;
        }
        self.refresh_projects(cx);
        if !matches!(self.form, Some(Form::Project)) || self.input.read(cx).text(cx).trim() != name
        {
            self.message(format!("Projet créé · {name}"), false, cx);
            return;
        }
        self.dismiss(window, cx);
        // open_project checks for edits made while the directory was being created.
        self.open_project(Project::local(name), window, cx);
    }

    fn require_empty_queues(&self) -> Result<()> {
        if let Some(tab) = self.tabs.iter().find(|t| t.thread.queue.first().is_some()) {
            anyhow::bail!("{} · Terminez ou videz la file de l’agent", tab.tab_title());
        }
        Ok(())
    }
    fn can_switch(&self) -> Result<()> {
        ensure!(!self.busy, "Transfert en cours");
        self.require_empty_queues()?;
        ensure!(
            !self.tabs.iter().any(|tab| tab.dirty),
            "Enregistrez les onglets modifiés avant de changer de projet"
        );
        Ok(())
    }
    fn open_project(&mut self, project: Project, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.can_switch() {
            self.message(error.to_string(), true, cx);
            return;
        }
        self.start(
            project.for_open(),
            String::new(),
            Operation::List,
            None,
            window,
            cx,
        );
    }
    fn execute(
        &mut self,
        path: String,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = self.project.clone() {
            self.start(project, path, operation, None, window, cx);
        }
    }
    fn start(
        &mut self,
        project: Project,
        path: String,
        operation: Operation,
        completion: Option<Completion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let operation = if matches!(operation, Operation::Read)
            && matches!(completion, None | Some(Completion::Jump(_)))
            && view::picture::supported(&path)
        {
            Operation::ReadImage
        } else {
            operation
        };
        if matches!(project, Project::Server(_))
            && let Err(error) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
        {
            self.message(error.to_string(), true, cx);
            return;
        }
        self.busy = true;
        self.message(
            if matches!(&operation,Operation::TransferEntry{target,..} if target.duplicate) {
                format!("Copie · {}", leaf(&path))
            } else if matches!(
                operation,
                Operation::TransferEntry { .. } | Operation::InspectRename { .. }
            ) {
                format!("Fichiers · {}", leaf(&path))
            } else if matches!(operation, Operation::Save { .. }) {
                format!("Enregistrement de {path}…")
            } else if matches!(project, Project::Server(_)) {
                "SSH…".to_owned()
            } else {
                "Ouverture…".to_owned()
            },
            false,
            cx,
        );
        let settings = matches!(project, Project::Server(_)).then(|| self.settings.snapshot());
        let refresh_identity = matches!(operation, Operation::Save { .. })
            && self.entry_history.tracks_creation(&path);
        let request = (project.clone(), path.clone(), operation.clone());
        let job = cx.background_spawn(async move {
            let pin = match (&request.0, settings) {
                (Project::Server(server), Some(settings)) => storage::pin(server, &settings),
                _ => None,
            };
            let response = storage::perform(&request.0, &request.1, &request.2, pin.clone());
            if matches!(response, Ok(Reply::Document(..) | Reply::Created(_))) {
                prepare_document(&request.1, &request.2);
            }
            let change = match (&response, &request.2) {
                (Ok(Reply::Created(_)), op) => {
                    Some((&request.1, matches!(op, Operation::NewFolder)))
                }
                (
                    Ok(Reply::Transferred { path, .. }),
                    Operation::TransferEntry { source, target },
                ) if target.duplicate => Some((path, source.folder)),
                (Ok(Reply::Saved), _) if refresh_identity => Some((&request.1, false)),
                _ => None,
            };
            let identity = change.and_then(|(path, folder)| {
                if matches!(&request.0,Project::Server(r) if !r.is_paired()) {
                    return None;
                }
                match storage::perform(
                    &request.0,
                    path,
                    &Operation::InspectRename { folder },
                    pin.clone(),
                )
                .ok()?
                {
                    Reply::Inspected(source) => storage::TrashItem::from_source(&source).ok(),
                    _ => None,
                }
            });
            // A rescue copy may exceed the directory limit even with fewer visible rows.
            let listing = if matches!(response, Ok(Reply::Created(_)))
                && matches!(request.2, Operation::Copy(_))
            {
                Some(list_directory(&request.0, parent(&request.1), pin))
            } else {
                None
            };
            (response, listing, identity)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (response, listing, identity) = job.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.notice.clear();
                match response {
                    Ok(Reply::Trust(key)) => {
                        if let Project::Server(remote) = project {
                            this.present(Form::Trust(remote, key), window, cx);
                        }
                    }
                    Ok(Reply::Trash(records)) => {
                        if let Operation::Trash(request) = operation {
                            let direction =
                                if let Some(Completion::ReplayEntry(direction)) = completion {
                                    Some(direction)
                                } else {
                                    None
                                };
                            this.trash_reply(request, records, direction, window, cx)
                        }
                    }
                    Ok(Reply::Inspected(source)) => this.rename_prompt(
                        match completion {
                            Some(Completion::PrepareEntry(intent)) => intent,
                            _ => entry_rename::Intent::Rename,
                        },
                        source,
                        window,
                        cx,
                    ),
                    Ok(Reply::Transferred {
                        preview,
                        path,
                        parent,
                        updates,
                    }) => {
                        if let Operation::TransferEntry { source, target } = operation {
                            let replay =
                                if let Some(Completion::ReplayEntry(direction)) = completion {
                                    Some(direction)
                                } else {
                                    None
                                };
                            for update in updates {
                                this.entry_history.refresh_parent(update);
                            }
                            if target.duplicate {
                                this.entry_history.created(identity);
                                let active = this.panel == Panel::Files && this.form.is_none();
                                if active
                                    && !this.settings.disable_open_on_paste
                                    && let Some(text) = preview
                                {
                                    this.open_file(
                                        path.clone(),
                                        PreparedText::new(text, parent),
                                        window,
                                        cx,
                                    );
                                }
                                this.entry_copied(&source, path, window, cx);
                            } else {
                                this.entry_renamed(&source, path, parent, replay, window, cx);
                            }
                        }
                    }
                    Ok(Reply::Entries(entries)) => {
                        this.tree_nav = Default::default();
                        this.tree_selection = None;
                        this.tree_menu = false;
                        if this.project.as_ref() != Some(&project) {
                            if let Err(error) = this.can_switch() {
                                this.message(error.to_string(), true, cx);
                                return;
                            }
                            this.invalidate_language_items();
                            this.split = None;
                            this.closed.clear();
                            this.alternate = None;
                            this.tree_preview = None;
                            this.tab_history.clear();
                            this.tabs.clear();
                            this.skipped.clear();
                            this.active = 0;
                            this.project_find = Default::default();
                            this.rename_history.clear();
                            this.entry_history = Default::default();
                            this.finder = Default::default();
                            this.history = Default::default();
                            this.snippets.reset_project();
                            this.project = Some(project);
                            this.reset_git_panel();
                        }
                        let browsing = matches!(&completion, Some(Completion::BrowseTree(_)));
                        if let Some(Completion::BrowseTree(ref selected)) = completion {
                            let index = selected.as_ref().and_then(|sel| {
                                entries
                                    .iter()
                                    .position(|e| e.folder && join(&path, &e.name) == *sel)
                            });
                            if index.is_some() {
                                this.tree_selection = selected.clone();
                            }
                            this.file_scroll.scroll_to_item(index.map_or(0, |i| {
                                i + 1 + usize::from(this.tabs.is_empty() && !this.closed.is_empty())
                            }));
                        } else if let Some(Completion::RevealTab(id)) = completion {
                            let Some(tab) = this
                                .tabs
                                .get(this.active)
                                .filter(|tab| tab.editor.entity_id() == id)
                            else {
                                cx.notify();
                                return;
                            };
                            let Some(i) = entries
                                .iter()
                                .position(|entry| !entry.folder && entry.name == leaf(&tab.path))
                            else {
                                this.message("Fichier absent de ce dossier", true, cx);
                                return;
                            };
                            // The first row contains the Open and Search controls.
                            this.tree_selection = Some(tab.path.clone());
                            this.file_scroll.scroll_to_item(i + 1);
                            window.dismiss_virtual_keyboard();
                        } else if this.directory != path {
                            this.file_scroll.scroll_to_item(0);
                        }
                        this.directory = path;
                        this.entries = entries;
                        this.panel = Panel::Files;
                        this.sidebar = true;
                        this.compact_panel = true;
                        if browsing || this.entry_history.clipboard().is_some() {
                            window.focus(&this.tree_focus, cx);
                            window.dismiss_virtual_keyboard();
                        } else if !this.wide_layout(window) {
                            this.focus(window, cx);
                        }
                        this.remember(cx);
                    }
                    Ok(Reply::Image(raster)) => this.show_picture(path,raster,window,cx),
                    Ok(Reply::Document(text, parent, read_only)) => {
                        if let Some(Completion::Call(jump)) = completion {
                            if this.project.as_ref() == Some(&project) && jump.matches(&path) {
                                this.finish_call(*jump, Some(PreparedText::from_file(text, parent, read_only)), window, cx);
                            }
                            cx.notify();
                            return;
                        }
                        if let Some(Completion::TreeOpen(request)) = completion {
                            if this.project.as_ref() == Some(&project) {
                                this.finish_tree_open(path, Some(PreparedText::from_file(text, parent, read_only)), request, window, cx);
                            }
                            cx.notify();
                            return;
                        }
                        if let Some(Completion::Navigate(step)) = &completion {
                            if this.history.version != step.version {
                                cx.notify();
                                return;
                            }
                            this.history.replaying = true;
                        }
                        this.open_file(
                            path,
                            PreparedText::from_file(text, parent, read_only),
                            window,
                            cx,
                        );
                        this.history.replaying = false;
                        if let Some(Completion::Navigate(step)) = completion {
                            this.finish_navigation(*step, window, cx);
                        } else if let Some(Completion::Reopen(closed)) = completion {
                            this.reopened(*closed, window, cx);
                        } else if let Some(Completion::Jump(position)) = completion {
                            this.jump(position, window, cx);
                        } else if let Some(Completion::Reveal(hit, annotations)) = completion {
                            this.reveal_hit(&hit, window, cx);
                            if let Some(annotations) = annotations
                                && let Err(error) = annotations.apply(this, cx)
                            {
                                this.message(error.to_string(), true, cx);
                            }
                        } else if let Some(Completion::Markdown(mode,heading))=completion {
                            this.open_markdown(mode, &heading, window,cx);
                        }
                    }
                    Ok(Reply::Created(parent)) => {
                        this.entry_history.created(identity);
                        let warning = match listing {
                            Some(Ok(entries)) => {
                                this.entries = entries;
                                None
                            }
                            Some(Err(error)) => Some(error),
                            None => None,
                        };
                        this.created(path, operation, parent, completion, window, cx);
                        if let Some(error) = warning {
                            this.message(
                                format!("Copie enregistrée · Liste inaccessible · {error:#}"),
                                true,
                                cx,
                            );
                        }
                    }
                    Ok(
                        Reply::Downloaded(_) | Reply::Toolchains(_) | Reply::SessionComplete | Reply::TaskComplete | Reply::Tabs(_) | Reply::Git(_) | Reply::Navigation(_) | Reply::Matches(_),
                    ) => this.message("Réponse inattendue", true, cx),
                    Ok(Reply::Saved) => {
                        if let Some(item) = identity {
                            this.entry_history.saved_entry(item)
                        }
                        if let Operation::Save { text, .. } = operation
                            && let Some(Completion::Save(saving, ending)) = completion
                        {
                            // Commit the format only after storage accepted the original bytes.
                            if let Some(ending) = ending
                                && let Some(tab) = this.tabs.iter_mut().find(|t| t.editor == saving.editor)
                            {
                                tab.line_endings = match ending {
                                    language::LineEnding::Unix => LineEndings::Lf,
                                    language::LineEnding::Windows => LineEndings::CrLf,
                                };
                                tab.buffer.update(cx, |buffer, cx| buffer.set_line_ending(ending, cx));
                            }
                            this.saved(saving, text, window, cx);
                        }
                    }
                    Err(error) if matches!(project,Project::Server(_)) && matches!(operation,Operation::Trash(storage::TrashRequest::Put(_)|storage::TrashRequest::Restore(_))) =>
                        this.message(format!("{error:#} · Vérifiez le dossier et la corbeille du Mac avant de réessayer."),true,cx),
                    Err(error) => this.message(format!("{error:#}"), true, cx),
                }
                cx.notify();
            }) {
                eprintln!("View closed: {error}");
            }
        })
        .detach();
    }
    fn created(
        &mut self,
        path: String,
        operation: Operation,
        parent: DocumentParent,
        completion: Option<Completion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = matches!(operation, Operation::NewFolder);
        let full = self.entries.len() >= storage::MAX_ENTRIES;
        let existing = self
            .entries
            .iter_mut()
            .find(|entry| entry.name == leaf(&path));
        let new_entry = existing.is_none();
        if let Some(entry) = existing {
            entry.folder = folder;
        } else if !full {
            self.entries.push(Entry {
                name: leaf(&path).into(),
                folder,
            });
        }
        if !new_entry || !full {
            self.entries = storage::sorted(std::mem::take(&mut self.entries));
        }
        if !folder {
            let text = if let Operation::Copy(data) = operation {
                data
            } else {
                String::new()
            };
            if let Some(Completion::SaveDraft(editor, snapshot, after)) = completion
                && let Some(tab) = self.tabs.iter_mut().find(|t| t.editor == editor && t.draft_title.is_some())
            {
                tab.path = path.clone();
                tab.draft_title = None;
                tab.parent = parent;
                self.forget_closed(&path);
                self.skipped.retain(|p| p != &path);
                self.finder.remember(&path);
                let close = match &after {
                    AfterDraft::Close(batch) => Some(batch.clone()),
                    _ => None,
                };
                self.saved(PendingSave { editor, snapshot, close }, text, window, cx);
                self.remember(cx);
                if matches!(after, AfterDraft::SaveAll) && !self.error {
                    self.save_all(window, cx);
                }
            } else {
                self.open_file(path, PreparedText::new(text, parent), window, cx);
            }
        }
        if new_entry && full {
            self.message(
                format!(
                    "Création réussie · Liste limitée à {} entrées",
                    storage::MAX_ENTRIES
                ),
                true,
                cx,
            );
        }
    }

    fn session_paths(&self) -> Vec<String> {
        let mut paths: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.draft_title.is_none())
            .map(|tab| &tab.path)
            .chain(&self.skipped)
            .take(MAX_RESTORED_TABS)
            .cloned()
            .collect();
        if self.active >= MAX_RESTORED_TABS
            && let Some(active) = self.tabs.get(self.active).filter(|t| t.draft_title.is_none())
            && !paths.contains(&active.path)
            && let Some(last) = paths.last_mut()
        {
            *last = active.path.clone();
        }
        if let Some(peer) = self.split.as_ref().and_then(|s| s.other_index(self))
            && self.tabs[peer].draft_title.is_none()
            && !paths.contains(&self.tabs[peer].path)
            && let Some(slot) = paths
                .iter_mut()
                .rev()
                .find(|p| **p != self.tabs[self.active].path)
        {
            *slot = self.tabs[peer].path.clone();
        }
        paths
    }

    fn remember(&mut self, cx: &mut Context<Self>) {
        if !self.settings.readable {
            return;
        }
        if let Some(Project::Local(local)) = &self.project {
            let paths = self.session_paths();
            self.settings.visit_local(local);
            self.settings.layout = self.layout_snapshot(&local.name, &paths, cx);
            self.settings.open_tabs = paths;
            self.settings.recent = Some((
                local.name.clone(),
                self.tabs
                    .get(self.active)
                    .filter(|t| t.draft_title.is_none())
                    .or_else(|| self.tabs.iter().find(|t| t.draft_title.is_none()))
                    .map(|tab| tab.path.clone())
                    .unwrap_or_default(),
            ));
            self.settings.checkpoint(cx);
        } else {
            self.remember_remote(cx);
        }
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if index != self.active {
            self.record_location(cx);
            self.visit_tab(self.active);
            self.alternate = self.tabs.get(self.active).map(|t| t.editor.entity_id());
            self.select_pane_tab(index, window, cx);
            if self.tabs[index].editor.read(cx).inlay_hints_enabled() {
                self.tabs[index]
                    .editor
                    .update(cx, |e, cx| e.refresh_paired_hints(false, window, cx));
            }
            self.invalidate_language_items();
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.active = index;
        if self.tree_preview == Some(self.tabs[index].editor.entity_id()) {
            self.tree_preview = None;
        }
        self.visit_tab(index);
        if self.tabs[index].draft_title.is_none() {
            self.finder.remember(&self.tabs[index].path);
        }
        self.tab_scroll.scroll_to_item(index);
        if self.panel == Panel::Git {
            self.close_review();
        }
        self.compact_panel = false;
        self.focus(window, cx);
        if !self.busy && !self.error {
            self.notice.clear();
        }
        if self.tabs[index].editor.read(cx).read_only(cx) && self.notice.is_empty() {
            self.message(storage::READ_ONLY, false, cx);
        }
        self.remember(cx);
        cx.notify();
    }
    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].thread.queue.first().is_some() {
            self.activate(index, window, cx);
            self.tabs[index].thread.queue.expanded = true;
            self.tabs[index].thread.output = None;
            self.show_review(window, cx);
            self.message("Terminez ou videz la file avant de fermer l’onglet.", true, cx);
            return;
        }
        if self.tabs[index].dirty {
            if index != self.active {
                self.activate(index, window, cx);
            }
            self.present(
                Form::Close(
                    self.tabs[index].editor.clone(),
                    self.tabs[index].draft_title.clone().unwrap_or_else(||self.tabs[index].path.clone()),
                    Default::default(),
                ),
                window,
                cx,
            );
            return;
        }
        if index == self.active {
            self.invalidate_language_items();
        }
        let other = self.split.as_ref().and_then(|s| s.other_index(self));
        if index == self.active || other == Some(index) {
            self.split = None;
            if index == self.active
                && let Some(peer) = other
            {
                self.active = peer;
            }
        }
        self.note_closed(index, cx);
        let closed = self.tabs.remove(index).editor.entity_id();
        if self.tree_preview == Some(closed) {
            self.tree_preview = None;
        }
        self.tab_history.retain(|entry| *entry != closed);
        for tab in &mut self.tabs {
            tab.thread.attachments.retain(|id| *id != closed);
        }
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if !self.tabs.is_empty() {
            self.tab_scroll.scroll_to_item(self.active);
        } else {
            self.panel = Panel::Files;
            self.sidebar = true;
            if let Some(Project::Server(remote)) = &self.project {
                self.settings.forget_session(remote);
                self.settings.checkpoint(cx);
            }
        }
        self.focus(window, cx);
        self.remember(cx);
        cx.notify();
    }
    fn choose(&mut self, path: String, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_menu = false;
        self.tree_selection = None;
        if !folder && let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            self.activate(index, window, cx);
            return;
        }
        self.execute(
            path,
            if folder {
                Operation::List
            } else {
                Operation::Read
            },
            window,
            cx,
        );
    }
    #[cfg(target_env = "sim")]
    fn open_document(
        &mut self,
        path: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(
            path,
            PreparedText::new(text, DocumentParent::Untracked),
            window,
            cx,
        );
    }

    fn open_file(
        &mut self,
        path: String,
        text: PreparedText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            self.activate(index, window, cx);
            return;
        }
        self.forget_closed(&path);
        self.skipped.retain(|skipped| skipped != &path);
        let document = self.create_document(path, text, None, window, cx);
        let conflict =
            document.base.contains("<<<<<<< ") && !document.editor.read(cx).read_only(cx);
        self.tabs.push(document);
        self.activate(self.tabs.len() - 1, window, cx);
        if conflict {
            self.tabs[self.active].start_conflicts(window, cx);
        }
    }

    fn create_document(
        &mut self,
        path: String,
        text: PreparedText,
        staged: Option<&Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Document {
        let language = if language_tools::matches(&path) {
            self.market
                .support(&path)
                .map(|support| support.language.clone())
        } else {
            // Staged tabs share one theme update just before they become visible.
            let language = if staged.is_some() {
                languages::prepare(&path)
            } else {
                languages::load(&path, cx)
            };
            language.unwrap_or_else(|error| {
                self.message(
                    format!("{path} · Texte sans coloration · {error}"),
                    true,
                    cx,
                );
                None
            })
        };
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local_normalized(text.normalized, text.buffer_ending, cx);
            if text.read_only {
                buffer.set_capability(language::Capability::Read, cx);
            }
            if languages::markdown(&path) {
                buffer.set_language_registry(self.preview.registry(cx));
            }
            if let Some(language) = language.clone() {
                buffer.set_language_async(Some(language), cx);
            }
            buffer
        });
        let owner = cx.weak_entity();
        let scope = snippets::scope(language.as_deref());
        if let Err(e) = self.snippets.load(&scope) {
            self.message(format!("Extraits · {e:#}"), true, cx);
        }
        let editor = cx.new(|cx| {
            let mut editor = Editor::for_buffer(buffer.clone(), None, window, cx);
            {
                let paired = semantic::server_name(&path).is_some()
                    && matches!(staged.or(self.project.as_ref()), Some(Project::Server(remote)) if remote.is_paired());
                if paired || !text.read_only {semantic::completion::attach(&mut editor, owner, paired, self.snippets.clone());}
            }
            editor
        });
        let marks = self.attach_bookmarks(staged.or(self.project.as_ref()),&path,&buffer,&editor,cx);
        let mut menu_visible = (false, false, 0, false, false, None, false);
        let completion_observer = cx.observe(&editor, move |_, editor, cx| {
            let visible = (
                editor.read(cx).context_menu_visible(),
                editor.read(cx).in_snippet(),
                editor
                    .read(cx)
                    .signature_help_popover()
                    .map_or(0, |p| p.signatures.len()),
                editor.read(cx).inlay_hints_enabled(),
                editor.read(cx).has_editable_paired_hint(),
                vim::ios_mode(editor.read(cx), cx),
                editor.read(cx).has_active_edit_prediction(),
            );
            if visible != menu_visible {
                menu_visible = visible;
                cx.notify();
            }
        });
        let subscription = cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &EditorEvent, window, cx| {
                if let Some(tab) = this
                    .tabs
                    .get(this.active)
                    .filter(|tab| tab.editor == *editor)
                    && let Some(handle) = &tab.predictions
                {
                    if editor.read(cx).selections.disjoint_anchors().len() != 1 {
                        handle.provider.update(cx, predictions::Provider::reset);
                    }
                }
                if matches!(event, EditorEvent::Blurred) {
                    if let Some(p) = this
                        .tabs
                        .iter()
                        .find(|t| t.editor == *editor)
                        .and_then(|t| t.predictions.as_ref())
                    {
                        p.provider.update(cx, predictions::Provider::reset);
                    }
                }
                if matches!(
                    event,
                    EditorEvent::SelectionsChanged { local: true }
                        | EditorEvent::ScrollPositionChanged { local: true, .. }
                ) && this
                    .tabs
                    .get(this.active)
                    .is_some_and(|t| t.editor == *editor)
                {
                    this.queue_positions(cx);
                }
                if matches!(
                    event,
                    EditorEvent::BufferEdited | EditorEvent::SelectionsChanged { local: true }
                ) {
                    if this.panel == Panel::Outline {
                        cx.notify();
                    }
                    this.sync_markdown(
                        editor,
                        matches!(event, EditorEvent::BufferEdited),
                        window,
                        cx,
                    );
                }
                if !matches!(event, EditorEvent::BufferEdited) {
                    return;
                }
                let Some(tab) = this.tabs.iter_mut().find(|tab| tab.editor == *editor) else {
                    return;
                };
                notebook::sync(tab, window, cx);
                if tab.conflicts.is_some() {
                    tab.refresh_conflicts(cx);
                }
                let family = semantic::server_name(&tab.path);
                let buffer = tab.buffer.read(cx);
                if this.tree_preview == Some(editor.entity_id()) {
                    this.tree_preview = None;
                }
                tab.dirty = tab.draft_title.is_some() || buffer.is_dirty();
                let auto = buffer.len() <= 64 * 1024;
                tab.checkpoint(matches!(this.project, Some(Project::Server(_))), cx);
                this.store_marks(editor,cx);
                this.remap_blame(editor, window, cx);
                let active = this
                    .tabs
                    .get(this.active)
                    .filter(|tab| tab.editor == *editor);
                let uses_extension = active.is_some_and(|tab| language_tools::matches(tab.language_path()));
                if let Some(server) = family {
                    diagnostics::invalidate(this, server, cx);
                    for (i, doc) in this.tabs.iter().enumerate() {
                        if semantic::server_name(&doc.path) == Some(server)
                            && doc.editor.read(cx).inlay_hints_enabled()
                        {
                            doc.editor.update(cx, |e, cx| {
                                if i == this.active {
                                    e.refresh_paired_hints(false, window, cx)
                                } else {
                                    e.invalidate_paired_hints(cx)
                                }
                            });
                        }
                    }
                }
                if active.is_some() {
                    this.refresh_find(window, cx);
                }
                if uses_extension {
                    this.invalidate_language_items();
                    if auto {
                        this.local_language_command("auto", window, cx);
                    }
                }
                cx.notify();
            },
        );
        Document {
            marks,
            draft_title: None,
            notebook: notebook::State::open(&path, &editor, cx).ok(),
            pinned: false,
            conflicts: None,
            predictions: None,
            format_on_save: false,
            blame: Default::default(),
            journal: Default::default(),
            thread: Default::default(),
            language,
            language_override: None,
            path,
            editor,
            buffer,
            parent: text.parent,
            line_endings: text.line_endings,
            base: text.base,
            dirty: false,
            query: String::new(),
            find_draft: None,
            find: Default::default(),
            ex_history: Default::default(),
            _subscription: subscription,
            _completion_observer: completion_observer,
        }
    }
    fn saved(
        &mut self,
        saving: PendingSave,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let PendingSave {
            editor,
            snapshot,
            close,
        } = saving;
        if let Some((index, tab)) = self
            .tabs
            .iter_mut()
            .enumerate()
            .find(|(_, tab)| tab.editor == editor)
        {
            let unchanged = tab.buffer.read(cx).text_snapshot().version() == snapshot.version();
            tab.record_save(
                snapshot,
                text,
                matches!(self.project, Some(Project::Server(_))),
                cx,
            );
            let notice = if tab.dirty {
                format!("{} · Modifications récentes non enregistrées", tab.path)
            } else {
                format!("{} · Enregistré", tab.path)
            };
            let dirty = tab.dirty;
            self.message(notice, dirty, cx);
            if let Some(remaining) = close
                && unchanged
                && !dirty
            {
                self.close(index, window, cx);
                self.continue_close(remaining, window, cx);
            } else if !dirty && self.panel == Panel::Git && self.sidebar && self.wide_layout(window)
            {
                self.run_git(GitCommand::Status, cx);
            }
        }
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_document(None, window, cx);
    }

    fn save_document(
        &mut self,
        close: Option<tab_session::Batch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.get(self.active).filter(|t| t.draft_title.is_some()) {
            let after = close.map_or(AfterDraft::Stay, AfterDraft::Close);
            self.present(Form::Draft(tab.editor.clone(), after), window, cx);
            return;
        }
        if self
            .tabs
            .get(self.active)
            .is_some_and(|tab| tab.format_on_save)
        {
            self.format_documents(
                Method::Formatting,
                semantic::formatting::After::Save(close),
                window,
                cx,
            );
        } else {
            self.save_unformatted(close, window, cx)
        }
    }

    fn save_unformatted(
        &mut self,
        close: Option<tab_session::Batch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write_document(close, None, window, cx);
    }

    fn write_document(
        &mut self,
        close: Option<tab_session::Batch>,
        ending: Option<language::LineEnding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_format_pending() {
            self.message("Formatage en cours. Réessayez ensuite.", true, cx);
            return;
        }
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
            let text = match ending {
                Some(ending) => tab.converted_contents(ending, cx),
                None => tab.contents(false, cx),
            };
            let text = match text {
                Ok(text) => text,
                Err(error) => return self.message(error.to_string(), true, cx),
            };
            let base = tab.base.clone();
            let Some(project) = self.project.clone() else {
                self.message("Projet indisponible", true, cx);
                return;
            };
            let saving = PendingSave {
                editor: tab.editor.clone(),
                snapshot: tab.buffer.read(cx).text_snapshot(),
                close,
            };
            self.start(
                project,
                path,
                Operation::Save {
                    base,
                    text,
                    parent: tab.parent.clone(),
                },
                Some(Completion::Save(saving, ending)),
                window,
                cx,
            );
        }
    }
    fn refresh_projects(&mut self, cx: &mut Context<Self>) {
        let listing = cx.background_spawn(async { storage::local_projects() });
        self.project_refresh = Some(cx.spawn(async move |workspace, cx| {
            let result = listing.await;
            if let Err(error) =
                workspace.update(cx, |workspace, cx| workspace.projects_listed(result, cx))
            {
                eprintln!("Projects: {error}");
            }
        }));
    }

    fn projects_listed(&mut self, result: Result<Vec<String>>, cx: &mut Context<Self>) {
        match result {
            Ok(projects) => self.locals = projects,
            Err(error) => self.message(format!("Projets · {error:#}"), true, cx),
        }
        cx.notify();
    }

    fn run_git(&mut self, command: GitCommand, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.git_options = false;
        let Some(project) = self.project.clone() else {
            return;
        };
        if matches!(&command, GitCommand::StageAll) && self.tabs.iter().any(|tab| tab.dirty) {
            self.message(
                "Enregistrez les brouillons avant de tout indexer.",
                true,
                cx,
            );
            return;
        }
        if let GitCommand::Stage(path)
        | GitCommand::Hunk {
            path,
            staged: false,
            ..
        } = &command
            && self.tabs.iter().any(|tab| tab.path == *path && tab.dirty)
        {
            self.message("Enregistrez le fichier avant de l’indexer.", true, cx);
            return;
        }
        let revision = self
            .git_report
            .as_ref()
            .map(|report| report.revision.clone())
            .unwrap_or_default();
        let notice = match &command {
            GitCommand::Hunk { staged: true, .. } => Some("Bloc retiré de l’index"),
            GitCommand::Hunk { staged: false, .. } => Some("Bloc indexé"),
            GitCommand::StageAll => Some("Modifications indexées"),
            GitCommand::UnstageAll => Some("Index vidé · fichiers conservés"),
            GitCommand::Stage(_) => Some("Fichier indexé"),
            GitCommand::Unstage(_) => Some("Fichier retiré de l’index"),
            GitCommand::Commit(_) => Some("Commit créé"),
            GitCommand::FinishMerge(_) => Some("Fusion terminée"),
            GitCommand::Resolve { .. } => Some("Conflit résolu et fichier indexé"),
            GitCommand::TrackBranch { .. } => {
                Some("Suivi configuré · touchez la branche pour l’activer")
            }
            GitCommand::RenameBranch { .. } => Some("Branche renommée"),
            GitCommand::Branch(_) => Some("Branche créée et activée"),
            _ => None,
        };
        self.busy = true;
        self.git_error.clear();
        let preserve = matches!(
            command,
            GitCommand::Transfer(_) | GitCommand::AddRemote { .. } | GitCommand::History(_) | GitCommand::Stashes(_)
        );
        let resolved = match &command {
            GitCommand::Resolve { path, .. } => Some(path.clone()),
            _ => None,
        };
        let committed = matches!(command, GitCommand::Commit(_) | GitCommand::FinishMerge(_));
        self.message("Git…", false, cx);
        let job = cx.background_spawn(async move {
            let mut command = command;
            let mut revision = revision;
            // Direct editor actions have no status panel to supply a revision.
            // Reuse the normal stale-index checks for the subsequent operation.
            if revision.is_empty()
                && matches!(
                    command,
                    GitCommand::Stage(_)
                        | GitCommand::Resolve { .. }
                        | GitCommand::Unstage(_)
                        | GitCommand::StageAll
                        | GitCommand::UnstageAll
                        | GitCommand::Diff { .. }
                )
            {
                let current = storage::git(
                    &project,
                    source_control::Request {
                        command: GitCommand::Status,
                        revision: String::new(),
                    },
                )?;
                ensure!(current.initialized, "Initialisez d’abord le dépôt Git.");
                if let GitCommand::Diff { path, staged } = &mut command {
                    *staged = !current.files.iter().any(|f| f.path == *path && !f.staged);
                    ensure!(
                        current.files.iter().any(|f| f.path == *path),
                        "Aucune modification enregistrée pour ce fichier."
                    );
                }
                revision = current.revision;
            }
            storage::git(&project, source_control::Request { command, revision })
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |this, cx| {
                this.busy = false;
                this.notice.clear();
                match result {
                    Ok(report) => {
                        if let Some(path) = resolved
                            && let Some(tab) =
                                this.tabs.iter_mut().find(|t| t.path == path && !t.dirty)
                        {
                            tab.end_conflicts(cx);
                        }
                        if committed {
                            this.invalidate_blame(cx);
                        }
                        this.git_tabs.received(this.git_report.as_ref(), &report);
                        this.review.received(report.comparison.as_ref());
                        this.graph.received(report.log.as_ref());
                        this.git_report = Some(report);
                        if let Some(notice) = notice {
                            this.message(notice, false, cx);
                        }
                    }
                    Err(error) => {
                        if preserve {
                            this.message(error.to_string(), true, cx);
                        } else {
                            this.git_report = None;
                        }
                        this.git_error = format!("{error:#}");
                    }
                }
                cx.notify();
            }) {
                eprintln!("Git: {error}");
            }
        })
        .detach();
    }

    fn toggle(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.git_options = false;
        self.tree_selection = None;
        self.tree_menu = false;
        let wide = self.wide_layout(window);
        if panel == Panel::Actions {
            self.capture_palette(window, cx);
        }
        let browsing_actions =
            panel == Panel::Actions && wide && matches!(self.form, Some(Form::Find));
        if self.form.is_some() && !browsing_actions {
            self.suspend_find();
            self.dismiss(window, cx);
        }
        if panel == Panel::Projects {
            self.refresh_projects(cx);
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.tree_nav = Default::default();
        let same = self.panel == panel;
        if wide {
            self.sidebar = !same || !self.sidebar;
        } else {
            self.compact_panel = !same || !self.compact_panel;
            self.focus(window, cx);
        }
        self.panel = panel;
        if panel == Panel::Files
            && (if wide {
                self.sidebar
            } else {
                self.compact_panel || self.tabs.is_empty()
            })
        {
            window.focus(&self.tree_focus, cx);
            window.dismiss_virtual_keyboard();
        }
        if panel == Panel::Git
            && (if wide {
                self.sidebar
            } else {
                self.compact_panel
            } || self.tabs.is_empty())
        {
            window.focus(&self.git_focus, cx);
            window.dismiss_virtual_keyboard();
            self.run_git(GitCommand::Status, cx);
        }
        if panel == Panel::Servers
            && (if wide {
                self.sidebar
            } else {
                self.compact_panel
            } || self.tabs.is_empty())
        {
            self.refresh_profiles(cx);
        }
        // An empty result is still a completed search. Reserve the first page
        // immediately, even when the initial request queues behind restoration.
        if panel == Panel::Extensions && self.market.shown == 0 && self.market.query.is_empty() {
            self.market.shown = 16;
            self.refresh_extensions(String::new(), cx);
        }
        if !self.busy && !self.error {
            self.notice.clear();
        }
        window.dismiss_virtual_keyboard();
        cx.notify();
    }
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, active)) = self.settings.recent.clone() else {
            return;
        };
        let paths = self.settings.open_tabs.clone();
        let project = self.settings.recent_local(&name);
        self.load_local_session(project, active, paths, false, window, cx);
    }

    fn load_local_session(
        &mut self,
        project: Project,
        active: String,
        paths: Vec<String>,
        switching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.message("Restauration des onglets…", false, cx);
        let job = cx.background_spawn(async move { Session::read_in(project, active, paths) });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = job.await;
            if let Err(error) = workspace.update_in(cx, |workspace, window, cx| match result {
                Ok(session) if switching => workspace.stage_session(session, true, window, cx),
                Ok(session) => workspace.restore_session(session, window, cx),
                Err(error) => {
                    workspace.busy = false;
                    workspace.message(format!("Restauration · {error:#}"), true, cx);
                }
            }) {
                eprintln!("Session: {error}");
            }
        })
        .detach();
    }

    fn restore_session(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        let switching = matches!(session.project, Project::Server(_));
        self.stage_session(session, switching, window, cx);
    }

    fn stage_session(
        &mut self,
        session: Session,
        switching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.position_task = None;
        self.busy = true;
        self.restore_next_tab(session, Vec::new(), switching, window, cx);
    }

    fn restore_next_tab(
        &mut self,
        mut session: Session,
        mut tabs: Vec<Document>,
        switching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keep partial tabs private so selection changes cannot checkpoint an
        // incomplete session or overwrite a temporarily unavailable active path.
        if let Some((path, text)) = session.documents.pop_front() {
            tabs.push(self.create_document(path, text, Some(&session.project), window, cx));
            if !session.documents.is_empty() {
                cx.on_next_frame(window, move |workspace, window, cx| {
                    workspace.restore_next_tab(session, tabs, switching, window, cx);
                });
                return;
            }
        }
        self.busy = false;
        if switching {
            // Loading and staging can span several frames. Never evict a draft
            // typed in the old editor during that time.
            if let Err(e) = self.can_switch() {
                self.message(e.to_string(), true, cx);
                return;
            }
            if self.form.is_some() || self.tabs.iter().any(|t| t.buffer.read(cx).is_dirty()) {
                self.message("Reprise annulée · Le projet ouvert a changé", true, cx);
                return;
            }
            self.invalidate_language_items();
            self.snippets.reset_project();
            self.git_report = None;
            self.git_error.clear();
            self.compact_panel = false;
            self.menu_open = false;
            self.file_menu_open = false;
        }
        if !self.error {
            self.notice.clear();
        }
        self.project_find = Default::default();
        self.rename_history.clear();
        self.entry_history = Default::default();
        self.finder = Default::default();
        self.history = Default::default();
        self.tree_selection = None;
        self.tree_menu = false;
        self.environments = toolchains::Selector::default();
        for cell in self
            .repl
            .pending
            .iter_mut()
            .chain(self.repl.history.iter_mut())
        {
            cell.remove(cx)
        }
        self.repl = repl::State::default();
        self.debug = debug::State::default();
        self.jobs = tasks::Jobs::default();
        self.reset_git_panel();
        self.project = Some(session.project);
        self.panel = Panel::Files;
        self.directory = session.directory;
        self.entries = session.entries;
        self.skipped = session.skipped;
        // Theme and language restoration can finish while these tabs are still private.
        self.split = None;
        self.closed.clear();
        self.preview.view = None;
        self.preview.embedded = None;
        self.alternate = None;
        self.tree_preview = None;
        self.tab_history.clear();
        self.tabs = tabs;
        self.sync_extension_languages(cx);
        for language in self.syntax_languages() {
            language.set_theme(cx.theme().syntax());
        }
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.path == session.active)
            .unwrap_or_default();
        self.restore_layout(&session.active, window, cx);
        if switching {
            self.file_scroll.scroll_to_item(0);
            if self.tabs.is_empty() {
                self.sidebar = true;
                self.compact_panel = true;
            }
            if let Some(Project::Server(remote)) = &self.project {
                self.settings.visit_remote(remote);
                self.settings.checkpoint(cx);
            } else {
                self.remember(cx);
            }
        }
        self.tab_scroll.scroll_to_item(self.active);
        self.focus(window, cx);
        let mut warnings = Vec::from_iter(session.listing_error);
        if !self.skipped.is_empty() {
            warnings.push(format!(
                "{} fichier(s) inaccessible(s) · {}",
                self.skipped.len(),
                self.skipped.join(", ")
            ));
        }
        if !self.previous_drafts.is_empty() {
            warnings.push(format!(
                "{} brouillon(s) à récupérer dans Projets",
                self.previous_drafts.len()
            ));
        }
        if !warnings.is_empty() {
            self.message(warnings.join(" · "), true, cx);
        }
        cx.notify();
    }
}
async fn install_editor_commands(
    handle: gpui::WindowHandle<Workspace>,
    cx: &mut gpui::AsyncApp,
) -> Result<()> {
    // UIKit is still presenting the GPUI controller when open_window resolves.
    // Wait for the first display frame before moving it into the container.
    let (ready, frame) = futures::channel::oneshot::channel();
    let (commands, workspace, context) = handle.update(cx, |_, window, cx| {
        window.on_next_frame(move |_, _| {
            if ready.send(()).is_err() {
                eprintln!("Shortcut installation cancelled");
            }
        });
        (
            EditorCommands::for_window(window),
            cx.weak_entity(),
            window.to_async(cx),
        )
    })?;
    frame.await?;
    commands
        .context("Missing UIKit view")?
        .install(move |command, editor_id| {
            if let Err(error) =
                workspace.update_in(&mut context.clone(), |workspace, window, cx| {
                    // A menu, form or different tab may have opened since the last paint.
                    if (Command::FinderNext as u8..=Command::ReleaseFinder as u8).contains(&(command as u8)) {
                        if matches!(workspace.form, Some(Form::QuickOpen))
                            && editor_id != 0
                            && workspace.palette_target(window, cx) == editor_id
                        {
                            workspace.native_finder(command, window, cx);
                        }
                    } else if matches!(command, Command::NextTab | Command::PreviousTab | Command::ReleaseTabs | Command::CloseTab) {
                        workspace.native_tabs(command, editor_id, window, cx);
                    } else if matches!(
                        command,
                        Command::Previous | Command::Next | Command::Confirm | Command::Dismiss
                    ) {
                        if editor_id != 0 && workspace.palette_target(window, cx) == editor_id {
                            workspace.palette_key(command, window, cx);
                        }
                    } else if workspace.accepts_editor_commands(window, cx)
                        && workspace.tabs[workspace.active].editor.entity_id().as_u64() == editor_id
                    {
                        match command {
                            Command::Save => workspace.save(window, cx),
                            Command::SaveAll => workspace.save_all(window, cx),
                            Command::SaveAs => workspace.present(Form::Copy, window, cx),
                            Command::Undo => workspace.edit("undo", window, cx),
                            Command::Redo => workspace.edit("redo", window, cx),
                            Command::Palette => workspace.open_palette(window, cx),
                            Command::Back => workspace.navigate_history(true, window, cx),
                            Command::Forward => workspace.navigate_history(false, window, cx),
                            Command::Outline => workspace.open_symbols(false, window, cx),
                            Command::ProjectSymbols => workspace.open_symbols(true, window, cx),
                            Command::Rename => {
                                workspace.navigate_symbol(Method::Rename, window, cx)
                            }
                            Command::NextDiagnostic | Command::PreviousDiagnostic => {
                                workspace.step_diagnostic(
                                    command == Command::PreviousDiagnostic,
                                    window,
                                    cx,
                                );
                            }
                            Command::NextPlaceholder | Command::PreviousPlaceholder => workspace
                                .tabs[workspace.active]
                                .editor
                                .update(cx, |editor, cx| {
                                    if !editor.in_snippet()
                                        || editor.marked_text_range(window, cx).is_some()
                                    {
                                        return;
                                    }
                                    if matches!(command, Command::NextPlaceholder) {
                                        editor.move_to_next_snippet_tabstop(window, cx);
                                    } else {
                                        editor.move_to_prev_snippet_tabstop(window, cx);
                                    }
                                }),
                            Command::WordCompletions => {
                                workspace.show_completions(true, window, cx)
                            }
                            Command::Format => {
                                workspace.navigate_symbol(Method::Formatting, window, cx)
                            }
                            Command::InlayHints => {
                                workspace.navigate_symbol(Method::InlayHint, window, cx)
                            }
                            Command::CodeActions => {
                                workspace.navigate_symbol(Method::CodeAction, window, cx)
                            }
                            Command::SignatureHelp => {
                                workspace.navigate_symbol(Method::SignatureHelp, window, cx)
                            }
                            Command::Completions => workspace.show_completions(false, window, cx),
                            Command::Definition => {
                                workspace.navigate_symbol(Method::Definition, window, cx)
                            }
                            Command::References => {
                                workspace.navigate_symbol(Method::References, window, cx)
                            }
                            Command::TypeDefinition => {
                                workspace.navigate_symbol(Method::TypeDefinition, window, cx)
                            }
                            Command::Implementation => {
                                workspace.navigate_symbol(Method::Implementation, window, cx)
                            }
                            Command::QuickOpen => {
                                workspace.open_finder(&Default::default(), window, cx)
                            }
                            Command::GoToLine => workspace.present(Form::GoToLine, window, cx),
                            Command::FindProject => workspace.open_project_find(window, cx),
                            Command::ReplaceProject => workspace.deploy_search(
                                workspace::DeploySearch {
                                    replace_enabled: true,
                                    ..Default::default()
                                },
                                window,
                                cx,
                            ),
                            _ => {}
                        }
                    }
                })
            {
                eprintln!("Editor command {command:?}: {error:#}");
            }
        })?;
    handle.update(cx, |_, _, cx| cx.notify())
}

fn bind_editor_keys(modal: bool, cx: &mut App) {
    cx.clear_key_bindings();
    match settings::KeymapFile::load_asset_allow_partial_failure(settings::DEFAULT_KEYMAP_PATH, cx)
    {
        Ok(bindings) => cx.bind_keys(bindings),
        Err(error) => eprintln!("Keymap failed: {error:#}"),
    }
    notebook::bind(cx);
    cx.bind_keys([
        KeyBinding::new(
            "ctrl-cmd-e",
            editor::actions::ToggleEditPrediction,
            Some("Editor"),
        ),
        KeyBinding::new("alt-tab",editor::actions::ShowEditPrediction,Some("Editor && !edit_prediction")),
        KeyBinding::new("alt-tab",editor::actions::NextEditPrediction,Some("Editor && edit_prediction")),
        KeyBinding::new("alt-shift-tab",editor::actions::PreviousEditPrediction,Some("Editor && edit_prediction")),
        KeyBinding::new("ctrl-cmd-right",editor::actions::AcceptNextWordEditPrediction,Some("Editor && edit_prediction")),
        KeyBinding::new("ctrl-cmd-down",editor::actions::AcceptNextLineEditPrediction,Some("Editor && edit_prediction")),
        KeyBinding::new("tab",editor::actions::AcceptEditPrediction,Some("Editor && edit_prediction && edit_prediction_mode == eager && !showing_completions")),
        KeyBinding::new("escape",editor::actions::Cancel,Some("Editor && edit_prediction && !showing_completions")),
        KeyBinding::new("cmd-=", image_viewer::ZoomIn, Some("ImageViewer")),
        KeyBinding::new("cmd-+", image_viewer::ZoomIn, Some("ImageViewer")),
        KeyBinding::new("cmd--", image_viewer::ZoomOut, Some("ImageViewer")),
        KeyBinding::new("cmd-0", image_viewer::ResetZoom, Some("ImageViewer")),
        KeyBinding::new("cmd-1", image_viewer::ZoomToActualSize, Some("ImageViewer")),
        KeyBinding::new("cmd-shift-0", image_viewer::FitToView, Some("ImageViewer")),
        KeyBinding::new(
            "cmd-w",
            workspace::pane::CloseActiveItem::default(),
            Some("ImageViewer"),
        ),
        KeyBinding::new(
            "escape",
            workspace::pane::CloseActiveItem::default(),
            Some("ImageViewer"),
        ),
        KeyBinding::new(
            "cmd-shift-v",
            markdown_preview::OpenPreview,
            Some("DuoMarkdown > Editor"),
        ),
        KeyBinding::new(
            "cmd-k v",
            markdown_preview::OpenPreviewToTheSide,
            Some("DuoMarkdown > Editor"),
        ),
        KeyBinding::new(
            "cmd-shift-v",
            markdown_preview::CloseAndReturnToEditor,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "escape",
            markdown_preview::CloseAndReturnToEditor,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new("up", markdown_preview::ScrollUp, Some("MarkdownPreview")),
        KeyBinding::new(
            "down",
            markdown_preview::ScrollDown,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "pageup",
            markdown_preview::ScrollPageUp,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "pagedown",
            markdown_preview::ScrollPageDown,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "cmd-up",
            markdown_preview::ScrollToTop,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "cmd-down",
            markdown_preview::ScrollToBottom,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "alt-up",
            markdown_preview::ScrollUpByItem,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new(
            "alt-down",
            markdown_preview::ScrollDownByItem,
            Some("MarkdownPreview"),
        ),
        KeyBinding::new("cmd-f", zed_actions::buffer_search::Deploy::find(), None),
        KeyBinding::new(
            "cmd-e",
            zed_actions::buffer_search::UseSelectionForFind,
            Some("Editor"),
        ),
        KeyBinding::new("cmd-g", search::SelectNextMatch, Some("Editor")),
        KeyBinding::new("cmd-shift-g", search::SelectPreviousMatch, Some("Editor")),
        KeyBinding::new(
            "cmd-alt-f",
            zed_actions::buffer_search::DeployReplace,
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-alt-l",
            zed_actions::buffer_search::Deploy {
                selection_search_enabled: true,
                ..zed_actions::buffer_search::Deploy::find()
            },
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-g",
            search::SelectNextMatch,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "cmd-shift-g",
            search::SelectPreviousMatch,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "cmd-alt-c",
            search::ToggleCaseSensitive,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "cmd-alt-x",
            search::ToggleRegex,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "cmd-alt-w",
            search::ToggleWholeWord,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "cmd-alt-l",
            search::ToggleSelection,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "cmd-alt-f",
            search::ToggleReplace,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "alt-enter",
            search::SelectAllMatches,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "shift-enter",
            search::SelectPreviousMatch,
            Some("BufferSearchBar > Editor"),
        ),
        KeyBinding::new(
            "enter",
            search::SelectNextMatch,
            Some("BufferSearchBar && !in_replace > Editor"),
        ),
        KeyBinding::new(
            "up",
            search::PreviousHistoryQuery,
            Some("BufferSearchBar && !in_replace > Editor"),
        ),
        KeyBinding::new(
            "down",
            search::NextHistoryQuery,
            Some("BufferSearchBar && !in_replace > Editor"),
        ),
        KeyBinding::new(
            "enter",
            search::ReplaceNext,
            Some("BufferSearchBar && in_replace > Editor"),
        ),
        KeyBinding::new(
            "cmd-enter",
            search::ReplaceAll,
            Some("BufferSearchBar && in_replace > Editor"),
        ),
        KeyBinding::new("shift-ctrl-r", zed_actions::agent::OpenAgentDiff, Some("Editor || DuoAgent")),
        KeyBinding::new("cmd-y", zed_actions::agent::Keep, Some("DuoAgentDiff")),
        KeyBinding::new("cmd-alt-y", zed_actions::agent::Keep, Some("DuoAgentDiff")),
        KeyBinding::new("cmd-alt-z", zed_actions::agent::Reject, Some("DuoAgentDiff")),
        KeyBinding::new("shift-alt-y", zed_actions::agent::KeepAll, Some("DuoAgentDiff")),
        KeyBinding::new("shift-alt-z", zed_actions::agent::RejectAll, Some("DuoAgentDiff")),
        KeyBinding::new("shift-alt-u", zed_actions::agent::UndoLastReject, Some("DuoAgent")),
        KeyBinding::new("cmd-alt-k", view::agent_thinking::ToggleThinkingMode, Some("DuoAgent")),
        KeyBinding::new("cmd-alt-'", view::agent_thinking::ToggleThinkingEffortMenu, Some("DuoAgent")),
        KeyBinding::new("ctrl-'", view::agent_thinking::CycleThinkingEffort, Some("DuoAgent")),
        KeyBinding::new("cmd-i",agent_profiles::ToggleProfileSelector,Some("DuoAgent")),
        KeyBinding::new("cmd-alt-shift-n", thread_history::ToggleNewThreadMenu, Some("DuoAgent")),
        KeyBinding::new("cmd-alt-m", thread_history::ToggleOptionsMenu, Some("DuoAgent")),
        KeyBinding::new("shift-tab", thread_history::CycleModeSelector, Some("DuoAgent")),
        KeyBinding::new("cmd-alt-p",agent_profiles::ManageProfiles::default(),Some("DuoAgent")),
        KeyBinding::new("cmd-y", agent_access::AllowOnce, Some("AgentPreview")),
        KeyBinding::new(
            "cmd-alt-z",
            agent_access::RejectOnce,
            Some("AgentRequest || AgentPreview"),
        ),
        KeyBinding::new("cmd-alt-g m", git::OpenModifiedFiles, Some("Editor")),
        KeyBinding::new("ctrl-shift-d", view::comparison_view::Diff, Some("Editor")),
        KeyBinding::new("ctrl-g d", view::comparison_view::Diff, Some("Editor")),
        KeyBinding::new("cmd-ctrl-y", git::StageAll, Some("Editor")),
        KeyBinding::new("cmd-ctrl-shift-y", git::UnstageAll, Some("Editor")),
        KeyBinding::new("cmd-1", view::stash_view::ActivateBranchesTab, Some("GitPicker")),
        KeyBinding::new("cmd-2", view::stash_view::ActivateStashTab, Some("GitPicker")),
        KeyBinding::new("ctrl-shift-v", view::stash_view::ShowStashItem, Some("GitPicker && list")),
        KeyBinding::new("ctrl-shift-backspace", view::stash_view::DropStashItem, Some("GitPicker && list")),
        KeyBinding::new("ctrl-space", view::stash_view::ApplyCurrentStash, Some("GitPicker && detail")),
        KeyBinding::new("ctrl-shift-space", view::stash_view::PopCurrentStash, Some("GitPicker && detail")),
        KeyBinding::new("ctrl-shift-backspace", view::stash_view::DropCurrentStash, Some("GitPicker && detail")),
        KeyBinding::new("tab", view::git_graph::FocusNextTabStop, Some("DuoGit && graph")),
        KeyBinding::new("shift-tab", view::git_graph::FocusPreviousTabStop, Some("DuoGit && graph")),
        KeyBinding::new("tab", view::git_graph::FocusNextTabStop, Some("GitGraphSearchBar > Editor")),
        KeyBinding::new("shift-tab", view::git_graph::FocusPreviousTabStop, Some("GitGraphSearchBar > Editor")),
        KeyBinding::new("ctrl-d", view::git_graph::ScrollDown, Some("DuoGit && graph")),
        KeyBinding::new("ctrl-u", view::git_graph::ScrollUp, Some("DuoGit && graph")),
        KeyBinding::new("enter", view::git_graph::OpenCommitView, Some("DuoGit && graph")),
        KeyBinding::new("cmd-1", view::git_tabs::ActivateChangesTab, Some("DuoGit")),
        KeyBinding::new("cmd-2", view::git_tabs::ActivateHistoryTab, Some("DuoGit")),
        KeyBinding::new("cmd-enter", git::Commit, Some("DuoGit")),
        KeyBinding::new("cmd-up", view::git_panel::FirstEntry, Some("DuoGit && changes")),
        KeyBinding::new("cmd-alt-g r", view::comparison_view::ReviewDiff, Some("DuoGit && comparison")),
        KeyBinding::new("cmd-up", view::git_panel::FirstEntry, Some("DuoGit && comparison")),
        KeyBinding::new("cmd-down", view::git_panel::LastEntry, Some("DuoGit && changes")),
        KeyBinding::new("cmd-down", view::git_panel::LastEntry, Some("DuoGit && comparison")),
        KeyBinding::new("up", view::git_panel::PreviousEntry, Some("DuoGit && changes")),
        KeyBinding::new("up", view::git_panel::PreviousEntry, Some("DuoGit && comparison")),
        KeyBinding::new("down", view::git_panel::NextEntry, Some("DuoGit && changes")),
        KeyBinding::new("down", view::git_panel::NextEntry, Some("DuoGit && comparison")),
        KeyBinding::new("left", view::git_panel::CollapseSelectedEntry, Some("DuoGit && changes")),
        KeyBinding::new("right", view::git_panel::ExpandSelectedEntry, Some("DuoGit && changes")),
        KeyBinding::new("ctrl-alt-p", zed_actions::toolchain::Select, Some("Editor || DuoToolchain")),
        KeyBinding::new("cmd-shift-a", zed_actions::toolchain::AddToolchain, Some("DuoToolchain")),
        KeyBinding::new("ctrl-shift-enter", zed_actions::repl::Run, Some("Editor || DuoRepl")),
        KeyBinding::new("ctrl-alt-enter", zed_actions::repl::RunInPlace, Some("Editor || DuoRepl")),
        KeyBinding::new("f4", debugger::Start, Some("Editor || DuoDebug")),
        KeyBinding::new("f5", debugger::Continue, Some("Editor || DuoDebug")),
        KeyBinding::new("shift-f5", debugger::Stop, Some("Editor || DuoDebug")),
        KeyBinding::new("f6", debugger::Pause, Some("Editor || DuoDebug")),
        KeyBinding::new("f10", debugger::StepOver, Some("Editor || DuoDebug")),
        KeyBinding::new("f11", debugger::StepInto, Some("Editor || DuoDebug")),
        KeyBinding::new("shift-f11", debugger::StepOut, Some("Editor || DuoDebug")),
        KeyBinding::new("cmd-shift-d", zed_actions::debug_panel::ToggleFocus, Some("Editor || DuoDebug")),
        KeyBinding::new("f9", editor::actions::ToggleBreakpoint, Some("Editor || DuoDebug")),
        KeyBinding::new("cmd-shift-r", zed_actions::Spawn::modal(), Some("Editor")),
        KeyBinding::new("cmd-alt-r", zed_actions::Rerun::default(), Some("Editor")),
        KeyBinding::new("cmd-y", git::StageFile, Some("Editor")),
        KeyBinding::new("cmd-f8", editor::actions::GoToHunk,Some("Editor")),
        KeyBinding::new("cmd-shift-f8",editor::actions::GoToPreviousHunk,Some("Editor")),
        KeyBinding::new("cmd-shift-y", git::UnstageFile, Some("Editor")),
        KeyBinding::new("cmd-s", workspace::Save { save_intent: None }, None),
        KeyBinding::new("cmd-alt-s", workspace::SaveAll { save_intent: None }, None),
        KeyBinding::new("cmd-shift-s", workspace::SaveAs, None),
        KeyBinding::new(
            "cmd-\\",
            workspace::pane::SplitRight::default(),
            Some("Editor"),
        ),
        KeyBinding::new("shift-escape", workspace::ToggleZoom, Some("Editor")),
        KeyBinding::new("cmd-1", workspace::ActivatePane(0), Some("Editor")),
        KeyBinding::new("cmd-2", workspace::ActivatePane(1), Some("Editor")),
        KeyBinding::new(
            "cmd-k right",
            workspace::pane::SplitRight::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "ctrl-alt-right",
            workspace::pane::SplitRight::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k cmd-right",
            workspace::ActivatePaneRight,
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k shift-right",
            workspace::SwapPaneRight,
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k left",
            workspace::pane::SplitLeft::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "ctrl-alt-left",
            workspace::pane::SplitLeft::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k cmd-left",
            workspace::ActivatePaneLeft,
            Some("Editor"),
        ),
        KeyBinding::new("cmd-k shift-left", workspace::SwapPaneLeft, Some("Editor")),
        KeyBinding::new(
            "cmd-k down",
            workspace::pane::SplitDown::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "ctrl-alt-down",
            workspace::pane::SplitDown::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k cmd-down",
            workspace::ActivatePaneDown,
            Some("Editor"),
        ),
        KeyBinding::new("cmd-k shift-down", workspace::SwapPaneDown, Some("Editor")),
        KeyBinding::new(
            "cmd-k up",
            workspace::pane::SplitUp::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "ctrl-alt-up",
            workspace::pane::SplitUp::default(),
            Some("Editor"),
        ),
        KeyBinding::new("cmd-k cmd-up", workspace::ActivatePaneUp, Some("Editor")),
        KeyBinding::new("cmd-k shift-up", workspace::SwapPaneUp, Some("Editor")),
        KeyBinding::new(
            "cmd-k shift-enter",
            workspace::pane::TogglePinTab,
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-shift-t",
            workspace::pane::ReopenClosedItem,
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-w",
            workspace::pane::CloseActiveItem::default(),
            Some("Editor"),
        ),
        KeyBinding::new("ctrl-tab", view::tab_switcher::Toggle::default(), Some("Editor")),
        KeyBinding::new("ctrl-shift-tab", view::tab_switcher::Toggle { select_last: true }, Some("Editor")),
        KeyBinding::new("ctrl-tab", view::tab_switcher::Toggle::default(), Some("TabSwitcher")),
        KeyBinding::new("ctrl-shift-tab", view::tab_switcher::Toggle { select_last: true }, Some("TabSwitcher")),
        KeyBinding::new("ctrl-up", view::tab_switcher::Toggle { select_last: true }, Some("TabSwitcher")),
        KeyBinding::new("ctrl-down", view::tab_switcher::Toggle::default(), Some("TabSwitcher")),
        KeyBinding::new("ctrl-backspace", view::tab_switcher::CloseSelectedItem, Some("TabSwitcher")),
        KeyBinding::new(
            "alt-cmd-left",
            workspace::pane::ActivatePreviousItem::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "alt-cmd-right",
            workspace::pane::ActivateNextItem::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "ctrl-shift-pageup",
            workspace::pane::SwapItemLeft,
            Some("Editor"),
        ),
        KeyBinding::new(
            "ctrl-shift-pagedown",
            workspace::pane::SwapItemRight,
            Some("Editor"),
        ),
        KeyBinding::new("ctrl-0", workspace::pane::ActivateLastItem, Some("Editor")),
        KeyBinding::new("ctrl-1", workspace::pane::ActivateItem(0), Some("Editor")),
        KeyBinding::new("ctrl-2", workspace::pane::ActivateItem(1), Some("Editor")),
        KeyBinding::new("ctrl-3", workspace::pane::ActivateItem(2), Some("Editor")),
        KeyBinding::new("ctrl-4", workspace::pane::ActivateItem(3), Some("Editor")),
        KeyBinding::new("ctrl-5", workspace::pane::ActivateItem(4), Some("Editor")),
        KeyBinding::new("ctrl-6", workspace::pane::ActivateItem(5), Some("Editor")),
        KeyBinding::new("ctrl-7", workspace::pane::ActivateItem(6), Some("Editor")),
        KeyBinding::new("ctrl-8", workspace::pane::ActivateItem(7), Some("Editor")),
        KeyBinding::new("ctrl-9", workspace::pane::ActivateItem(8), Some("Editor")),
        KeyBinding::new(
            "cmd-k w",
            workspace::pane::CloseAllItems::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k u",
            workspace::pane::CloseCleanItems::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k e",
            workspace::pane::CloseItemsToTheLeft::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-k t",
            workspace::pane::CloseItemsToTheRight::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "alt-cmd-t",
            workspace::pane::CloseOtherItems::default(),
            Some("Editor"),
        ),
        KeyBinding::new(
            "cmd-shift-e",
            workspace::pane::RevealInProjectPanel::default(),
            Some("Editor"),
        ),
        KeyBinding::new("cmd-k m", language_selector::Toggle, Some("Editor")),
        KeyBinding::new("cmd-k s", workspace::SaveWithoutFormat, None),
        KeyBinding::new("ctrl--", workspace::GoBack, None),
        KeyBinding::new("ctrl-_", workspace::GoForward, None),
        KeyBinding::new("cmd-shift-f", workspace::DeploySearch::default(), None),
        KeyBinding::new(
            "cmd-shift-h",
            workspace::DeploySearch {
                replace_enabled: true,
                ..Default::default()
            },
            None,
        ),
        KeyBinding::new("cmd-p", finder::ToggleFileFinder::default(), None),
        KeyBinding::new("ctrl-g", editor::actions::ToggleGoToLine, None),
        KeyBinding::new("cmd-n", NewFile, None),
        // The panel-specific binding must win over the workspace fallback.
        KeyBinding::new("cmd-n", thread_history::NewThread, Some("DuoAgent")),
        KeyBinding::new("cmd-shift-o", zed_actions::outline::ToggleOutline, None),
        KeyBinding::new("f2", editor::actions::Rename, None),
        KeyBinding::new("f12", editor::actions::GoToDefinition::default(), None),
        KeyBinding::new(
            "alt-shift-f12",
            editor::actions::FindAllReferences::default(),
            None,
        ),
        KeyBinding::new(
            "cmd-f12",
            editor::actions::GoToTypeDefinition::default(),
            None,
        ),
        KeyBinding::new(
            "shift-f12",
            editor::actions::GoToImplementation::default(),
            None,
        ),
        KeyBinding::new(
            "cmd-shift-i",
            editor::actions::Format,
            Some("Editor && mode == full"),
        ),
        KeyBinding::new(
            "ctrl-:",
            editor::actions::ToggleInlayHints,
            Some("Editor && mode == full"),
        ),
        KeyBinding::new(
            "cmd-.",
            editor::actions::ToggleCodeActions::default(),
            Some("Editor && mode == full"),
        ),
        KeyBinding::new(
            "up",
            editor::actions::ContextMenuPrevious,
            Some("Editor && showing_code_actions"),
        ),
        KeyBinding::new(
            "down",
            editor::actions::ContextMenuNext,
            Some("Editor && showing_code_actions"),
        ),
        KeyBinding::new(
            "enter",
            editor::actions::ConfirmCodeAction::default(),
            Some("Editor && showing_code_actions"),
        ),
        KeyBinding::new(
            "escape",
            editor::actions::Cancel,
            Some("Editor && showing_code_actions"),
        ),
        KeyBinding::new("cmd-i", editor::actions::ShowSignatureHelp, Some("Editor")),
        KeyBinding::new(
            "escape",
            editor::actions::Cancel,
            Some("Editor && signature_help_visible && !menu"),
        ),
        KeyBinding::new(
            "down",
            editor::actions::SignatureHelpNext,
            Some("Editor && showing_signature_help && !menu"),
        ),
        KeyBinding::new(
            "up",
            editor::actions::SignatureHelpPrevious,
            Some("Editor && showing_signature_help && !menu"),
        ),
        KeyBinding::new("cmd-k cmd-i", editor::actions::Hover, None),
        KeyBinding::new("cmd-t", workspace::ToggleProjectSymbols, None),
        KeyBinding::new("alt-cmd-o", zed_actions::OpenRecent::default(), None),
        KeyBinding::new("ctrl-r", zed_actions::OpenRecent::default(), None),
        KeyBinding::new("cmd-shift-m", diagnostics::Deploy, Some("Editor")),
        KeyBinding::new("ctrl-r", diagnostics::ToggleDiagnosticsRefresh, Some("ProjectDiagnostics")),
        KeyBinding::new(
            "cmd-k",
            recents::ToggleActionsMenu,
            Some("RecentProjects || (RecentProjects > Editor)"),
        ),
        KeyBinding::new(
            "shift-backspace",
            recents::RemoveSelected,
            Some("RecentProjects || (RecentProjects > Editor)"),
        ),
        KeyBinding::new(
            "left",
            entry_rename::CollapseSelectedEntry,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "right",
            entry_rename::ExpandSelectedEntry,
            Some("ProjectPanel"),
        ),
        KeyBinding::new("cmd-up", entry_rename::SelectParent, Some("ProjectPanel")),
        KeyBinding::new(
            "alt-down",
            entry_rename::SelectNextDirectory,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "alt-up",
            entry_rename::SelectPrevDirectory,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "cmd-d",
            editor::actions::SelectNext {
                replace_newest: false,
            },
            Some("Editor && mode == full"),
        ),
        KeyBinding::new(
            "cmd-k cmd-d",
            editor::actions::SelectNext {
                replace_newest: true,
            },
            Some("Editor && mode == full"),
        ),
        KeyBinding::new(
            "cmd-k p",
            zed_actions::workspace::CopyPath,
            Some("Editor && mode == full"),
        ),
        KeyBinding::new(
            "cmd-alt-shift-f",
            entry_rename::NewSearchInDirectory,
            Some("ProjectPanel"),
        ),
        KeyBinding::new("cmd-d", entry_rename::Duplicate, Some("ProjectPanel")),
        KeyBinding::new(
            "cmd-alt-c",
            zed_actions::workspace::CopyPath,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "alt-cmd-shift-c",
            zed_actions::workspace::CopyRelativePath,
            Some("ProjectPanel"),
        ),
        KeyBinding::new("backspace", entry_rename::Trash, Some("ProjectPanel")),
        KeyBinding::new("delete", entry_rename::Trash, Some("ProjectPanel")),
        KeyBinding::new("cmd-c", entry_rename::Copy, Some("ProjectPanel")),
        KeyBinding::new("cmd-x", entry_rename::Cut, Some("ProjectPanel")),
        KeyBinding::new("cmd-v", entry_rename::Paste, Some("ProjectPanel")),
        KeyBinding::new("cmd-backspace", entry_rename::Trash, Some("ProjectPanel")),
        KeyBinding::new("cmd-z", entry_rename::Undo, Some("ProjectPanel")),
        KeyBinding::new("cmd-shift-z", entry_rename::Redo, Some("ProjectPanel")),
        KeyBinding::new("f2", entry_rename::Rename, Some("ProjectPanel")),
        KeyBinding::new("enter", entry_rename::Rename, Some("ProjectPanel")),
        KeyBinding::new(
            "shift-f10",
            entry_rename::OpenContextMenu,
            Some("ProjectPanel"),
        ),
        KeyBinding::new("cmd-n", entry_rename::NewFile, Some("ProjectPanel")),
        KeyBinding::new(
            "alt-cmd-n",
            entry_rename::NewDirectory,
            Some("ProjectPanel"),
        ),
        KeyBinding::new("space", entry_rename::Open, Some("ProjectPanel")),
        KeyBinding::new("pageup", view::entry_open::ScrollUp, Some("ProjectPanel")),
        KeyBinding::new("pagedown", view::entry_open::ScrollDown, Some("ProjectPanel")),
        KeyBinding::new("ctrl-cmd-o", zed_actions::OpenRemote::default(), None),
        KeyBinding::new(
            "ctrl-cmd-shift-o",
            zed_actions::OpenRemote {
                from_existing_connection: true,
                ..Default::default()
            },
            None,
        ),
        KeyBinding::new("cmd-ctrl-shift-r", ShowServers, None),
        KeyBinding::new("cmd-shift-p", ShowActions, None),
        KeyBinding::new("cmd-shift-x", zed_actions::Extensions::default(),None),
    ]);
    view::preview::embedded::bind(cx);
    agent_queue::bind(cx);
    composer::bind(cx);
    context_picker::bind(cx);
    view::thread_search::bind(cx);
    view::outline_panel::bind(cx);
    finder::bind(cx);
    cx.bind_keys([
        KeyBinding::new("cmd-k cmd-h", zed_actions::ShowIncomingCalls, Some("Editor && mode == full")),
        KeyBinding::new("cmd-k cmd-h", zed_actions::ToggleDirection, Some("DuoCalls || (DuoCalls > Editor)")),
        KeyBinding::new("cmd-k right", menu::SelectChild, Some("DuoCalls || (DuoCalls > Editor)")),
        KeyBinding::new("cmd-k left", menu::SelectParent, Some("DuoCalls || (DuoCalls > Editor)")),
        KeyBinding::new("cmd-enter", menu::SecondaryConfirm, Some("DuoCalls || (DuoCalls > Editor)")),
        KeyBinding::new("ctrl-enter", menu::SecondaryConfirm, Some("DuoCalls || (DuoCalls > Editor)")),
    ]);

    if modal {
        match settings::KeymapFile::load_asset_allow_partial_failure(settings::VIM_KEYMAP_PATH, cx)
        {
            Ok(bindings) => cx.bind_keys(bindings),
            Err(error) => eprintln!("Vim keymap: {error:#}"),
        }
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
            vim::init(cx);
            let opening = cx.open_window(WindowOptions::default(), move |window, cx| {
                let view = cx.new(|cx| Workspace::new(window, cx));
                view.update(cx, |this, cx| {
                    this.market.launch_pending = true;
                    if let Err(error) = this.market.restore(cx) {
                        this.message(format!("Extensions · {error}"), true, cx);
                    }
                    #[cfg(target_env = "sim")]
                    if let Ok(id) = std::env::var("ZED_IOS_RECOVERY_ID") {
                        if let Err(error) = recovery::test_stage(&id, this, window, cx) {
                            eprintln!("Draft QA failed: {error:#}");
                        }
                        return;
                    }
                    #[cfg(target_env = "sim")]
                    if std::env::var_os("ZED_IOS_SMOKE").is_some() {
                        if let Err(error) = smoke::check(this, window, cx)
                            .and_then(|()| workspace_smoke::check(window, cx))
                            .and_then(|()| workspace_smoke::start_touch_test(this, window, cx))
                        {
                            eprintln!("Smoke failed: {error:#}");
                        }
                        return;
                    }
                    #[cfg(target_env = "sim")]
                    if matches!(
                        std::env::var("ZED_IOS_MARKET_CHECK").as_deref(),
                        Ok("install" | "verify" | "disable-test" | "enable-test" | "remove-test")
                    ) || std::env::var_os("ZED_MARKET_CACHE_ID").is_some() {
                        // The marketplace acceptance test uses an in-memory document.
                        // Do not reopen or checkpoint a project from a previous launch.
                        smoke::market_test(window, cx);
                        return;
                    }
                    this.refresh_projects(cx);
                    this.restore(window, cx);
                    #[cfg(target_env = "sim")]
                    smoke::market_test(window, cx);
                    this.profiles.preparing_key = true;
                    let job = cx.background_spawn(async {
                        storage::atomic(
                            &storage::data().join("id_ed25519.pub"),
                            ssh::public_key()?.as_bytes(),
                        )
                    });
                    cx.spawn(async move |workspace, cx| {
                        let result = job.await;
                        if let Err(update_error) = workspace.update(cx, |workspace, cx| {
                            workspace.profiles.preparing_key = false;
                            if let Err(error) = result {
                                workspace.message(format!("SSH : {error:#}"), true, cx);
                            }
                        }) {
                            eprintln!("SSH: {update_error}");
                        }
                    })
                    .detach();
                });
                view
            });
            cx.spawn(async move |cx| {
                let handle = match opening.await {
                    Ok(handle) => handle,
                    Err(error) => return eprintln!("Window failed: {error:#}"),
                };
                if let Err(error) = install_editor_commands(handle, cx).await {
                    eprintln!("Editor shortcuts failed: {error:#}");
                }
                #[cfg(target_env = "sim")]
                if std::env::var_os("ZED_IOS_SMOKE").is_some() {
                    return;
                }
                eprintln!("ZED_IOS_WINDOW_OK");
            })
            .detach();
            cx.activate(true);
        });
    Ok(())
}
