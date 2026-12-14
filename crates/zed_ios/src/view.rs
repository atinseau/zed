use super::*;
#[path = "conflicts.rs"]
pub(super) mod conflicts;
#[path = "debug_view.rs"]
mod debug_view;
#[path = "notebook_view.rs"]
mod notebook_view;
#[path = "download.rs"]
pub(super) mod download;
#[path = "entry_open.rs"]
pub(super) mod entry_open;
#[path = "tree_navigation.rs"]
pub(super) mod tree_navigation;
#[path = "tab_switcher.rs"]
pub(super) mod tab_switcher;
#[path = "panes.rs"]
pub(super) mod panes;
#[path = "picture.rs"]
pub(super) mod picture;
#[path = "preview.rs"]
pub(super) mod preview;
#[path = "repl_view.rs"]
mod repl_view;
#[path = "snippets_view.rs"]
mod snippets_view;
#[path = "task_view.rs"]
mod task_view;
#[path="market_versions_view.rs"]
mod market_versions_view;
#[path = "branch_context.rs"]
pub(super) mod branch_context;
#[path = "context_view.rs"]
mod context_view;
#[path = "composer_view.rs"]
mod composer_view;
#[path = "agent_thinking.rs"]
pub(super) mod agent_thinking;
#[path = "outline_panel.rs"]
pub(super) mod outline_panel;
#[path = "queue_view.rs"]
mod queue_view;
#[path = "thread_search.rs"]
pub(super) mod thread_search;
#[path = "toolchain_view.rs"]
mod toolchain_view;
#[path = "git_tabs.rs"]
pub(super) mod git_tabs;
#[path = "git_panel.rs"]
pub(super) mod git_panel;
#[path = "finder_view.rs"]
mod finder_view;
#[path = "git_documents.rs"]
pub(super) mod git_documents;
#[path = "tools_view.rs"]
mod tools_view;
pub(super) use tools_view::{comparison_view, git_graph, stash_view};
use panes::Menu;
const PANEL: u32 = 0x252930;
const TITLE: u32 = 0x30353e;
const LINE: u32 = 0x1d2026;
const TEXT: u32 = 0xd4dae3;
const MUTED: u32 = 0x9ca5b4;
const BLUE: u32 = 0x82b9f4;
const GREEN: u32 = 0x9ac989;
const SELECT: u32 = 0x36475d;
const ORANGE: u32 = 0xe5ab72;

// Editor consumes the bubbling mouse-down even when focus has not changed.
fn request_keyboard(event: &gpui::MouseDownEvent, window: &mut Window, _: &mut App) {
    if event.button == MouseButton::Left {
        #[cfg(target_env = "sim")]
        workspace_smoke::keyboard_requested();
        window.request_virtual_keyboard();
    }
}

pub(super) fn suggestion_page(
    width: f32,
    count: usize,
    first: usize,
    label_width: f32,
) -> std::ops::Range<usize> {
    // Reserve the close button and, when needed, both navigation targets.
    let room = if count as f32 * label_width <= width - 40. {
        width - 40.
    } else {
        width - 120.
    };
    let capacity = ((room / label_width) as usize).max(1);
    let start = first.min(count.saturating_sub(1)) / capacity * capacity;
    start..(start + capacity).min(count)
}

fn row() -> gpui::Div {
    div().flex().items_center()
}
fn icon(name: &str, tint: u32) -> gpui::Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(17.))
        .flex_none()
        .text_color(rgb(tint))
}
fn label(text: impl Into<SharedString>) -> gpui::Div {
    div().min_w_0().flex_1().truncate().child(text.into())
}
pub(super) fn catalogue_row(title: gpui::Div, detail: String) -> gpui::Div {
    div()
        .pl_3()
        .pr_1()
        .pb_2()
        .border_t_1()
        .border_color(rgb(LINE))
        .child(title.min_h(px(40.)))
        .child(
            div()
                .whitespace_normal()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(detail),
        )
}

pub(super) fn form_field(theme: &theme::Theme) -> gpui::Div {
    // The single-line editor draws its themed text, cursor and selection on a transparent surface.
    div()
        .flex_1()
        .min_w_0()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(BLUE))
        .bg(theme.colors().editor_background)
        .capture_any_mouse_down(request_keyboard)
}

pub(super) fn remote_title(remote: &Remote) -> String {
    match leaf(remote.root.trim_end_matches('/')) {
        "" | "." => remote.label.clone(),
        folder => format!("{folder} · {}", remote.label),
    }
}

pub(super) fn remote_detail(remote: &Remote) -> String {
    format!("{}@{}\n{}", remote.user, remote.endpoint(), remote.root)
}

pub(super) fn close_prompt(path: &str) -> String {
    format!("Fermer {path} ?")
}

fn file_icon(name: &str) -> gpui::Svg {
    match languages::suffix(name) {
        "rs" => icon("file_rust", ORANGE),
        "toml" => icon("file_toml", 0xd98b94),
        "md" => icon("file_markdown", BLUE),
        _ if matches!(
            preview::embedded::Kind::for_path(name),
            Some(preview::embedded::Kind::Grid(_))
        ) =>
        {
            icon("table", BLUE)
        }
        _ if preview::embedded::Kind::for_path(name) == Some(preview::embedded::Kind::Svg)
            || picture::supported(name) =>
        {
            icon("image", BLUE)
        }
        _ if matches!(
            languages::name(name),
            "JavaScript" | "TypeScript" | "TSX" | "JSON" | "Python" | "YAML"
        ) =>
        {
            icon("file_code", 0xe5c07b)
        }
        _ => icon("file_code", BLUE),
    }
}
type Cx<'a> = Context<'a, Workspace>;
fn button(
    cx: &Cx,
    id: impl Into<gpui::ElementId>,
    glyph: &str,
    title: &'static str,
    tint: u32,
    action: impl Fn(&mut Workspace, &mut Window, &mut Cx) + 'static,
) -> gpui::Stateful<gpui::Div> {
    row()
        .id(id)
        .h(px(40.))
        .min_w(px(40.))
        .px_2()
        .justify_center()
        .gap_1()
        .flex_none()
        .rounded_md()
        .hover(|style| style.bg(rgb(0x414753)))
        .active(|style| style.bg(rgb(SELECT)))
        .text_color(rgb(tint))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
        .when(!glyph.is_empty(), |element| {
            element.child(icon(glyph, tint))
        })
        .when(!title.is_empty(), |element| element.child(title))
}
impl Workspace {
    fn tabs_in_panes(&self) -> bool {
        self.split.as_ref().is_some_and(|s| {
            s.axis().is_some()
                && self.tabs.len()
                    <= if s.other_index(self) == Some(self.active) {
                        1
                    } else {
                        2
                    }
        })
    }

    fn mode_button(&self, mode: &'static str, cx: &Cx) -> gpui::Stateful<gpui::Div> {
        let normal = mode == "NORMAL";
        let name = if self.settings.editing_mode == modal::EditingMode::Helix {
            "HELIX"
        } else {
            "VIM"
        };
        button(cx, "editing-mode", "", "", TEXT, move |w, window, cx| {
            w.modal_key(if normal { "i" } else { "escape" }, window, cx)
        })
        .w(px(78.))
        .bg(rgb(SELECT))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(div().text_size(px(9.)).text_color(rgb(BLUE)).child(name))
                .child(div().text_size(px(11.)).child(mode)),
        )
    }
    pub(super) fn header_title(&self, tabs_hidden: bool, file_visible: bool) -> String {
        if tabs_hidden
            && (file_visible || matches!(self.form, Some(Form::Find)))
            && let Some(tab) = self.tabs.get(self.active)
        {
            let filename = tab.tab_title();
            return if tab.dirty {
                format!("● {filename}")
            } else {
                filename.to_owned()
            };
        }
        if self.continuing_thread(){return "Reprendre avec un résumé".into()}
        if let Some(form) = &self.form {
            return match form {
                Form::Commit => "Commit Git".into(),
                Form::Merge(_) => "Commit de fusion".into(),
                Form::CloneUrl => "Cloner un dépôt".into(),
                Form::CloneName(_) => "Dossier de destination".into(),
                Form::CloneConfirm(..) => "Cloner sur mon iPhone".into(),
                Form::RemoteName => "Ajouter un distant".into(),
                Form::RemoteUrl(name) => format!("Adresse de {name}"),
                Form::GitTransfer(mode, ..) => match mode {
                    SyncMode::Push => "Publier le commit",
                    SyncMode::Pull => "Intégrer les commits",
                    _ => "Récupérer les références",
                }
                .into(),
                Form::Stash(kind) => format!("Stash · {}",stash_view::title(*kind)),
                Form::StashFilter => "Filtrer les stashs".into(),
                Form::GitFilter => "Chercher un commit".into(),
                Form::TrackBranch(remote, _) => format!("Suivre {remote}"),
                Form::RenameBranch(..) => "Renommer la branche".into(),
                Form::BranchFilter => "Filtrer les branches".into(),
                Form::Branch => "Nouvelle branche".into(),
                Form::ThreadFilter(_) => "Chercher dans les conversations".into(),
                Form::Bookmark(p) => if p.clear{"Effacer tous les signets ?".into()}else{"Nom du signet".into()},
                Form::ThreadName(..) => "Renommer la conversation".into(),
                Form::Trash(..) | Form::TrashList(_) => "Corbeille".into(),
                Form::ThreadImport(_) => "Importer un fil Zed ?".into(),
                Form::ThreadDelete(..) => "Supprimer la conversation ?".into(),
                Form::Provider => "Serveur de l’agent".into(),
                Form::Model => "Modèle".into(),
                Form::AgentProfile(_, duplicate) => {
                    if *duplicate {
                        "Nouveau profil".into()
                    } else {
                        "Renommer le profil".into()
                    }
                }
                Form::Follow(c) if c.message.is_some() => "Modifier le message".into(),
                Form::Follow(c) if c.edit => "Modification à suivre".into(),
                Form::Follow(_) => "Question à suivre".into(),
                Form::Prompt(true) => "Proposer une modification".into(),
                Form::Prompt(false) => "Interroger l’agent".into(),
                Form::Download(_) => "Télécharger sur l’iPhone".into(),
                Form::RenameEntry(s) => {
                    if s.folder {
                        "Renommer le dossier".into()
                    } else {
                        "Renommer le fichier".into()
                    }
                }
                Form::Rename => "Renommer le symbole".into(),
                Form::Symbols => {
                    if self.browsing_marks() { "Signets du projet".into() } else if let Some(lookup) = self.symbols.as_ref().and_then(|s| s.lookup.as_ref()) {
                        lookup.method.caption().into()
                    } else if self.symbols.as_ref().is_some_and(|s| s.project) {
                        "Symboles du projet".into()
                    } else {
                        "Plan du fichier".into()
                    }
                }
                Form::Recents => "Projets récents".into(),
                Form::SwitchTabs => self.tab_picker_title().into(),
                Form::QuickOpen => "Ouverture rapide".into(),
                Form::AddToolchain => "Ajouter un environnement Python".into(),
                Form::GoToLine => "Aller à la ligne".into(),
                Form::ActionFilter => self.palette.selector.map_or("Actions", |s| s.title()).into(),
                Form::Address | Form::Trust(..) => "Serveur SSH".into(),
                Form::Extensions => "Rechercher une extension".into(),
                Form::ExtensionVersion => "Filtrer les versions".into(),
                Form::Project => "Nouveau projet".into(),
                Form::File => "Nouveau fichier".into(),
                Form::Folder => "Nouveau dossier".into(),
                Form::Copy | Form::Draft(..) => "Enregistrer sous…".into(),
                Form::ProjectReplace => "Remplacer par…".into(),
                Form::ProjectFind(action) if action.replace_enabled => {
                    "Chercher et remplacer".into()
                }
                Form::ProjectFind(_) if !self.project_find.query.directory.is_empty() => {
                    format!("Chercher dans {}", self.project_find.query.directory)
                }
                Form::ProjectFind(_) => "Recherche globale".into(),
                Form::ProjectFilter => "Inclure ou exclure des chemins".into(),
                Form::Find
                    if self
                        .tabs
                        .get(self.active)
                        .is_some_and(|tab| tab.find.scoped) =>
                {
                    "Dans la sélection".into()
                }
                Form::Find => "Chercher".into(),
                Form::Ex => "Commande Vim".into(),
                Form::ModalFind => self
                    .tabs
                    .get(self.active)
                    .map(|t| format!("Chercher dans {}", leaf(&t.path)))
                    .unwrap_or_else(|| "Chercher".into()),
                Form::Close(..) => self
                    .tabs
                    .get(self.active)
                    .map(|tab| tab.tab_title().to_owned())
                    .unwrap_or_else(|| "Chercher".into()),
            };
        }
        match &self.project {
            Some(Project::Server(remote)) => remote_title(remote),
            Some(Project::Local(local)) => local.name.clone(),
            None => "Zed".into(),
        }
    }
    pub(super) fn wide(window: &Window) -> bool {
        window.viewport_size().width
            - window.insets().safe_area.left
            - window.insets().safe_area.right
            >= px(650.)
    }
    pub(super) fn wide_layout(&self, window: &Window) -> bool {
        #[cfg(target_env = "sim")]
        if self.touch_test {
            return false;
        }
        Self::wide(window)
    }

    fn file_visible(&self, window: &Window) -> bool {
        self.form.is_none()
            && self.picture.is_none()
            && self.snippet_sheet.is_none()
            && self.split_review(self.wide_layout(window)).is_none()
            && self.tabs.get(self.active).is_some()
            && (self.wide_layout(window) || !self.compact_panel)
    }

    pub(super) fn accepts_editor_commands(&self, window: &Window, cx: &App) -> bool {
        self.file_visible(window)
            && !self.menu_open
            && !self.file_menu_open
            && self.tabs[self.active]
                .editor
                .focus_handle(cx)
                .is_focused(window)
    }

    fn copy_key(&mut self, cx: &mut Cx) {
        if self.busy {
            return;
        }
        if let Err(error) = self.profiles.require_key_ready() {
            self.message(error.to_string(), true, cx);
            return;
        }
        self.busy = true;
        self.message("Lecture de la clé publique…", false, cx);
        let job = cx.background_spawn(async { ssh::public_key() });
        cx.spawn(async move |workspace, cx| {
            let result = job.await;
            if let Err(error) = workspace.update(cx, |workspace, cx| {
                workspace.busy = false;
                match result {
                    Ok(key) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(key));
                        workspace.message("Clé publique copiée", false, cx);
                    }
                    Err(error) => workspace.message(format!("SSH · {error:#}"), true, cx),
                }
            }) {
                eprintln!("SSH: {error}");
            }
        })
        .detach();
    }
    fn panel_width(&self) -> gpui::Pixels {
        px(
            if matches!(
                self.form,
                Some(Form::Recents | Form::SwitchTabs | Form::QuickOpen | Form::Symbols | Form::Rename)
            ) || matches!(
                self.panel,
                Panel::Environments
                    | Panel::Repl
                    | Panel::Debug
                    | Panel::Tasks
                    | Panel::Git
                    | Panel::Agent
                    | Panel::Search
                    | Panel::Outline
            ) {
                300.
            } else if self.panel == Panel::Extensions {
                270.
            } else {
                214.
            },
        )
    }

    pub(super) fn action_rows(&self, cx: &App) -> Vec<(&'static str, PanelAction)> {
        let filtering = matches!(self.form, Some(Form::ActionFilter));
        let query = if filtering {
            action_key(&self.input.read(cx).text(cx))
        } else {
            String::new()
        };
        if filtering && let Some(selector) = self.palette.selector {
            return selector.rows(self, &query);
        }
        let mut rows = Vec::new();
        let mut heading = None;
        let mut fallback = Vec::new();
        let available = self.palette_actions();
        let read_only = self
            .tabs
            .get(self.active)
            .is_some_and(|tab| tab.editor.read(cx).read_only(cx));
        let mut push = |caption: &'static str, action: PanelAction| {
            if action == PanelAction::Heading {
                heading = Some(caption);
                return;
            }
            if let PanelAction::Editor(name) = action
                && (read_only && palette::needs_write(name)
                    || available.is_some_and(|actions| !actions.contains_key(name)))
            {
                return;
            }
            if !query.is_empty() {
                let key = action_key(caption);
                let identifier = action.identifier().to_lowercase();
                if !query
                    .split_whitespace()
                    .all(|word| key.contains(word) || identifier.contains(word))
                {
                    if rows.is_empty() {
                        fallback.push((caption, action, key, identifier));
                    }
                    return;
                }
            }
            if let Some(title) = heading.take() {
                rows.push((title, PanelAction::Heading));
            }
            rows.push((caption, action));
        };
        if filtering {
            push("Fichier", PanelAction::Heading);
            for (name, title, _) in tree_navigation::commands(self) {
                push(title, PanelAction::File(name));
            }
            if matches!(self.project,Some(Project::Server(_))) && self.selected_entry_index().is_some(){
                push("Télécharger sur l’iPhone…",PanelAction::File(download::COMMAND));
            }
            if !read_only {
                push("Enregistrer", PanelAction::File("save"));
                push("Enregistrer sans formater", PanelAction::File("save-plain"));
            }
            for (name, _, caption) in self.file_commands(false, false, cx) {
                if !read_only
                    || name.starts_with("md-")
                    || name.starts_with("svg-")
                    || name.starts_with("grid-")
                    || name.contains("::")
                    || name == "axis"
                    || Method::from_command(name).is_some()
                    || matches!(
                        name,
                        "copy-as"
                            | "save-all"
                            | "git-history"
                            | "file-diff"
                            | "stage-file"
                            | "unstage-file"
                            | "blame"
                            | "inline-blame"
                            | "blame-info"
                            | "blame-commit"
                            | "blame-refresh"
                            | "snippets"
                            | "check"
                            | "tasks"
                            | "repl"
                            | "debug"
                            | "notebook"
                            | "toolchain"
                            | "go-line"
                            | "outline"
                            | "project-symbols"
                            | "back"
                            | "forward"
                    )
                {
                    push(caption, PanelAction::File(name));
                }
            }
            if self.navigation_server().is_some() {
                push(
                    "Afficher ou masquer les diagnostics en ligne",
                    PanelAction::Editor("ToggleInlineDiagnostics"),
                );
            }
            push("Chercher dans le fichier", PanelAction::File("find"));
            if self.project.is_some() {
                push("Ouvrir rapidement", PanelAction::File("quick-open"));
                push(
                    "Remplacer dans le projet",
                    PanelAction::File("replace-project"),
                );
                push("Nouveau fichier", PanelAction::File("new"));
                push("Nouveau dossier", PanelAction::File("folder"));
            }
            push("Espace de travail", PanelAction::Heading);
            push("Projets", PanelAction::Navigate(Panel::Projects));
            push("Projets récents", PanelAction::File("recents"));
            push("Cloner un dépôt", PanelAction::File("clone"));
            if self.project.is_some() {
                push("Fichiers", PanelAction::Navigate(Panel::Files));
                if !self.tabs.is_empty() {
                    for (key,title,_) in outline_panel::COMMANDS {
                        push(title, PanelAction::File(key));
                    }
                }
                push(
                    "Chercher dans le projet",
                    PanelAction::Navigate(Panel::Search),
                );
                if self.jobs.last.is_some() {
                    push("Relancer la dernière tâche", PanelAction::File("rerun"));
                }
                push("Git", PanelAction::Navigate(Panel::Git));
                if self.git_supported() {
                    if self.git_report.as_ref().is_none_or(|report| !report.initialized) {
                        push("Initialiser Git", PanelAction::File("git::Init"));
                    }
                    push("Changer de branche", PanelAction::File("branches"));
                    push("Renommer la branche", PanelAction::File("rename-branch"));
                    push(
                        "Copier le nom de la branche",
                        PanelAction::File("copy-branch"),
                    );
                    push(
                        "Récupérer les branches distantes",
                        PanelAction::File("fetch"),
                    );
                    push("Intégrer les commits distants", PanelAction::File("pull"));
                    push("Publier la branche", PanelAction::File("push"));
                    push("Ajouter un distant Git", PanelAction::File("add-remote"));
                    push("Historique du dépôt", PanelAction::File("git-log"));
                    push("Git · Modifications non validées", PanelAction::File("git_panel::ShowUncommittedChanges"));
                    push("Git · Changements de la branche", PanelAction::File("git_panel::ShowBranchChanges"));
                    push("Ouvrir les fichiers modifiés", PanelAction::File("git::OpenModifiedFiles"));
                    for &(command,label) in stash_view::ACTIONS { push(label,PanelAction::File(command)); }
                    for &(command, label) in comparison_view::ACTIONS {
                        push(label, PanelAction::File(command));
                    }
                    push("Tout indexer", PanelAction::File("stage-all"));
                    push("Tout retirer de l’index", PanelAction::File("unstage-all"));
                }
            }
            push("Agent", PanelAction::Navigate(Panel::Agent));
            push("Conversations", PanelAction::Heading);
            if let Some(t) = self.tabs.get(self.active).map(|tab| &tab.thread) {
                push("Agent · Ajouter la sélection au fil",PanelAction::File("agent::AddSelectionToThread"));
                push("Agent · Choisir le contexte",PanelAction::File("agent::OpenAddContextMenu"));
                if t.pending.is_some() || t.queue.first().is_some() {
                    push("Agent · Ajouter une question à la file",PanelAction::File("queue-add"));
                    if self.profile_policy(true).is_ok() {
                        push("Agent · Ajouter une modification à la file",PanelAction::File("queue-edit-file"));
                    }
                }
                if let Some(entry)=t.queue.first(){
                    for &(key,title) in agent_queue::ACTIONS{
                        if entry.edit && key=="agent::ToggleSteerFirstQueuedMessage" {continue;}
                        push(title,PanelAction::File(key));
                    }
                }
                if t.can_continue(){
                    push("Agent · Continuer avec un résumé",PanelAction::File("thread-summary"));
                }
                if t.can_read() {
                    push("Agent · Ouvrir le fil en Markdown", PanelAction::File("thread-markdown"));
                    for &(key, title) in thread_search::COMMANDS {
                        if key.starts_with("agent::ScrollOutput")
                            || key == "agent::ToggleSearch"
                            || t.output.as_ref().is_some_and(|o| o.searching)
                        {
                            push(title, PanelAction::File(key));
                        }
                    }
                }
                if t.proposal.is_some() || t.deferred() {
                    push(
                        "Examiner les modifications de l’agent",
                        PanelAction::File("agent::OpenAgentDiff"),
                    );
                }
                for (name, label, decision) in agent::REVIEWS {
                    if t.review_target(decision).is_some() {
                        push(label, PanelAction::File(name));
                    }
                }
            }
            push(
                "Choisir le profil de l’agent",
                PanelAction::File("agent-select-profile"),
            );
            push(
                "Gérer les profils de l’agent",
                PanelAction::File("agent-manage-profiles"),
            );
            push("Menu de création de fil",PanelAction::File("thread-new-menu"));
            push("Nouvelle conversation", PanelAction::File("thread-new"));
            push(
                "Historique des conversations",
                PanelAction::File("thread-history"),
            );
            push(
                "Rechercher une conversation",
                PanelAction::File("thread-filter"),
            );
            push("Renommer la conversation", PanelAction::File("thread-name"));
            push(
                "Archiver ou restaurer la conversation",
                PanelAction::File("thread-archive"),
            );
            push("Options de conversation", PanelAction::File("thread-options"));
            for (key, title, _) in agent_thinking::COMMANDS {
                push(title, PanelAction::File(key));
            }
            push("Profil suivant", PanelAction::File("agent-cycle-profile"));
            push("Importer un fil Zed…", PanelAction::File("thread-import"));
            push("Copier le fil pour Zed", PanelAction::File("thread-copy"));
            push("Copier la conversation en JSON", PanelAction::File("thread-json"));
            push(
                "Supprimer la conversation…",
                PanelAction::File("thread-delete"),
            );
            push(
                "Conversation temporaire",
                PanelAction::File("thread-private"),
            );
            push("Outils", PanelAction::Heading);
            push("Extensions", PanelAction::Navigate(Panel::Extensions));
            push("Recharger les extensions", PanelAction::File("zed::ReloadExtensions"));
            push("Copier les extensions installées", PanelAction::File("zed::CopyInstalledExtensionsIntoClipboard"));
            push("Vérifier les mises à jour des extensions", PanelAction::File("extension-updates"));
            push("Serveurs SSH", PanelAction::Navigate(Panel::Servers));
        }
        for &(caption, name) in COMMANDS {
            push(
                caption,
                if name.is_empty() {
                    PanelAction::Heading
                } else {
                    PanelAction::Editor(name)
                },
            );
        }
        if let Some(available) = available {
            for &(group, actions) in palette::GROUPS {
                if !actions.iter().any(|(_, name)| {
                    available.contains_key(name) && (!read_only || !palette::needs_write(name))
                }) {
                    continue;
                }
                if query.is_empty() {
                    push(group, PanelAction::Section(group));
                    if self.palette.expanded != Some(group) {
                        continue;
                    }
                } else {
                    push(group, PanelAction::Heading);
                }
                for &(caption, name) in actions {
                    push(caption, PanelAction::Editor(name));
                }
            }
        }
        // Preserve exact word matches in either order. For abbreviations use
        // the desktop matcher and keep the higher-ranked alias of each command.
        if rows.is_empty() && !fallback.is_empty() && query.len() <= 256 {
            let candidates: Vec<_> = fallback
                .iter()
                .enumerate()
                .flat_map(|(id, (_, _, caption, identifier))| {
                    [caption, identifier]
                        .map(|text| fuzzy_nucleo::StringMatchCandidate::new(id, text.clone()))
                })
                .collect();
            let results = fuzzy_nucleo::match_strings(&candidates, &query, Default::default());
            let mut shown = vec![false; fallback.len()];
            for found in results {
                let index = found.candidate_id;
                if !std::mem::replace(&mut shown[index], true) {
                    let (caption, action, ..) = fallback[index];
                    rows.push((caption, action));
                }
            }
        }
        rows
    }

    fn entry_history_controls(&self, mut line: gpui::Div, cx: &Cx) -> gpui::Div {
        use entry_rename::Direction::*;
        for (id, direction) in [("entry-undo", Undo), ("entry-redo", Redo)] {
            if let Some(title) = self.entry_history.label(direction) {
                line = line.child(
                    row()
                        .id(id)
                        .h(px(44.))
                        .px_3()
                        .bg(rgb(TITLE))
                        .text_color(rgb(BLUE))
                        .child(label(title))
                        .on_click(cx.listener(move |w, _, window, cx| {
                            w.replay_entry(direction, window, cx)
                        })),
                );
            }
        }
        line
    }
    fn panel_view(&self, wide: bool, window: &Window, cx: &Cx) -> gpui::Div {
        let mut header = row()
            .h(px(43.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(LINE))
            .pl_3()
            .pr_1()
            .gap_1();
        let mut list = div()
            .id(if self.panel==Panel::Extensions {if self.market.management{"extension-menu"}else{"extension-list"}}else{"items"})
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        let panel = div()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .when(wide, |element| element.w(self.panel_width()).flex_none())
            .when(!wide, |element| element.flex_1().min_w_0());
        if let Some(state) = &self.rename {
            return self.rename_panel(panel, header, state, cx);
        }
        if let Some(state) = &self.symbols {
            return self.symbols_panel(panel, header, state, cx);
        }
        if matches!(self.form, Some(Form::Recents)) {
            return self.recents_panel(panel, header, cx);
        }
        if matches!(self.form, Some(Form::SwitchTabs)) {
            return self.tabs_panel(panel, header, cx);
        }
        if matches!(self.form, Some(Form::QuickOpen)) {
            return self.finder_panel(panel, header, cx);
        }
        match self.panel {
            Panel::Environments => return self.environment_panel(panel, header, cx),
            Panel::Repl => return self.repl_panel(panel, header, cx),
            Panel::Debug => return self.debug_panel(panel, header, cx),
            Panel::Tasks => return self.task_panel(panel, header, cx),
            Panel::Search => return self.project_find_panel(panel, header, cx),
            Panel::Outline => return self.outline_panel(panel,header,self.outline.editing(window,cx),cx),
            Panel::Git => return self.git_panel(wide, panel, header, cx),
            Panel::Agent => return self.agent_panel(panel, header, cx),
            Panel::Extensions => {
                if self.market.versions.is_some(){return self.version_panel(panel,header,cx);}
                header = header.child(label("Extensions")).child(button(
                    cx,
                    "catalog-search",
                    "magnifying_glass",
                    "",
                    BLUE,
                    |workspace, window, cx| {workspace.market.management=false;workspace.present(Form::Extensions, window, cx)},
                ));
                header=header.child(button(cx,"manage-extensions","ellipsis","",if self.market.management{BLUE}else{TEXT},|w,_,cx|{
                    w.market.management=!w.market.management;
                    cx.notify();
                }));
                #[cfg(target_env="sim")]
                {header=smoke::market_update_smoke::locate(header,"menu");}
                list = self.extension_list(list, cx);
            }
            Panel::Actions => {
                header = header.h(px(44.));
                if self.palette.selector.is_some_and(document_selectors::Selector::is_ending)
                    && let Some(tab) = self.tabs.get(self.active)
                {
                    header = header.track_focus(&self.ending_focus).child(label(tab.tab_title().to_owned()));
                } else if matches!(self.form, Some(Form::ActionFilter)) {
                    use theme::ActiveTheme;
                    header = header
                        .pl_1()
                        .child(form_field(cx.theme()).child(self.input.clone()))
                        .child(
                            button(
                                cx,
                                "actions-keyboard",
                                "keyboard",
                                "",
                                MUTED,
                                |_, window, _| window.dismiss_virtual_keyboard(),
                            )
                            .size(px(44.)),
                        );
                } else {
                    header = header.child(label("Actions")).child(
                        button(
                            cx,
                            "filter-actions",
                            "magnifying_glass",
                            "",
                            BLUE,
                            |workspace, window, cx| {
                                workspace.present(Form::ActionFilter, window, cx)
                            },
                        )
                        .size(px(44.)),
                    );
                }
                #[cfg(target_env = "sim")]
                if self.touch_test {
                    header = workspace_smoke::tap_filter(header);
                }
                list = list.track_scroll(&self.action_scroll);
                let owner = self.tabs.get(self.active).map(|tab| tab.editor.entity_id());
                let actions = self.action_rows(cx);
                if actions.is_empty() {
                    list = list.child(div().p_3().text_color(rgb(MUTED)).child("Aucune action"));
                }
                let highlighted = self.highlighted(&actions, cx);
                for (caption, action) in actions {
                    if action == PanelAction::Heading {
                        list = list.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(caption),
                        );
                    } else {
                        let command =
                            row()
                                .gap_2()
                                .when(matches!(action, PanelAction::Section(_)), |row| {
                                    row.child(icon(
                                        if self.palette.expanded == Some(caption) {
                                            "chevron_down"
                                        } else {
                                            "chevron_right"
                                        },
                                        BLUE,
                                    ))
                                    .text_color(rgb(BLUE))
                                });
                        #[cfg(target_env = "sim")]
                        let command = if let PanelAction::Choice(choice) = action {
                            workspace_smoke::selector_smoke::locate(command, choice)
                        } else if self.touch_test
                            && matches!(self.form, Some(Form::ActionFilter))
                            && self.input.read(cx).text(cx) == "tout selec"
                            && action == PanelAction::Editor("SelectAll")
                        {
                            workspace_smoke::tap_command(command)
                        } else {
                            command
                        };
                        list = list.child(
                            command
                                .id(caption)
                                .when(highlighted == Some(action), |item| item.bg(rgb(SELECT)))
                                .px_3()
                                .min_h(px(44.))
                                .hover(|element| element.bg(rgb(SELECT)))
                                .active(|element| element.bg(rgb(SELECT)))
                                .child(div().flex_1().min_w_0().whitespace_normal().child(caption))
                                    .when(matches!(action, PanelAction::Choice(choice)
                                    if self.palette.selector.is_some_and(|selector|
                                        self.tabs.get(self.active).is_some_and(|tab| selector.checked(tab, choice)))),
                                    |row| row.child(icon("check", BLUE)))
                                .when_some(action.shortcut(), |row, key| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(rgb(MUTED))
                                            .child(key),
                                    )
                                })
                                .on_click(cx.listener(move |workspace, _, window, cx| {
                                    if owner.is_some()
                                        && owner
                                            == workspace
                                                .tabs
                                                .get(workspace.active)
                                                .map(|tab| tab.editor.entity_id())
                                    {
                                        workspace.command(action, window, cx);
                                    }
                                })),
                        );
                    }
                }
            }
            Panel::Projects => {
                header = header.child(label("Sur mon iPhone"));
                list = list.child(
                    button(
                        cx,
                        "open-recent",
                        "clock",
                        "Projets récents",
                        BLUE,
                        |w, window, cx| w.open_recents(&Default::default(), window, cx),
                    )
                    .h(px(44.)),
                );
                if self.cloning.is_none() {
                    let clone = div().child(
                        button(
                            cx,
                            "clone-project",
                            "cloud_download",
                            "Cloner",
                            BLUE,
                            |w, window, cx| w.begin_clone(window, cx),
                        )
                        .h(px(44.)),
                    );
                    #[cfg(target_env = "sim")]
                    let clone = workspace_smoke::locate_clone(clone);
                    header = header.child(clone);
                }
                if !self.previous_drafts.is_empty() {
                    list = list.child(catalogue_row(
                        div().child(button(
                            cx,
                            "recover",
                            "history_rerun",
                            "Récupérer les brouillons",
                            BLUE,
                            |workspace, window, cx| workspace.recover_drafts(window, cx),
                        )),
                        format!("{} brouillon(s), y compris SSH. Crée des copies dans un nouveau projet sur cet iPhone.", self.previous_drafts.len()),
                    ));
                }
                for (index, name) in self.locals.iter().cloned().enumerate() {
                    let selected =
                        matches!(&self.project, Some(Project::Local(local)) if local.name == name);
                    list = list.child(
                        row()
                            .id(("project", index))
                            .px_3()
                            .h(px(42.))
                            .gap_2()
                            .when(selected, |element| element.bg(rgb(SELECT)))
                            .child(icon("folder", BLUE))
                            .child(label(name.clone()))
                            .child(icon("chevron_right", MUTED))
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                workspace.open_local(&name, window, cx)
                            })),
                    );
                }
                list = list.child(button(
                    cx,
                    "new-project",
                    "plus",
                    "Nouveau projet",
                    BLUE,
                    |workspace, window, cx| workspace.present(Form::Project, window, cx),
                ));
            }
            Panel::Servers => {
                header = header.child(label("Serveurs SSH"));
                for (index, (remote, local)) in self.profiles.rows.iter().cloned().enumerate() {
                    let selected = matches!(&self.project, Some(Project::Server(active)) if active.same_profile(&remote));
                    let detail = remote_detail(&remote);
                    let saved = remote.clone();
                    let resume = remote.clone();
                    let item = row()
                        .id(("remote", index))
                        .flex_1()
                        .min_w_0()
                        .min_h(px(57.))
                        .py_2()
                        .gap_2()
                        .child(icon("server", if selected { GREEN } else { MUTED }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(div().truncate().child(remote_title(&remote)))
                                .child(
                                    div()
                                        .whitespace_normal()
                                        .text_size(px(11.))
                                        .text_color(rgb(MUTED))
                                        .child(detail),
                                ),
                        )
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            workspace.open_project(Project::Server(remote.clone()), window, cx)
                        }));
                    list = list.child(
                        row()
                            .pl_3()
                            .pr_1()
                            .when(selected, |element| element.bg(rgb(SELECT)))
                            .child(item)
                            .when(local, |element| {
                                element.child(button(
                                    cx,
                                    ("forget", index),
                                    "close",
                                    "",
                                    MUTED,
                                    move |workspace, window, cx| {
                                        workspace.forget_profile(&saved, window, cx)
                                    },
                                ))
                            }),
                    );
                    if (!selected || self.tabs.is_empty())
                        && let Some(state) = self.settings.remote_session(&resume)
                    {
                        let count = state.paths.len();
                        let hint = if count == 1 {
                            "1 onglet".to_owned()
                        } else {
                            format!("{count} onglets")
                        };
                        let action = row()
                            .id(("ssh-resume", index))
                            .h(px(44.))
                            .flex_none()
                            .px_3()
                            .gap_2()
                            .rounded_md()
                            .text_color(rgb(BLUE))
                            .hover(|style| style.bg(rgb(SELECT)))
                            .active(|style| style.bg(rgb(SELECT)))
                            .child(icon("clock", BLUE))
                            .child(format!("Reprendre · {hint}"))
                            .child(
                                label(leaf(&state.layout.active).to_owned())
                                    .text_color(rgb(MUTED))
                                    .text_size(px(12.)),
                            )
                            .child(icon("arrow_right", BLUE))
                            .on_click(cx.listener(move |w, _, window, cx| {
                                w.resume_remote(resume.clone(), window, cx)
                            }));
                        let frame = div();
                        #[cfg(target_env = "sim")]
                        let frame = if index == 0 {
                            workspace_smoke::locate_resume(frame)
                        } else {
                            frame
                        };
                        list = list.child(frame.child(action));
                    }
                }
                list = list
                    .child(button(
                        cx,
                        "new-address",
                        "plus",
                        "Ajouter un serveur",
                        BLUE,
                        |workspace, window, cx| workspace.present(Form::Address, window, cx),
                    ))
                    .child(button(
                        cx,
                        "copy-key",
                        "copy",
                        "Copier la clé publique",
                        TEXT,
                        |workspace, _, cx| workspace.copy_key(cx),
                    ));
            }
            Panel::Files => {
                list = tree_navigation::bind(entry_open::bind(list, cx), self, cx)
                    .when(matches!(self.project, Some(Project::Server(_))),|list|
                        list.on_action(cx.listener(|w, _: &entry_rename::DownloadFromRemote, window, cx| {
                            w.begin_download(window,cx)
                        })))
                    .track_scroll(&self.file_scroll)
                    .track_focus(&self.tree_focus)
                    .key_context(if self.settings.editing_mode == modal::EditingMode::Vim {
                        "ProjectPanel not_editing"
                    } else { "ProjectPanel" })
                    .on_action(
                        cx.listener(|w, _: &entry_rename::SelectParent, window, cx| {
                            w.browse_directory(true, window, cx)
                        }),
                    )
                    .on_action(cx.listener(
                        |w, _: &entry_rename::ExpandSelectedEntry, window, cx| {
                            w.browse_directory(false, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |w, _: &entry_rename::CollapseSelectedEntry, window, cx| {
                            w.browse_directory(true, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |w, _: &entry_rename::SelectNextDirectory, window, cx| {
                            w.step_directory(false, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |w, _: &entry_rename::SelectPrevDirectory, window, cx| {
                            w.step_directory(true, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |w, _: &entry_rename::NewSearchInDirectory, window, cx| {
                            w.search_selected_directory(window, cx)
                        },
                    ))
                    .on_action(cx.listener(|w, _: &entry_rename::Duplicate, window, cx| {
                        w.inspect_entry(entry_rename::Intent::Duplicate, window, cx)
                    }))
                    .on_action(cx.listener(
                        |w, _: &zed_actions::workspace::CopyPath, window, cx| {
                            w.copy_project_path(true, false, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |w, _: &zed_actions::workspace::CopyRelativePath, window, cx| {
                            w.copy_project_path(true, true, window, cx)
                        },
                    ))
                    .on_action(cx.listener(|w, _: &entry_rename::Copy, window, cx| {
                        w.inspect_entry(entry_rename::Intent::Copy, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::Cut, window, cx| {
                        w.inspect_entry(entry_rename::Intent::Cut, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::Paste, window, cx| {
                        w.paste_entry(true, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::Trash, window, cx| {
                        w.inspect_entry(entry_rename::Intent::Trash, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::Undo, window, cx| {
                        w.replay_entry(entry_rename::Direction::Undo, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::Redo, window, cx| {
                        w.replay_entry(entry_rename::Direction::Redo, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::NewFile, window, cx| {
                        w.present(Form::File, window, cx)
                    }))
                    .on_action(
                        cx.listener(|w, _: &entry_rename::NewDirectory, window, cx| {
                            w.present(Form::Folder, window, cx)
                        }),
                    )
                    .on_action(cx.listener(|w, _: &entry_rename::Open, window, cx| {
                        w.tree_key("open", window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &entry_rename::Rename, window, cx| {
                        w.inspect_entry(entry_rename::Intent::Rename, window, cx)
                    }))
                    .on_action(
                        cx.listener(|w, _: &entry_rename::OpenContextMenu, window, cx| {
                            if let Some(i) = w.tree_index() {
                                w.select_entry(i, true, window, cx)
                            }
                        }),
                    )
                    .on_key_down(cx.listener(|w, e: &gpui::KeyDownEvent, window, cx| {
                        let key = e.keystroke.key.as_str();
                        if e.keystroke.modifiers == gpui::Modifiers::default()
                            && matches!(key, "up" | "down" | "escape")
                        {
                            cx.stop_propagation();
                            w.tree_key(key, window, cx);
                        }
                    }));
                // The wide layout already labels Files in the rail or top bar.
                // Keep all five controls inside the 214 pt sidebar.
                if wide {
                    header = header.px_1().gap(px(0.)).justify_around();
                }
                if !self.directory.is_empty() {
                    header = header.child(button(
                        cx,
                        "up",
                        "arrow_left",
                        "",
                        TEXT,
                        |workspace, window, cx| workspace.browse_directory(true, window, cx),
                    ));
                }
                if !wide {
                    header = header.child(label(if self.directory.is_empty() {
                        "Fichiers"
                    } else {
                        leaf(&self.directory)
                    }.to_owned()));
                }
                header = header
                    .child(button(
                        cx,
                        "file",
                        "plus",
                        "",
                        BLUE,
                        |workspace, window, cx| workspace.present(Form::File, window, cx),
                    ))
                    .child(button(
                        cx,
                        "folder",
                        "folder_add",
                        "",
                        MUTED,
                        |workspace, window, cx| workspace.present(Form::Folder, window, cx),
                    ));
                if !matches!(&self.project,Some(Project::Server(r)) if !r.is_paired()) {
                    header = header.child(button(
                        cx,
                        "trash-list",
                        "trash",
                        "",
                        MUTED,
                        |w, window, cx| w.list_trash(window, cx),
                    ));
                }
                if self.tree_nav.open && self.git_supported() {
                    header = row().h(px(44.)).flex_none().pl_3()
                        .child(label(if self.tree_nav.pending.is_some() {"Recherche…".to_owned()} else { self.tree_nav.caption.clone().unwrap_or_else(||"Navigation".into()) }))
                        .child(button(cx,"tree-nav-close","close","",TEXT,|w,_,cx|{
                            w.tree_nav=Default::default();
                            w.notice.clear();
                            cx.notify();
                        }).size(px(44.)));
                    list=list.child(row().h(px(44.)).px_3().text_color(rgb(MUTED))
                        .child(icon("folder", MUTED))
                        .gap_2().child(label(if self.directory.is_empty() {"Projet".to_owned()}else{self.directory.clone()})));
                } else if let Some(source) = self.entry_history.clipboard() {
                    let paste = row()
                        .h(px(44.))
                        .bg(rgb(TITLE))
                        .pl_2()
                        .child(
                            button(cx, "paste-here", "", "Coller ici", BLUE, |w, window, cx| {
                                w.paste_entry(false, window, cx)
                            })
                            .h(px(44.)),
                        )
                        .child(label(leaf(&source.path).to_owned()))
                        .child(
                            button(cx, "cancel-cut", "close", "", MUTED, |w, _, cx| {
                                if !w.busy {
                                    w.entry_history.clear_clipboard();
                                    w.notice.clear();
                                    cx.notify();
                                }
                            })
                            .size(px(44.)),
                        );
                    #[cfg(target_env = "sim")]
                    let paste = workspace_smoke::locate_paste(paste);
                    list = list.child(paste);
                } else {
                    list = list.child(
                        row()
                            .justify_around()
                            .child(
                                button(
                                    cx,
                                    "quick-open",
                                    "file",
                                    if wide && self.git_supported() {""} else {"Ouvrir"},
                                    BLUE,
                                    |this, window, cx| {
                                        this.open_finder(&Default::default(), window, cx)
                                    },
                                )
                                .h(px(44.)),
                            )
                            .child(
                                button(
                                    cx,
                                    "project-find",
                                    "folder_search",
                                    if wide && self.git_supported() {""} else {"Chercher"},
                                    BLUE,
                                    |this, window, cx| this.open_project_find(window, cx),
                                )
                                .h(px(44.)),
                            )
                            .when(self.git_supported(),|r|r.child(tree_navigation::toggle(cx)))
                            .when(!self.tabs.is_empty(),|r|r.child(button(cx,"open-outline-panel","list_tree",if wide {""} else {"Plan"},BLUE,|w,win,cx| {
                                w.outline_command(outline_panel::Command::Focus,win,cx)
                            }).h(px(44.)))),
                    );
                }
                if self.tabs.is_empty() && !self.closed.is_empty() {
                    list = list.child(button(
                        cx,
                        "restore-last",
                        "clock",
                        "Rouvrir le dernier onglet",
                        BLUE,
                        |w, window, cx| w.reopen_tab(window, cx),
                    ));
                }
                for (index, entry) in self.entries.iter().enumerate() {
                    let folder = entry.folder;
                    let path = join(&self.directory, &entry.name);
                    let selected = self.tree_selection.as_ref().map_or_else(
                        || self.tabs.get(self.active).is_some_and(|t| t.path == path),
                        |p| p == &path,
                    );
                    let dirty = self.tabs.iter().any(|t| t.dirty && t.path == path);
                    let active = selected && self.tree_menu;
                    let origin = path.clone();
                    let selected_path = path.clone();
                    let moving = self.entry_history.cut().is_some_and(|s| s.path == path);
                    let open = row()
                        .id(("entry", index))
                        .h(px(entry_open::ROW_HEIGHT))
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .pl(px(if folder { 8. } else { 29. }))
                        .when(folder, |r| r.child(icon("chevron_right", MUTED)))
                        .child(if folder {
                            icon("folder", BLUE)
                        } else {
                            file_icon(&entry.name)
                        })
                        .child(label(entry.name.clone()))
                        .when(moving, |e| e.child(icon("scissors", BLUE)))
                        .when(dirty, |e| e.child("•"))
                        .on_click(cx.listener(move |w, _, window, cx| {
                            w.choose(path.clone(), folder, window, cx)
                        }));
                    let controls = row()
                        .h(px(entry_open::ROW_HEIGHT))
                        .when(selected, |r| r.bg(rgb(SELECT)))
                        .child(open)
                        .child(
                            button(
                                cx,
                                ("tree-actions", index),
                                "ellipsis",
                                "",
                                if active { BLUE } else { MUTED },
                                move |w, window, cx| {
                                    if w.entries
                                        .get(index)
                                        .is_some_and(|e| join(&w.directory, &e.name) == origin)
                                    {
                                        w.select_entry(index, true, window, cx);
                                    }
                                },
                            )
                            .size(px(entry_open::ROW_HEIGHT)),
                        );
                    #[cfg(target_env = "sim")]
                    let controls = if index == 0 {
                        workspace_smoke::locate_entry(controls)
                    } else {
                        controls
                    };
                    let mut line = div().child(controls);
                    if active && self.tree_open_menu && !folder {
                        line = line.child(self.tree_open_options(&selected_path, cx));
                    } else if active {
                        let menu = row()
                            .flex_wrap()
                            .pl_2()
                            .pr_1()
                            .bg(rgb(TITLE))
                            .justify_between()
                            .child(
                                button(
                                    cx,
                                    "tree-rename",
                                    "pencil",
                                    "Renommer",
                                    BLUE,
                                    |w, window, cx| {
                                        w.inspect_entry(entry_rename::Intent::Rename, window, cx)
                                    },
                                )
                                .h(px(44.)),
                            )
                            .child(
                                button(
                                    cx,
                                    "tree-duplicate",
                                    "file_multiple",
                                    "Dupliquer",
                                    TEXT,
                                    |w, window, cx| {
                                        w.inspect_entry(
                                            entry_rename::Intent::Duplicate,
                                            window,
                                            cx,
                                        );
                                    },
                                )
                                .h(px(44.)),
                            );
                        #[cfg(target_env = "sim")]
                        let menu = workspace_smoke::locate_rename(menu);
                        line = line.child(menu);
                        if matches!(self.project,Some(Project::Server(_))){
                            let download=row().bg(rgb(TITLE)).px_2().child(
                                button(cx,"tree-download","download","Télécharger sur l’iPhone…",BLUE,
                                    |w,win,cx|w.begin_download(win,cx)).h(px(44.)));
                            #[cfg(target_env="sim")]
                            let download=workspace_smoke::agent_diagnostics_smoke::locate("tree-download",download);
                            line=line.child(download);
                        }
                        let cut = row()
                            .flex_wrap()
                            .justify_between()
                            .bg(rgb(TITLE))
                            .px_2()
                            .child(
                                button(
                                    cx,
                                    "tree-cut",
                                    "scissors",
                                    "Couper",
                                    TEXT,
                                    |w, window, cx| {
                                        w.inspect_entry(entry_rename::Intent::Cut, window, cx)
                                    },
                                )
                                .h(px(44.)),
                            )
                            .child(
                                button(cx, "tree-copy", "copy", "Copier", TEXT, |w, window, cx| {
                                    w.inspect_entry(entry_rename::Intent::Copy, window, cx)
                                })
                                .h(px(44.)),
                            );
                        #[cfg(target_env = "sim")]
                        let cut = workspace_smoke::locate_cut(cut);
                        let paths = row()
                            .flex_wrap()
                            .bg(rgb(TITLE))
                            .px_2()
                            .justify_between()
                            .child(
                                button(
                                    cx,
                                    "tree-path",
                                    "link",
                                    "Chemin relatif",
                                    MUTED,
                                    |w, window, cx| w.copy_project_path(true, true, window, cx),
                                )
                                .h(px(44.)),
                            )
                            .child(
                                button(
                                    cx,
                                    "tree-full-path",
                                    "",
                                    if matches!(self.project, Some(Project::Server(_))) {
                                        "Chemin SFTP"
                                    } else {
                                        "Absolu"
                                    },
                                    MUTED,
                                    |w, window, cx| w.copy_project_path(true, false, window, cx),
                                )
                                .h(px(44.)),
                            );
                        let search = row().bg(rgb(TITLE)).px_2().justify_between().flex_wrap().child(
                            button(
                                cx,
                                "tree-search",
                                "magnifying_glass",
                                "Chercher ici",
                                TEXT,
                                |w, window, cx| w.search_selected_directory(window, cx),
                            )
                            .h(px(44.)),
                        );
                        let search = if !folder && !picture::supported(&selected_path) {
                            let more = row().child(button(cx, "tree-open", "chevron_right", "Ouvrir…", BLUE,
                                move |w,_,cx|{
                                    if w.tree_menu && w.tree_selection.as_ref()==Some(&selected_path) && !w.busy {
                                        w.tree_open_menu=true;
                                        w.file_scroll.scroll_to_top_of_item(w.tree_row(index));
                                        cx.notify();
                                    }
                                }).h(px(44.)));
                            #[cfg(target_env = "sim")]
                            let more = workspace_smoke::agent_diagnostics_smoke::locate("tree-open", more);
                            search.child(more)
                        } else { search };
                        #[cfg(target_env = "sim")]
                        let search = workspace_smoke::locate_directory_search(search);
                        line = line.child(cut).child(paths).child(search);
                        if folder && !moving && self.entry_history.clipboard().is_some() {
                            line = line.child(
                                row().bg(rgb(TITLE)).px_2().child(
                                    button(
                                        cx,
                                        "paste-in",
                                        "",
                                        "Coller dans ce dossier",
                                        BLUE,
                                        |w, window, cx| w.paste_entry(true, window, cx),
                                    )
                                    .h(px(44.)),
                                ),
                            );
                        }
                        if !folder {
                            line = line.child(
                                row().bg(rgb(TITLE)).px_2().child(
                                    button(
                                        cx,
                                        "paste-auto-open",
                                        if self.settings.disable_open_on_paste {
                                            "square_r"
                                        } else {
                                            "check"
                                        },
                                        "Ouvrir après collage",
                                        if self.settings.disable_open_on_paste {
                                            MUTED
                                        } else {
                                            BLUE
                                        },
                                        |w, _, cx| w.toggle_paste_open(cx),
                                    )
                                    .h(px(44.)),
                                ),
                            );
                        }
                        let trash = row().bg(rgb(TITLE)).px_2().child(
                            button(
                                cx,
                                "tree-trash",
                                "trash",
                                "Mettre à la corbeille",
                                0xffb3ae,
                                |w, window, cx| {
                                    w.inspect_entry(entry_rename::Intent::Trash, window, cx)
                                },
                            )
                            .h(px(44.)),
                        );
                        line = line.child(trash);
                        line = self.entry_history_controls(line, cx);
                    }
                    list = list.child(line);
                }
                if self.entries.is_empty() {
                    list = list.child(self.entry_history_controls(div(), cx));
                    list = list.child(button(
                        cx,
                        "empty-add",
                        "plus",
                        "Créer un fichier",
                        BLUE,
                        |workspace, window, cx| workspace.present(Form::File, window, cx),
                    ));
                }
            }
        }
        if matches!(
            self.panel,
            Panel::Files | Panel::Projects | Panel::Extensions | Panel::Servers
        ) && !(self.panel == Panel::Files && self.tree_nav.open) {
            header = header.child(button(
                cx,
                "refresh",
                "refresh_title",
                "",
                MUTED,
                |workspace, window, cx| {
                    match workspace.panel {
                        Panel::Files => {
                            workspace.choose(workspace.directory.clone(), true, window, cx)
                        }
                        Panel::Projects => workspace.refresh_projects(cx),
                        Panel::Extensions => {
                            workspace.market.management=false;
                            workspace.refresh_extensions(workspace.market.query.clone(), cx)
                        }
                        Panel::Servers => workspace.refresh_profiles(cx),
                        Panel::Environments
                        | Panel::Repl
                        | Panel::Debug
                        | Panel::Tasks
                        | Panel::Actions
                        | Panel::Git
                        | Panel::Agent
                        | Panel::Outline
                        | Panel::Search => {}
                    }
                    cx.notify();
                },
            ));
        }
        panel.child(header)
            .when(self.panel == Panel::Files && self.tree_nav.open && self.git_supported(),|panel|panel.child(tree_navigation::menu(self,cx)))
            .when(wide && self.panel == Panel::Files && !self.tree_nav.open && !self.directory.is_empty(), |panel| {
                panel.child(row().h(px(28.)).flex_none().px_3().text_size(px(13.))
                    .child(label(leaf(&self.directory).to_owned())))
            })
            .child(list)
    }
    fn editor_view(
        &self,
        available: gpui::Pixels,
        show_keys: bool,
        tiny: bool,
        window: &mut Window,
        cx: &mut Cx,
    ) -> gpui::Div {
        use theme::ActiveTheme;
        let colors = cx.theme().colors();
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .bg(colors.editor_background)
            .text_color(colors.text);
        let Some(active) = self.tabs.get(self.active) else {
            return body
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    div().text_size(px(24.)).mb_2().child(
                        self.project
                            .as_ref()
                            .map_or("Zed", Project::name)
                            .to_owned(),
                    ),
                )
                .when(self.project.is_some(), |element| {
                    element.child(button(
                        cx,
                        "welcome-file",
                        "file",
                        "Nouveau fichier",
                        BLUE,
                        |workspace, window, cx| workspace.present(Form::File, window, cx),
                    ))
                })
                .child(button(
                    cx,
                    "welcome-project",
                    "folder_add",
                    "Créer un projet",
                    BLUE,
                    |workspace, window, cx| workspace.present(Form::Project, window, cx),
                ))
                .child(button(
                    cx,
                    "welcome-ssh",
                    "server",
                    "Connexion SSH",
                    TEXT,
                    |workspace, window, cx| workspace.present(Form::Address, window, cx),
                ));
        };
        let modal = vim::ios_mode(active.editor.read(cx), cx);
        let tab_width = if modal.is_some() {
            available - px(78.)
        } else {
            available
        };
        if (self.tab_scroll.bounds().size.width - tab_width).abs() >= px(1.) {
            self.tab_scroll.scroll_to_item(self.active);
        }
        let mut tabs = row()
            .id("tabs")
            .track_scroll(&self.tab_scroll)
            .overflow_x_scroll()
            .h(px(43.))
            .flex_none()
            .bg(rgb(PANEL));
        for (index, tab) in self.tabs.iter().enumerate() {
            let current = index == self.active;
            let item = row();
            #[cfg(target_env = "sim")]
            let item = if tab.pinned && current {
                workspace_smoke::locate_pin(item)
            } else {
                item
            };
            tabs = tabs.child(
                item.h_full()
                    .flex_none()
                    .bg(if current {
                        colors.editor_background
                    } else {
                        rgb(PANEL).into()
                    })
                    .border_r_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .id(("tab", index))
                            .pl_3()
                            .h_full()
                            .gap_2()
                            .max_w(px(185.))
                            .text_color(if current {
                                colors.text
                            } else {
                                rgb(MUTED).into()
                            })
                            .child(file_icon(&tab.path))
                            .child(div().truncate()
                                .when(self.tree_preview == Some(tab.editor.entity_id()), |d| d.italic())
                                .child(tab.tab_title().to_owned()))
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                workspace.activate(index, window, cx)
                            })),
                    )
                    .child(button(
                        cx,
                        ("close", index),
                        if tab.pinned {
                            "pin"
                        } else if tab.dirty {
                            ""
                        } else {
                            "close"
                        },
                        if tab.dirty { "●" } else { "" },
                        if tab.dirty || tab.pinned { BLUE } else { MUTED },
                        move |workspace, window, cx| {
                            if workspace.tabs.get(index).is_some_and(|t| t.pinned) {
                                workspace.toggle_pin(index, cx)
                            } else {
                                workspace.close(index, window, cx)
                            }
                        },
                    )),
            );
        }
        let mut tools = row()
            .h(px(43.))
            .flex_none()
            .bg(rgb(TITLE))
            .justify_between()
            .px_1()
            .child(button(
                cx,
                "undo",
                "undo",
                "",
                TEXT,
                |workspace, window, cx| workspace.edit("undo", window, cx),
            ))
            .child(button(
                cx,
                "redo",
                "forward_arrow",
                "",
                TEXT,
                |workspace, window, cx| workspace.edit("redo", window, cx),
            ));
        let is_html = languages::is_html(&active.path) && self.market.html.is_some();
        let keys = if modal.is_some_and(|mode| !matches!(mode, "INSERT" | "REPLACE")) {
            ["h", "j", "k", "l", "w", "v", "d", "y", "p"]
        } else if active.editor.read(cx).in_snippet() {
            ["⇥", "⇤", "{", "}", "[", "]", "(", ")", ";"]
        } else if is_html {
            ["⇥", "<", ">", "/", "=", "\"", "{", "}", ";"]
        } else {
            ["⇥", "{", "}", "[", "]", "(", ")", ";", "="]
        };
        for key in keys
            .into_iter()
            .take((((f32::from(available) - 12.) / 42.) as usize).saturating_sub(3))
        {
            tools = tools.child(button(
                cx,
                key,
                "",
                key,
                TEXT,
                move |workspace, window, cx| workspace.edit(key, window, cx),
            ));
        }
        let visible_pair = self.tabs_in_panes();
        let mut content = if tiny || visible_pair {
            body
        } else if let Some(mode) = modal {
            body.child(
                row()
                    .h(px(43.))
                    .flex_none()
                    .bg(rgb(PANEL))
                    .child(tabs.flex_1().min_w_0())
                    .child(self.mode_button(mode, cx)),
            )
        } else {
            body.child(tabs)
        };
        if let Some(nb) = active.notebook.as_ref().filter(|n| !n.raw) {
            return self.notebook_view(content, nb, available, window, cx);
        }
        if let Some(progress) = self.language_progress() {
            content = content.child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .text_color(rgb(BLUE))
                    .child(progress),
            );
        }
        if self.form.is_none() && self.local_tools_active() && !self.language_items.is_empty() {
            let first =
                window.use_keyed_state(("html-page", self.language_generation as usize), cx, |_, _| {
                    0usize
                });
            let longest = self
                .language_items
                .iter()
                .map(|item| item.label.chars().count())
                .max()
                .unwrap_or_default();
            let page = suggestion_page(
                f32::from(available),
                self.language_items.len(),
                *first.read(cx),
                (longest as f32 * 9. + 24.).max(80.),
            );
            let mut results = row().id("html-items").flex_1().min_w_0();
            if page.start > 0 {
                let first = first.clone();
                let previous = page.start - 1;
                results = results.child(button(
                    cx,
                    "previous-html",
                    "chevron_left",
                    "",
                    BLUE,
                    move |_, _, cx| {
                        first.update(cx, |index, cx| {
                            *index = previous;
                            cx.notify();
                        });
                    },
                ));
            }
            for index in page.clone() {
                let item = self.language_items[index].clone();
                let choice = row();
                #[cfg(target_env = "sim")]
                let choice = if index == 0 {smoke::market_update_smoke::locate(choice,"toml-problem")}else{choice};
                results = results.child(
                    choice
                        .id(("html-choice", index))
                        .px_2()
                        .flex_1()
                        .min_w_0()
                        .h(px(38.))
                        .border_r_1()
                        .border_color(rgb(LINE))
                        .child(label(item.label.clone()))
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            workspace.apply_language_item(&item, window, cx)
                        })),
                );
            }
            if page.end < self.language_items.len() {
                let next = page.end;
                results = results.child(button(
                    cx,
                    "next-html",
                    "chevron_right",
                    "",
                    BLUE,
                    move |_, _, cx| {
                        first.update(cx, |index, cx| {
                            *index = next;
                            cx.notify();
                        });
                    },
                ));
            }
            content = content.child(
                row()
                    .h(px(40.))
                    .flex_none()
                    .bg(rgb(SELECT))
                    .text_color(rgb(TEXT))
                    .child(results)
                    .child(button(
                        cx,
                        "hide-html",
                        "close",
                        "",
                        TEXT,
                        |workspace, _, cx| {
                            workspace.language_items.clear();
                            cx.notify();
                        },
                    )),
            );
        }
        let provider = active.predictions.as_ref().map(|p| p.provider.read(cx));
        let predicted = self.form.is_none()
            && active.editor.read(cx).has_active_edit_prediction()
            && provider.is_some_and(|p| p.count() > 0);
        let status = provider
            .and_then(|p| p.status)
            .filter(|_| self.form.is_none());
        let merge = self.form.is_none() && active.conflicts.is_some();
        if merge && let Some(controls) = self.conflict_controls(active, available, cx) {
            content = content.child(controls);
        }
        let field = div();
        #[cfg(target_env = "sim")]
        let field = if self.touch_test {
            workspace_smoke::tap_editor(
                field,
                active.editor.clone(),
                matches!(self.form, Some(Form::Find)),
            )
        } else {
            field
        };
        content
            .child(
                self.preview_field(
                    field
                        .flex()
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .when(self.markdown_active(), |field| {
                            field.key_context("DuoMarkdown")
                        })
                        .when_some(self.embedded_kind(), |field, kind| {
                            field.key_context(kind.context())
                        })
                        .capture_any_mouse_down(request_keyboard)
                        .child(active.editor.clone()),
                    window,
                    cx,
                ),
            )
            .children(self.blame_footer(cx))
            .when(predicted || status.is_some(), |element| {
                let mut strip = row()
                    .h(px(43.))
                    .flex_none()
                    .bg(rgb(TITLE))
                    .justify_between()
                    .px_1();
                if let Some(msg) = status {
                    strip = strip.child(div().px_2().text_color(rgb(MUTED)).child(msg));
                } else {
                    if provider.is_some_and(|p| p.count() > 1) && available >= px(282.) {
                        for (id, glyph) in [
                            ("editor::PreviousEditPrediction", "chevron_left"),
                            ("editor::NextEditPrediction", "chevron_right"),
                        ] {
                            strip = strip.child(button(
                                cx,
                                id,
                                glyph,
                                "",
                                TEXT,
                                move |w, window, cx| w.predict(id, window, cx),
                            ));
                        }
                    }
                    for (id, title) in [
                        ("editor::AcceptNextWordEditPrediction", "Mot"),
                        ("editor::AcceptNextLineEditPrediction", "Ligne"),
                        ("editor::AcceptEditPrediction", "Tout"),
                    ] {
                        strip =
                            strip.child(button(cx, id, "", title, BLUE, move |w, window, cx| {
                                w.predict(id, window, cx)
                            }));
                    }
                }
                #[cfg(target_env = "sim")]
                let strip = if predicted && status.is_none() {
                    workspace_smoke::prediction_smoke::mark_accept(strip)
                } else {
                    strip
                };
                element.child(strip.child(button(
                    cx,
                    "predict-close",
                    "close",
                    "",
                    TEXT,
                    |w, window, cx| w.predict("predict-close", window, cx),
                )))
            })
            .when(
                show_keys && !merge && !predicted && status.is_none(),
                |element| {
                    element.child(tools.child(button(
                        cx,
                        "keyboard",
                        "keyboard",
                        "",
                        MUTED,
                        |_, window, _| window.dismiss_virtual_keyboard(),
                    )))
                },
            )
    }

    pub(super) fn local_tools_active(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|tab| self.market.support(tab.language_path()).is_some())
    }

    fn file_commands(
        &self,
        show_keys: bool,
        grouped: bool,
        cx: &App,
    ) -> Vec<(&'static str, &'static str, &'static str)> {
        let mut commands = Vec::new();
        match self.embedded_kind() {
            Some(preview::embedded::Kind::Svg) => commands.extend([
                ("svg-view", "eye", "Aperçu SVG"),
                ("svg-side", "split", "Aperçu à côté"),
                ("svg-follow", "image", "Suivre les SVG"),
            ]),
            Some(_) => commands.extend([
                ("grid-view", "table", "Aperçu du tableau"),
                ("grid-side", "split", "Aperçu à côté"),
            ]),
            None => {}
        }
        if self.markdown_active() {
            commands.extend([
                ("md-view", "eye", "Aperçu Markdown"),
                ("md-side", "split", "Aperçu à côté"),
                ("md-follow", "file_markdown", "Suivre les Markdown"),
            ]);
        }
        if self.tabs.get(self.active).is_some_and(|t| {
            !t.editor.read(cx).read_only(cx)
                && (t.conflicts.is_some() || t.base.contains("<<<<<<< "))
        }) {
            commands.push(("conflicts", "git_branch", "Conflits de fusion…"));
        }
        if self.tabs.get(self.active).is_some_and(|t| {
            notebook::matches(&t.path) && t.notebook.as_ref().is_none_or(|n| n.raw)
        }) {
            commands.push(("notebook", "file", "Ouvrir le notebook"))
        }
        if self.python_file() {
            commands.push(("repl", "terminal", "Jupyter…"));
            commands.push(("toolchain", "terminal", "Environnement Python…"));
        }
        if self.local_tools_active() {
            if self
                .tabs
                .get(self.active)
                .is_some_and(|tab| languages::is_html(tab.language_path()))
            {
                commands.push(("complete", "code", "Compléter"));
            }
            commands.push(("check", "check", "Vérifier"));
            if self
                .tabs
                .get(self.active)
                .and_then(|tab| self.market.support(tab.language_path()))
                .is_some_and(|support| support.formatter)
            {
                commands.push(("format", "text_wrap", "Formater"));
            }
        }
        commands.push(("debug", "debug", "Déboguer…"));
        commands.push(("tasks", "play_outlined", "Tâches du projet…"));
        let predictions = self.prediction_options(cx);
        if grouped {
            if !predictions.is_empty() {
                commands.push(("prediction-menu", "code", "Prédictions…"));
            }
            commands.push(("bookmarks-menu","bookmark","Signets…"));
            commands.push(("keys-menu", "code", "Modes Vim et Helix…"));
            commands.push(("panes-menu", "split", "Volets…"));
            commands.push(("tabs-menu", "file_multiple", "Onglets…"));
        } else {
            commands.extend(bookmarks::COMMANDS.iter().map(|(key,title,_)|(*key,"bookmark",*title)));
            commands.extend(predictions);
            commands.extend(self.modal_options());
            commands.extend(self.pane_options());
            commands.extend(self.tab_options());
        }
        if self.paired_diagnostics() {
            commands.push(("diagnostics::Deploy", "code", "Diagnostics du projet"));
        }
        if let Some(server) = self.navigation_server() {
            if let Some(tab) = self.tabs.get(self.active) {
                if tab.editor.read(cx).has_editable_paired_hint()
                    && !tab.editor.read(cx).read_only(cx)
                {
                    commands.push((
                        "editor::AcceptInlayHint",
                        "check",
                        "Accepter les indices sélectionnés",
                    ));
                }
                let on = tab.editor.read(cx).auto_signature_help_enabled(cx);
                commands.push((
                    "editor::ToggleAutoSignatureHelp",
                    if on { "check" } else { "code" },
                    if on {
                        "Masquer les signatures auto."
                    } else {
                        "Activer les signatures auto."
                    },
                ));
            }
            for method in Method::ALL {
                if matches!(
                    method,
                    Method::Rename
                        | Method::Completion
                        | Method::CodeAction
                        | Method::Formatting
                        | Method::RangeFormatting
                ) && self
                    .tabs
                    .get(self.active)
                    .is_some_and(|tab| tab.editor.read(cx).read_only(cx))
                {
                    continue;
                }
                if method == Method::Formatting {
                    commands.push((
                        "format-on-save",
                        if self.tabs[self.active].format_on_save {
                            "check"
                        } else {
                            "text_wrap"
                        },
                        "Formater à l’enregistrement",
                    ));
                }
                if method == Method::RangeFormatting && server == "rust-analyzer" {
                    continue;
                }
                if method == Method::Implementation && server == "basedpyright" {
                    continue;
                }
                commands.push((
                    method.command(),
                    if method == Method::InlayHint
                        && self.tabs[self.active].editor.read(cx).inlay_hints_enabled()
                    {
                        "check"
                    } else if method == Method::References {
                        "magnifying_glass"
                    } else {
                        "code"
                    },
                    method.caption(),
                ));
            }
        }
        if self
            .tabs
            .get(self.active)
            .is_some_and(|tab| !tab.editor.read(cx).read_only(cx))
        {
            commands.push(("word-completion", "code", "Mots du fichier"));
        }
        if self.git_supported() {
            if grouped {
                commands.push(("git-menu", "git_branch", "Git du fichier…"));
            } else {
                commands.extend(self.git_file_commands());
            }
        }
        commands.push(("snippets", "code", "Extraits de code…"));
        if self.history.available(true) {
            commands.push(("back", "arrow_left", "Position précédente"));
        }
        if self.history.available(false) {
            commands.push(("forward", "arrow_right", "Position suivante"));
        }
        if self
            .tabs
            .get(self.active)
            .is_some_and(|tab| tab.language.is_some())
        {
            commands.push(("outline", "list_tree", "Plan du fichier…"));
        }
        if self.project.is_some() {
            commands.push(("project-symbols", "code", "Symboles du projet…"));
        }
        commands.push(("language_selector::Toggle", "code", "Choisir un langage…"));
        if self.tabs.get(self.active).is_some_and(|tab| tab.draft_title.is_none() && !tab.editor.read(cx).read_only(cx)) {
            commands.push(("line_ending_selector::Toggle", "text_wrap", "Fins de ligne…"));
        }
        commands.push(("go-line", "arrow_right", "Aller à la ligne…"));
        commands.push(("save-all", "check", "Tout enregistrer"));
        commands.push(("copy-as", "copy", "Enregistrer sous…"));
        if !show_keys {
            commands.push(("undo", "undo", "Annuler"));
            commands.push(("redo", "forward_arrow", "Rétablir"));
        }
        commands
    }

    fn git_file_commands(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        if self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.draft_title.is_some())
        {
            return Vec::new();
        }
        let mode = self.tabs.get(self.active).map(|t| &t.blame);
        let mut commands = vec![
            ("file-diff", "git_branch", "Voir les modifications"),
            ("stage-file", "square_plus", "Indexer le fichier"),
            (
                "unstage-file",
                "square_minus",
                "Retirer le fichier de l’index",
            ),
            ("git-history", "git_graph", "Historique du fichier"),
            (
                "blame",
                "git_commit",
                if mode.is_some_and(|s| s.gutter) {
                    "Masquer les auteurs"
                } else {
                    "Auteurs en marge"
                },
            ),
            (
                "inline-blame",
                "git_commit",
                if mode.is_some_and(|s| s.inline) {
                    "Masquer en ligne"
                } else {
                    "Auteur en ligne"
                },
            ),
            ("blame-info", "git_branch", "Détail de la ligne"),
            ("blame-commit", "git_graph", "Commit de la ligne"),
        ];
        if mode.is_some_and(|s| s.gutter || s.inline) {
            commands.push(("blame-refresh", "refresh_title", "Actualiser les auteurs"));
        }
        commands
    }

    fn git_index_action(&mut self, action: &str, window: &mut Window, cx: &mut Cx) {
        if self.busy || !self.git_supported() || self.form.is_some() {
            return;
        }
        let command = match action {
            "stage-all" => GitCommand::StageAll,
            "unstage-all" => GitCommand::UnstageAll,
            _ => {
                let Some(tab) = self.tabs.get(self.active) else {
                    return;
                };
                if tab.draft_title.is_some() {
                    return self.message("Enregistrez le Markdown avant d’utiliser Git.", true, cx);
                }
                let path = tab.path.clone();
                if action == "stage-file" && tab.conflicts.is_some() {
                    self.git_report = None;
                    self.stage_resolution(&path, cx);
                    if self.busy {
                        self.reveal_git(window, cx);
                    }
                    return;
                }
                match action {
                    "file-diff" => GitCommand::Diff {
                        path,
                        staged: false,
                    },
                    "stage-file" => GitCommand::Stage(path),
                    "unstage-file" => GitCommand::Unstage(path),
                    _ => return,
                }
            }
        };
        // Preserve the revision when the user can see the affected file list.
        let visible = self.panel == Panel::Git
            && if self.wide_layout(window) {
                self.sidebar
            } else {
                self.compact_panel
            };
        let refresh = !visible || !matches!(command, GitCommand::StageAll | GitCommand::UnstageAll);
        if refresh {
            self.git_report = None;
        }
        self.run_git(command, cx);
        // Keep the draft and its focus visible when validation blocks staging.
        if self.busy {
            self.reveal_git(window, cx);
        }
    }

    fn run_file_command(&mut self, command: &'static str, window: &mut Window, cx: &mut Cx) {
        if matches!(
            command,
            "git-menu"
                | "git-return"
                | "panes-menu"
                | "tabs-menu"
                | "bookmarks-menu"
                | "keys-menu"
                | "prediction-menu"
        ) {
            self.submenu = match command {
                "git-menu" => Menu::Git,
                "panes-menu" => Menu::Panes,
                "tabs-menu" => Menu::Tabs,
                "prediction-menu" => Menu::Predictions,
                "bookmarks-menu" => Menu::Bookmarks,
                "keys-menu" => Menu::Keys,
                _ => Menu::File,
            };
            cx.notify();
            return;
        }
        self.file_menu_open = false;
        self.submenu = Menu::File;
        if self
            .tab_options()
            .iter()
            .any(|(name, _, _)| *name == command)
        {
            return self.tab_command(command, window, cx);
        }
        if command == "axis"
            || self
                .pane_options()
                .iter()
                .any(|(name, _, _)| *name == command)
        {
            return self.pane_command(command, window, cx);
        }
        if let Some((_,_,action)) = bookmarks::COMMANDS.iter().find(|(key,_,_)|*key==command) {
            return self.bookmark_action(*action,window,cx);
        }
        if let Some(method) = Method::from_command(command) {
            self.navigate_symbol(method, window, cx);
            return;
        }
        if let Some((_, _, command)) = outline_panel::COMMANDS.iter().find(|(name, _, _)| *name == command) {
            return self.outline_command(*command, window, cx);
        }
        if let Some((_, _, change)) = agent_thinking::COMMANDS.iter().find(|(name, _, _)| *name == command) {
            return self.change_thinking(*change, window, cx);
        }
        match command {
            "editor::ToggleEditPrediction"
            | "editor::ShowEditPrediction"
            | "predict-model"
            | "prediction-off" => self.predict(command, window, cx),
            "editor::AcceptInlayHint" => self.accept_hint(window, cx),
            "editor::ToggleAutoSignatureHelp" => self.toggle_signatures(window, cx),
            "svg-view" => self.open_embedded(true, preview::Mode::Single, window, cx),
            "svg-side" => self.open_embedded(true, preview::Mode::Side, window, cx),
            "svg-follow" => self.open_embedded(true, preview::Mode::Follow, window, cx),
            "grid-view" => self.open_embedded(false, preview::Mode::Single, window, cx),
            "grid-side" => self.open_embedded(false, preview::Mode::Side, window, cx),
            "md-view" => self.open_markdown(preview::Mode::Single, "", window, cx),
            "md-side" => self.open_markdown(preview::Mode::Side, "", window, cx),
            "md-follow" => self.open_markdown(preview::Mode::Follow, "", window, cx),
            "workspace::ToggleVimMode" => self.toggle_modal(modal::EditingMode::Vim, window, cx),
            "workspace::ToggleHelixMode" => {
                self.toggle_modal(modal::EditingMode::Helix, window, cx)
            }
            "save" => self.save(window, cx),
            "save-plain" => self.save_unformatted(None, window, cx),
            "format-on-save" => {
                if self.navigation_server().is_some()
                    && let Some(tab) = self.tabs.get_mut(self.active)
                {
                    tab.format_on_save = !tab.format_on_save;
                    let on = tab.format_on_save;
                    self.message(
                        if on {
                            "Formatage à l’enregistrement activé pour cet onglet"
                        } else {
                            "Formatage à l’enregistrement désactivé"
                        },
                        false,
                        cx,
                    );
                }
            }
            "blame" => self.blame_action(blame::Action::Gutter, window, cx),
            "inline-blame" => self.blame_action(blame::Action::Inline, window, cx),
            "blame-info" => self.blame_action(blame::Action::Inspect, window, cx),
            "blame-commit" => self.blame_action(blame::Action::Commit, window, cx),
            "blame-refresh" => self.blame_action(blame::Action::Refresh, window, cx),
            "stage-all" | "unstage-all" | "stage-file" | "unstage-file" | "file-diff" => {
                self.git_index_action(command, window, cx)
            }
            "conflicts" => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.start_conflicts(window, cx);
                    cx.notify();
                }
            }
            "git-history" => self.open_git_history(true, window, cx),
            "branches" => self.branch_action(branch_switch::Intent::Open, window, cx),
            "rename-branch" => self.branch_action(branch_switch::Intent::Rename(None), window, cx),
            "copy-branch" => self.branch_action(branch_switch::Intent::Copy, window, cx),
            key if key.starts_with("queue-") || agent_queue::ACTIONS.iter().any(|(name,_)|*name==key)=>{
                self.show_review(window,cx);
                self.queue_action(key,None,window,cx)
            }
            key if key.starts_with("thread-") => self.thread_command(key, window, cx),
            "clone" => self.begin_clone(window, cx),
            "fetch" => self.open_remotes(SyncMode::Fetch, false, window, cx),
            "pull" => self.open_remotes(SyncMode::Pull, false, window, cx),
            "push" => self.open_remotes(SyncMode::Push, false, window, cx),
            "add-remote" => self.open_remotes(SyncMode::All, true, window, cx),
            "git-log" => self.open_git_history(false, window, cx),
            "snippets" => self.show_snippets(window, cx),
            "word-completion" => self.show_completions(true, window, cx),
            "save-all" => self.save_all(window, cx),
            "replace-project" => self.deploy_search(
                workspace::DeploySearch {
                    replace_enabled: true,
                    ..Default::default()
                },
                window,
                cx,
            ),
            "back" => self.navigate_history(true, window, cx),
            "forward" => self.navigate_history(false, window, cx),
            "outline" => self.open_symbols(false, window, cx),
            "project-symbols" => self.open_symbols(true, window, cx),
            name if thread_search::COMMANDS.iter().any(|(key, _)| name == *key) => {
                self.output_command(name, window, cx)
            }
            "agent::AddSelectionToThread" => self.open_context(true,window,cx),
            "agent::OpenAddContextMenu" => self.open_context(false,window,cx),
            name if name.starts_with("agent::") => self.review_command(name, window, cx),
            "agent-select-profile" | "agent-manage-profiles" | "agent-cycle-profile" => {
                self.panel = Panel::Agent;
                self.sidebar = true;
                self.compact_panel = true;
                self.profile_op(
                    if command == "agent-cycle-profile" {
                        agent_profiles::Op::Cycle
                    } else if command == "agent-select-profile" {
                        agent_profiles::Op::Open
                    } else {
                        agent_profiles::Op::Manage(String::new())
                    },
                    window,
                    cx,
                );
            }
            "notebook" => self.notebook_op(notebook::Op::Open, window, cx),
            "toolchain" => self.open_toolchains(None, window, cx),
            "repl" => self.open_repl(window, cx),
            "debug" => self.open_debug(window, cx),
            "tasks" => self.open_jobs(&zed_actions::Spawn::modal(), window, cx),
            "rerun" => self.rerun_job(&zed_actions::Rerun::default(), window, cx),
            "go-line" => self.present(Form::GoToLine, window, cx),
            "recents" => self.open_recents(&Default::default(), window, cx),
            "quick-open" => self.open_finder(&Default::default(), window, cx),
            "find" => self.present(Form::Find, window, cx),
            "new" => self.present(Form::File, window, cx),
            "folder" => self.present(Form::Folder, window, cx),
            "language_selector::Toggle" => self.select_document_option(document_selectors::Kind::Language, window, cx),
            "line_ending_selector::Toggle" => self.select_document_option(document_selectors::Kind::Ending, window, cx),
            "copy-as" => self.present(Form::Copy, window, cx),
            "undo" | "redo" => self.edit(command, window, cx),
            _ => self.local_language_command(command, window, cx),
        }
        cx.notify();
    }

    pub(super) fn file_menu(
        &self,
        show_keys: bool,
        max_height: gpui::Pixels,
        cx: &Cx,
    ) -> impl IntoElement {
        let mut menu = div()
            .id("document-options")
            .occlude()
            .w(px(224.))
            .max_h(max_height)
            .overflow_y_scroll()
            .rounded_lg()
            .bg(rgb(TITLE))
            .border_1()
            .border_color(rgb(SELECT))
            .shadow_lg()
            .p_1();
        if let Some(Project::Server(remote)) = &self.project {
            menu = menu.child(
                div()
                    .px_3()
                    .pt_2()
                    .whitespace_normal()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(remote_detail(remote)),
            );
        }
        if let Some(tab) = self.tabs.get(self.active) {
            menu = menu.child(
                div()
                    .px_3()
                    .py_2()
                    .whitespace_normal()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(tab.draft_title.clone().unwrap_or_else(||tab.path.clone())),
            );
        }
        let options = if self.submenu==Menu::Bookmarks {
            let mut list=vec![("git-return","arrow_left","Menu du fichier")];
            list.extend(bookmarks::COMMANDS.iter().map(|(key,title,_)|(*key,"bookmark",*title)));
            list
        } else if matches!(self.submenu, Menu::Keys | Menu::Predictions) {
            let mut list = if self.submenu == Menu::Keys {
                self.modal_options()
            } else {
                self.prediction_options(cx)
            };
            list.insert(0, ("git-return", "arrow_left", "Menu du fichier"));
            list
        } else if matches!(self.submenu, Menu::Panes | Menu::Tabs) {
            let mut list = if self.submenu == Menu::Panes {
                self.pane_options()
            } else {
                self.tab_options()
            };
            list.insert(0, ("git-return", "arrow_left", "Menu du fichier"));
            list
        } else if self.submenu == Menu::Git && self.git_supported() {
            let mut list = self.git_file_commands();
            list.insert(0, ("git-return", "arrow_left", "Menu du fichier"));
            list
        } else {
            self.file_commands(show_keys, true, cx)
        };
        for (command, glyph, caption) in options {
            let control = row();
            #[cfg(target_env = "sim")]
            let control = match command {
                "tab_switcher::Toggle" => workspace_smoke::agent_diagnostics_smoke::locate("launch-switcher", control),
                "format" => smoke::market_update_smoke::locate(control, "toml-format"),
                "check" => smoke::market_update_smoke::locate(control, "toml-check"),
                _ => control,
            };
            menu = menu.child(
                control
                    .id(command)
                    .flex_none()
                    .px_3()
                    .gap_3()
                    .h(px(44.))
                    .rounded_md()
                    .when(command == "copy-as" && self.local_tools_active(), |element| {
                        element.border_t_1().border_color(rgb(SELECT))
                    })
                    .hover(|element| element.bg(rgb(SELECT)))
                    .active(|element| element.bg(rgb(SELECT)))
                    .child(icon(glyph, if command == "complete" { BLUE } else { TEXT }))
                    .child(caption)
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.run_file_command(command, window, cx);
                    })),
            );
        }
        menu
    }
    pub(super) fn command(&mut self, action: PanelAction, window: &mut Window, cx: &mut Cx) {
        if let PanelAction::Choice(choice) = action {
            return self.choose_document_option(choice, window, cx);
        }
        if let PanelAction::Section(title) = action {
            self.palette.expanded = (self.palette.expanded != Some(title)).then_some(title);
            cx.notify();
            return;
        }
        if matches!(self.form, Some(Form::Find | Form::ActionFilter)) {
            self.suspend_find();
            self.dismiss(window, cx);
        }
        if let PanelAction::File(name) = action {
            let navigation = tree_navigation::commands(self).find(|(id,_,_)|*id == name);
            if let Some((_,_,step))=navigation { return self.navigate_tree(step,window,cx); }
        }
        match action {
            PanelAction::File(download::COMMAND) => return self.begin_download(window,cx),
            PanelAction::File("git_panel::ShowUncommittedChanges") => return self.git_target(git_tabs::Target::Working,window,cx),
            PanelAction::File("git_panel::ShowBranchChanges") => return self.git_target(git_tabs::Target::Branch,window,cx),
            PanelAction::File("git::Init") => return self.initialize_git(window, cx),
            PanelAction::File("git::OpenModifiedFiles") => return self.open_modified_files(window, cx),
            PanelAction::File(name) if stash_view::ACTIONS.iter().any(|(id,_)| *id == name) => {
                return self.stash_command(name, window, cx);
            }
            PanelAction::File(name) if comparison_view::ACTIONS.iter().any(|(id,_)| *id == name) => {
                return self.project_diff(name, window, cx);
            }
            PanelAction::File("zed::CopyInstalledExtensionsIntoClipboard") => return self.copy_extensions(cx),
            PanelAction::File("zed::ReloadExtensions") => return self.reload_extensions(cx),
            PanelAction::File("extension-updates")=>{
                if self.market.shown==0 {self.market.shown=16;}
                self.toggle(Panel::Extensions,window,cx);
                return self.check_updates(cx);
            }
            PanelAction::Navigate(Panel::Extensions)=>return self.open_extensions(&Default::default(),window,cx),
            _=>{}
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let mut hidden = !self.wide_layout(window) && self.compact_panel;
        if matches!(action, PanelAction::Editor(_)) && self.preview.single_focus(tab).is_some() {
            self.preview.hide_single();
            hidden = true;
        }
        self.compact_panel = false;
        self.focus(window, cx);
        let name = match action {
            PanelAction::File(name) => return self.run_file_command(name, window, cx),
            PanelAction::Editor(name) => name,
            PanelAction::Navigate(Panel::Search) => return self.open_project_find(window, cx),
            PanelAction::Navigate(panel) => return self.toggle(panel, window, cx),
            PanelAction::Heading | PanelAction::Section(_) | PanelAction::Choice(_) => return,
        };
        if palette::needs_write(name) && tab.editor.read(cx).read_only(cx) {
            self.message(storage::READ_ONLY, true, cx);
            return;
        }
        if name == "FoldAll" {
            // Each row takes a snapshot and can rescan indentation to EOF.
            // Bound both the snapshot count and the worst-case bytes scanned.
            let buffer = tab.buffer.read(cx);
            let rows = buffer.max_point().row as usize + 1;
            if rows > 512 || rows.saturating_mul(buffer.len()) > 4 * 1024 * 1024 {
                self.message(
                    "Fichier trop volumineux pour tout replier. Utilisez « Replier / déplier ».",
                    true,
                    cx,
                );
                return;
            }
        }
        // Resolve editing commands against the same buffer anchors as UIKit and
        // the clipboard. Display commands need the folds to stay in place.
        let display_only = name.starts_with("Fold")
            || name.starts_with("Unfold")
            || name.starts_with("Scroll")
            || matches!(
                name,
                "SelectAll"
                    | "ToggleFold"
                    | "ToggleSoftWrap"
                    | "ToggleLineNumbers"
                    | "ToggleRelativeLineNumbers"
                    | "ToggleIndentGuides"
            );
        if !display_only {
            tab.editor
                .update(cx, |editor, cx| editor.unfold_ios_selections(cx));
        }
        let resolved = if matches!(name, "ToggleComments" | "SelectNext") {
            editor_action(name, cx)
        } else if let Some(actions) = self.palette_actions() {
            actions
                .get(name)
                .map(|a| a.boxed_clone())
                .context("Action indisponible pour ce document")
        } else {
            editor_action(name, cx)
        };
        match resolved {
            Ok(action) if hidden => self.pending_command = Some((tab.editor.clone(), action)),
            Ok(action) => window.dispatch_action(action, cx),
            Err(error) => self.message(error.to_string(), true, cx),
        }
        cx.notify();
    }
    pub(super) fn edit(&mut self, action: &str, window: &mut Window, cx: &mut Cx) {
        if matches!(action, "undo" | "redo") && self.replay_rename(action == "redo", window, cx) {
            return;
        }
        if let Some(tab) = self.tabs.get(self.active) {
            self.focus(window, cx);
            tab.editor.update(cx, |editor, cx| match action {
                "undo" => editor.undo(&Undo, window, cx),
                "redo" => editor.redo(&Redo, window, cx),
                "⇤" => {
                    editor.move_to_prev_snippet_tabstop(window, cx);
                }
                "⇥" => {
                    editor.unfold_ios_selections(cx);
                    editor.tab(&Tab, window, cx);
                }
                _ => editor.replace_text_in_range(None, action, window, cx),
            });
        }
    }
    pub(super) fn notice_view(&self, height: gpui::Pixels, cx: &Cx) -> gpui::Div {
        if let Some(state) = &self.cloning {
            let state = state.clone();
            return row()
                .flex_none()
                .h(px(44.))
                .bg(rgb(SELECT))
                .pl_3()
                .child(label(state.label()))
                .child(
                    button(
                        cx,
                        "cancel-clone",
                        "close",
                        "Annuler",
                        TEXT,
                        move |_, _, cx| {
                            state.cancel();
                            cx.notify();
                        },
                    )
                    .h(px(44.)),
                );
        }
        let expanded = self.notice_expanded;
        row()
            .flex_none()
            .h(if expanded {
                (height / 3.).max(px(40.))
            } else {
                px(40.)
            })
            .pl_2()
            .bg(rgb(SELECT))
            .text_color(rgb(if self.error { 0xffb3ae } else { BLUE }))
            .child(if expanded {
                div()
                    .id("notice-details")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .child(self.notice.clone())
                    .into_any_element()
            } else {
                label(self.notice.clone()).into_any_element()
            })
            .child(button(
                cx,
                "notice-toggle",
                if expanded {
                    "chevron_up"
                } else {
                    "chevron_down"
                },
                "",
                TEXT,
                |workspace, _, cx| {
                    workspace.notice_expanded = !workspace.notice_expanded;
                    cx.notify();
                },
            ))
            .child(button(
                cx,
                "notice-close",
                "close",
                "",
                TEXT,
                |workspace, _, cx| {
                    workspace.notice.clear();
                    workspace.clear_notice = None;
                    workspace.error = false;
                    cx.notify();
                },
            ))
    }

    pub(super) fn copy_destination(&self) -> String {
        if matches!(self.form, Some(Form::Draft(..))) && let Some(project) = &self.project {
            let location = match project {
                Project::Local(_) => "iPhone",
                Project::Server(_) => "SSH",
            };
            return format!("{location} · {} · ./{}", project.name(), self.directory);
        }
        format!("Dossier · ./{}", self.directory)
    }

    // Keep the project list and its own Clone button out of the hit tree.
    fn clone_sheet(&self, form: &Form, height: gpui::Pixels, cx: &Cx) -> gpui::Div {
        let (step, hint) = match form {
            Form::CloneUrl => (1, "Collez l’adresse HTTPS du dépôt sans identifiants."),
            Form::CloneName(_) => (2, "Choisissez un nom disponible dans Projets."),
            _ => (
                3,
                "Dépôt public ? Laissez le champ vide. Pour un dépôt privé, le jeton sert uniquement à ce transfert.",
            ),
        };
        let mut content = div().w_full().max_w(px(580.)).p_2();
        if let Form::CloneName(address) | Form::CloneConfirm(address, ..) = form {
            let url = address.clone();
            content = content.child(
                row()
                    .gap_2()
                    .pl_2()
                    .child(icon("cloud_download", BLUE))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .text_size(px(13.))
                            .child(address.clone()),
                    )
                    .child(
                        button(cx, "clone-url", "pencil", "", BLUE, move |w, window, cx| {
                            w.present(Form::CloneUrl, window, cx);
                            w.input
                                .update(cx, |field, cx| field.set_text(url.clone(), window, cx));
                        })
                        .size(px(44.)),
                    ),
            );
        }
        if let Form::CloneConfirm(url, name) = form {
            let url = url.clone();
            let name = name.clone();
            content = content.child(
                row()
                    .gap_2()
                    .pl_2()
                    .child(icon("folder", BLUE))
                    .child(label(name.clone()))
                    .child(
                        button(
                            cx,
                            "clone-name",
                            "pencil",
                            "",
                            BLUE,
                            move |w, window, cx| {
                                w.present(Form::CloneName(url.clone()), window, cx);
                                w.input.update(cx, |field, cx| {
                                    field.set_text(name.clone(), window, cx)
                                });
                            },
                        )
                        .size(px(44.)),
                    ),
            );
        }
        content = content.child(self.form_view(form, cx));
        if !self.notice.is_empty() {
            content = content.child(self.notice_view(height, cx));
        }
        let title = row()
            .pl_3()
            .pr_1()
            .gap_2()
            .flex_none()
            .h(px(46.))
            .bg(rgb(TITLE))
            .child(
                div()
                    .text_color(rgb(BLUE))
                    .text_size(px(12.))
                    .child(format!("{step}/3")),
            )
            .child(label(self.header_title(false, false)))
            .child(
                button(cx, "cancel-form", "", "Annuler", BLUE, |w, window, cx| {
                    w.dismiss(window, cx)
                })
                .h(px(44.)),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .text_size(px(14.))
            .text_color(rgb(TEXT))
            .child(title)
            .child(
                div()
                    .id(("clone-step", step as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div().flex().justify_center().child(
                            content.child(
                                div()
                                    .px_2()
                                    .text_size(px(13.))
                                    .whitespace_normal()
                                    .text_color(rgb(MUTED))
                                    .child(hint),
                            ),
                        ),
                    ),
            )
    }

    fn form_view(&self, form: &Form, cx: &Cx) -> gpui::Div {
        let mut prompt = div().flex_none().bg(rgb(PANEL)).p_2();
        let confirm = match form {
            Form::Trash(..) | Form::TrashList(_) => {
                let mut dialog = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .bg(rgb(PANEL))
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(SELECT))
                    .shadow_lg()
                    .track_focus(&self.trash_focus);
                let mut controls = row().flex_wrap().gap_2().child(
                    button(cx, "cancel-trash", "", "Annuler", TEXT, |w, window, cx| {
                        w.dismiss(window, cx)
                    })
                    .h(px(44.)),
                );
                match form {
                    Form::TrashList(items) => {
                        let scope = if matches!(self.project, Some(Project::Server(_))) {
                            "Ce Mac"
                        } else {
                            "iPhone"
                        };
                        dialog = dialog.child(format!("Corbeille · {scope} · {}", items.len()));
                        if items.is_empty() {
                            dialog = dialog.child("Aucun élément pour ce projet.")
                        }
                        for (index, item) in items.iter().enumerate() {
                            let item = item.clone();
                            let time =
                                chrono::DateTime::from_timestamp_millis(item.timestamp as i64)
                                    .map(|t| {
                                        t.with_timezone(&chrono::Local)
                                            .format("%d/%m/%Y · %H:%M:%S")
                                            .to_string()
                                    })
                                    .unwrap_or_default();
                            dialog = dialog.child(
                                div()
                                    .id(("restore-trash", index))
                                    .min_h(px(44.))
                                    .p_2()
                                    .bg(rgb(TITLE))
                                    .text_color(rgb(BLUE))
                                    .whitespace_normal()
                                    .child(
                                        div().text_size(px(12.)).text_color(rgb(MUTED)).child(time),
                                    )
                                    .child(format!("Restaurer · {}", item.path))
                                    .on_click(cx.listener(move |w, _, window, cx| {
                                        w.restore_item(item.clone(), None, window, cx)
                                    })),
                            );
                        }
                    }
                    Form::Trash(storage::TrashRequest::Put(item), _) => {
                        let kind = if item.folder {
                            "le dossier"
                        } else {
                            "le fichier"
                        };
                        dialog = dialog.child(
                            div()
                                .whitespace_normal()
                                .child(format!("Mettre {kind} « {} » à la corbeille ?", item.path)),
                        );
                        if let Some(reason) = self.trash_blocker(item, cx) {
                            dialog = dialog.child(
                                div()
                                    .whitespace_normal()
                                    .text_color(rgb(0xffcc88))
                                    .child(reason),
                            );
                        } else {
                            let scope = if matches!(self.project, Some(Project::Server(_))) {
                                "du Mac"
                            } else {
                                "de l’iPhone"
                            };
                            dialog = dialog.child(
                                div()
                                    .text_size(px(13.))
                                    .whitespace_normal()
                                    .text_color(rgb(MUTED))
                                    .child(format!("Récupérable dans la corbeille Zed {scope}.")),
                            );
                            controls = controls.child(
                                button(
                                    cx,
                                    "confirm-trash",
                                    "trash",
                                    "Corbeille",
                                    0xffb3ae,
                                    |w, window, cx| w.submit(window, cx),
                                )
                                .h(px(44.)),
                            );
                        }
                    }
                    _ => {}
                }
                #[cfg(target_env = "sim")]
                let controls = workspace_smoke::locate_trash(controls);
                return div().child(dialog.child(controls));
            }
            Form::Close(_, path, _) => {
                return prompt
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(SELECT))
                    .shadow_lg()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .whitespace_normal()
                            .child(close_prompt(path)),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .child(button(
                                cx,
                                "save-close",
                                "download",
                                "Enregistrer et fermer",
                                BLUE,
                                |workspace, window, cx| workspace.save_and_close(window, cx),
                            ))
                            .child(button(
                                cx,
                                "cancel-close",
                                "",
                                "Annuler",
                                TEXT,
                                |workspace, window, cx| workspace.dismiss(window, cx),
                            ))
                            .child(button(
                                cx,
                                "discard",
                                "trash",
                                "Abandonner",
                                0xffb3ae,
                                |workspace, window, cx| workspace.discard(window, cx),
                            )),
                    );
            }
            Form::Trust(remote, key) => {
                prompt = prompt
                    .child(format!("Vérifiez l’empreinte de {}", remote.endpoint()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(BLUE))
                            .child(key.clone()),
                    );
                "Faire confiance"
            }
            Form::AgentProfile(..) => "Enregistrer",
            Form::Follow(_) | Form::Prompt(_) => return self.composer_view(form, false, cx),
            Form::CloneUrl | Form::CloneName(_) | Form::RemoteName => "Suivant",
            Form::CloneConfirm(..) => "Cloner",
            Form::RemoteUrl(_) => "Ajouter",
            Form::GitTransfer(mode, d, ..) => {
                let head = self
                    .git_report
                    .as_ref()
                    .and_then(|r| r.sync.as_ref())
                    .and_then(|p| p.head.as_ref())
                    .map(|s| s.chars().take(8).collect::<String>())
                    .unwrap_or_default();
                let target = match mode {
                    SyncMode::Push => format!(
                        "Publier {head} et ses ancêtres vers {}/{}",
                        d.name, d.target
                    ),
                    SyncMode::Pull => format!("Avance rapide depuis {}/{}", d.name, d.target),
                    _ => format!("Récupérer les branches de {}", d.name),
                };
                prompt = prompt
                    .child(div().whitespace_normal().child(target))
                    .child(
                        div()
                            .text_size(px(12.))
                            .whitespace_normal()
                            .text_color(rgb(BLUE))
                            .child(d.url.clone().unwrap_or_default()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .whitespace_normal()
                            .text_color(rgb(MUTED))
                            .child(if matches!(self.project, Some(Project::Server(_))) {
                                "Accès facultatif transmis au Mac jumelé pour cette opération."
                            } else {
                                "Accès facultatif pour cette opération."
                            }),
                    );
                match mode {
                    SyncMode::Push => "Publier",
                    SyncMode::Pull => "Intégrer",
                    _ => "Récupérer",
                }
            }
            Form::AddToolchain => "Activer",
            Form::GoToLine => "Aller",
            Form::Stash(_) => "Créer",
            Form::GitFilter | Form::BranchFilter | Form::StashFilter => "Chercher",
            Form::TrackBranch(..) => "Créer",
            Form::RenameBranch(..) => "Renommer",
            Form::Commit => "Commit",
            Form::Merge(_) => "Fusionner",
            Form::ThreadImport(import) => {
                let record = &import.record;
                let origin = if import.omitted {
                    "Texte seul. Les données internes et les pièces jointes sont ignorées."
                } else {
                    "Seuls les échanges de texte seront importés."
                };
                let excerpt = record.turns.first().map(|(question, _)| question.split_whitespace()
                    .take(18).collect::<Vec<_>>().join(" ").chars().take(105).collect::<String>()).unwrap_or_default();
                let count = record.turns.len();
                let unit = if count == 1 { "échange" } else { "échanges" };
                let accept = div().child(
                    button(cx, "import-thread", "check", "Importer", BLUE,
                        |workspace, window, cx| workspace.submit(window, cx))
                        .h(px(44.)),
                );
                #[cfg(target_env = "sim")]
                let accept = workspace_smoke::exchange_smoke::locate(accept);
                return prompt.flex().flex_col().gap_2()
                    .child(label(format!("{} · {count} {unit}", record.title)))
                    .child(div().id("import-summary").overflow_y_scroll().max_h(px(136.))
                        .whitespace_normal().child(format!("« {excerpt} »\n{origin} Un nouveau fil sera enregistré sur cet iPhone. Aucun envoi au modèle.")))
                    .child(row().child(accept));
            }
            Form::Bookmark(p) if p.clear => {
                prompt = prompt.child(div().px_2().py_1().whitespace_normal().child("Tous les signets de ce projet seront effacés sur cet iPhone."));
                "Effacer"
            }
            Form::Bookmark(_) => "Valider",
            Form::ThreadDelete(_, title) => {
                prompt = prompt.child(div().px_2().py_1().whitespace_normal().child(format!(
                    "Supprimer définitivement « {title} » et tous ses échanges sur cet iPhone ?"
                )));
                "Supprimer"
            }
            Form::ThreadFilter(_) => "Chercher",
            Form::ThreadName(..) => "Renommer",
            Form::Model | Form::Provider => "Valider",
            Form::Address => "Connexion",
            Form::Ex => {
                let Some(state) = self.ex.as_ref() else {
                    return prompt;
                };
                let mut bar = row()
                    .gap_1()
                    .child(div().px_1().text_color(rgb(BLUE)).child(":"));
                if let Some(position) = state.review_position() {
                    bar = bar.track_focus(&state.review_focus).child(label(position));
                    for (id, text, choice) in [
                        ("ex-yes", "Oui", ex::Choice::Yes),
                        ("ex-no", "Non", ex::Choice::No),
                        ("ex-all", "Tout", ex::Choice::All),
                    ] {
                        bar = bar.child(
                            button(cx, id, "", text, BLUE, move |w, window, cx| {
                                w.ex_choice(choice, window, cx)
                            })
                            .h(px(44.)),
                        );
                    }
                } else {
                    bar = bar.child(form_field(cx.theme()).child(self.input.clone()));
                    for (id, icon, older) in [
                        ("ex-older", "chevron_up", true),
                        ("ex-newer", "chevron_down", false),
                    ] {
                        bar = bar.child(
                            button(cx, id, icon, "", TEXT, move |w, window, cx| {
                                w.ex_history(older, window, cx)
                            })
                            .size(px(44.)),
                        );
                    }
                    bar = bar.child(
                        button(cx, "ex-submit", "check", "", BLUE, |w, window, cx| {
                            w.submit_return(window, cx)
                        })
                        .size(px(44.)),
                    );
                }
                return prompt.py_1().child(bar);
            }
            Form::ModalFind => {
                let Some(state) = self.modal_find.as_ref() else {
                    return prompt;
                };
                return prompt.py_1().child(
                    row()
                        .gap_1()
                        .child(
                            div()
                                .px_1()
                                .text_color(rgb(BLUE))
                                .child(if state.action.backwards { "?" } else { "/" }),
                        )
                        .child(form_field(cx.theme()).child(self.input.clone()))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .max_w(px(76.))
                                .truncate()
                                .child(state.position.clone()),
                        )
                        .child(
                            button(cx, "modal-confirm", "check", "", BLUE, |w, window, cx| {
                                w.submit_return(window, cx)
                            })
                            .size(px(44.)),
                        ),
                );
            }
            Form::Find => {
                use super::search::Command::*;
                use theme::ActiveTheme;
                let Some(tab) = self.tabs.get(self.active) else {
                    return prompt;
                };
                let f = &tab.find;
                let active = f.case || f.word || f.regex || f.scoped || f.replace;
                let mut bar = row()
                    .key_context("BufferSearchBar")
                    .gap_1()
                    .child(form_field(cx.theme()).child(self.input.clone()))
                    .child(
                        button(
                            cx,
                            "find-options",
                            if f.menu { "chevron_up" } else { "ellipsis" },
                            "",
                            if active || f.menu { BLUE } else { TEXT },
                            |w, window, cx| w.find_command(Menu, window, cx),
                        )
                        .size(px(44.))
                        .when(active, |b| b.bg(rgb(SELECT))),
                    );
                if let Some(search) = &self.search {
                    bar = bar.child(
                        div()
                            .flex_none()
                            .px_1()
                            .text_size(px(12.))
                            .max_w(px(84.))
                            .truncate()
                            .child(search.position()),
                    );
                }
                for (id, icon, direction) in [
                    ("find-previous", "chevron_left", search::Direction::Previous),
                    ("find-next", "chevron_right", search::Direction::Next),
                ] {
                    bar = bar.child(
                        button(cx, id, icon, "", BLUE, move |workspace, window, cx| {
                            if let Err(error) = workspace.navigate_find(direction, window, cx) {
                                workspace.message(error.to_string(), true, cx);
                            }
                        })
                        .size(px(44.)),
                    );
                }
                #[cfg(target_env = "sim")]
                if self.touch_test || std::env::var_os("ZED_IOS_RECOVERY_STAGE").is_some() {
                    bar = workspace_smoke::check_find_bar(bar);
                }
                prompt = prompt.py_1().flex().flex_col().child(bar);
                if f.menu {
                    let mut options = row().flex_wrap().text_size(px(13.));
                    for (id, label, on, action) in [
                        ("find-case", "Casse", f.case, Case),
                        ("find-word", "Mot entier", f.word, Word),
                        ("find-regex", ".*", f.regex, Regex),
                        ("find-scope", "Sélection", f.scoped, Scope),
                        ("find-replace", "Remplacer", f.replace, Replace),
                        ("find-select", "Tout sélectionner", false, SelectAll),
                    ] {
                        if id == "find-scope" && !f.has_selection() {
                            continue;
                        }
                        options = options.child(
                            button(
                                cx,
                                id,
                                "",
                                label,
                                if on { BLUE } else { TEXT },
                                move |w, window, cx| w.find_command(action, window, cx),
                            )
                            .h(px(44.))
                            .when(on, |b| b.bg(rgb(SELECT))),
                        );
                    }
                    for (id, glyph, action) in [
                        ("find-older", "chevron_up", Older),
                        ("find-newer", "chevron_down", Newer),
                    ] {
                        options = options.child(
                            button(cx, id, glyph, "", MUTED, move |w, window, cx| {
                                w.find_command(action, window, cx)
                            })
                            .size(px(44.)),
                        );
                    }
                    #[cfg(target_env = "sim")]
                    {
                        options = workspace_smoke::locate_find_options(options, f.has_selection());
                    }
                    prompt = prompt.child(options);
                }
                if f.replace
                    && let Some(field) = &f.replacement
                {
                    prompt = prompt.child(
                        row()
                            .key_context("BufferSearchBar in_replace")
                            .gap_1()
                            .text_size(px(13.))
                            .child(form_field(cx.theme()).child(field.clone()))
                            .child(
                                button(
                                    cx,
                                    "replace-next",
                                    "",
                                    "Remplacer",
                                    BLUE,
                                    |w, window, cx| w.find_command(Next, window, cx),
                                )
                                .h(px(44.)),
                            )
                            .child(
                                button(
                                    cx,
                                    "replace-all",
                                    "",
                                    "Tout remplacer",
                                    BLUE,
                                    |w, window, cx| w.find_command(All, window, cx),
                                )
                                .h(px(44.)),
                            ),
                    );
                }
                return prompt
                    .on_action(
                        cx.listener(|w, _: &search::ToggleCaseSensitive, window, cx| {
                            w.find_command(Case, window, cx)
                        }),
                    )
                    .on_action(cx.listener(|w, _: &search::ToggleRegex, window, cx| {
                        w.find_command(Regex, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::ToggleWholeWord, window, cx| {
                        w.find_command(Word, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::ToggleSelection, window, cx| {
                        w.find_command(Scope, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::ToggleReplace, window, cx| {
                        w.find_command(Replace, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::ReplaceNext, window, cx| {
                        w.find_command(Next, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::ReplaceAll, window, cx| {
                        w.find_command(All, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::SelectAllMatches, window, cx| {
                        w.find_command(SelectAll, window, cx)
                    }))
                    .on_action(
                        cx.listener(|w, _: &search::PreviousHistoryQuery, window, cx| {
                            w.find_command(Older, window, cx)
                        }),
                    )
                    .on_action(cx.listener(|w, _: &search::NextHistoryQuery, window, cx| {
                        w.find_command(Newer, window, cx)
                    }))
                    .on_action(cx.listener(|w, _: &search::FocusSearch, window, cx| {
                        window.focus(&w.input.focus_handle(cx), cx)
                    }))
                    .on_action(cx.listener(
                        |w, _: &zed_actions::buffer_search::Dismiss, window, cx| {
                            w.dismiss(window, cx)
                        },
                    ))
                    .on_action(
                        cx.listener(|w, _: &search::SelectPreviousMatch, window, cx| {
                            if let Err(e) = w.navigate_find(search::Direction::Previous, window, cx)
                            {
                                w.message(e.to_string(), true, cx);
                            }
                        }),
                    )
                    .on_action(cx.listener(|w, _: &search::SelectNextMatch, window, cx| {
                        if let Err(e) = w.navigate_find(search::Direction::Next, window, cx) {
                            w.message(e.to_string(), true, cx);
                        }
                    }));
            }
            Form::ProjectReplace => {
                if self.project_find.query.regex {
                    prompt = prompt.child(
                        div()
                            .px_2()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child("Groupes capturés · $1, $2 ou ${nom}. $$ insère un dollar."),
                    );
                }
                "Aperçu"
            }
            Form::ProjectFilter => {
                prompt=prompt.child(div().px_2().text_size(px(11.)).text_color(rgb(MUTED)).child("Séparez par des virgules. ! exclut un chemin. Videz pour tout inclure."));
                "Valider"
            }
            Form::ProjectFind(action) if action.replace_enabled => "Suivant",
            Form::ExtensionVersion | Form::Extensions | Form::ProjectFind(_) => "Chercher",
            Form::Copy
                if self.tabs.get(self.active).is_some_and(|tab| {
                    tab.dirty && matches!(tab.line_endings, LineEndings::Mixed)
                }) =>
            {
                "Copier en LF"
            }
            Form::Download(_) => "Télécharger",
            Form::RenameEntry(_) => "Renommer",
            Form::Draft(..) => "Enregistrer",
            Form::Copy => "Copier",
            _ => "Créer",
        };
        if matches!(form, Form::Copy | Form::Draft(..)) {
            prompt = prompt.child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .id("copy-folder")
                            .flex_1()
                            .min_w_0()
                            .overflow_x_scroll()
                            .whitespace_nowrap()
                            .child(self.copy_destination()),
                    )
                    .child(button(
                        cx,
                        "choose-folder",
                        "folder",
                        "Fichiers",
                        BLUE,
                        |workspace, window, cx| {
                            workspace.panel = Panel::Files;
                            workspace.sidebar = true;
                            workspace.compact_panel = true;
                            workspace.dismiss(window, cx);
                        },
                    )),
            );
        }
        let mut bar = row().gap_2();
        if !matches!(
            form,
            Form::Trust(..) | Form::Close(..) | Form::ThreadDelete(..) | Form::Bookmark(bookmarks::Prompt{clear:true,..})
        ) {
            use theme::ActiveTheme;
            bar = bar.child(form_field(cx.theme()).child(self.input.clone()));
        }
        prompt.child(bar.child(button(
            cx,
            "ok",
            "check",
            confirm,
            BLUE,
            |workspace, window, cx| workspace.submit(window, cx),
        )))
    }
    fn navigation(
        &self,
        width: Option<gpui::Pixels>,
        visible: bool,
        short: bool,
        cx: &Cx,
    ) -> gpui::Div {
        let mut strip = div().flex().flex_none().items_center().bg(rgb(PANEL));
        strip = if let Some(width) = width {
            strip
                .flex_col()
                .w(width)
                .gap(px(if short { 3. } else { 8. }))
        } else {
            strip.h(px(60.)).justify_around()
        };
        for (page, id, glyph, text) in [
            (Panel::Projects, "projects", "folder", "Projets"),
            (Panel::Files, "files", "file_tree", "Fichiers"),
            (Panel::Git, "git", "git_branch", "Git"),
            (Panel::Agent, "agent", "zed_agent", "Agent"),
            (Panel::Extensions, "extensions", "blocks", "Extensions"),
            (Panel::Servers, "servers", "server", "SSH"),
            (Panel::Tasks, "tasks", "play_outlined", "Tâches"),
            (Panel::Actions, "actions", "command", "Actions"),
        ] {
            if (matches!(page, Panel::Files | Panel::Git) && self.project.is_none())
                || (page == Panel::Tasks && (!self.tabs.is_empty() || self.project.is_none()))
                || (page == Panel::Actions && self.tabs.is_empty())
            {
                continue;
            }
            let selected = visible
                && if matches!(self.form, Some(Form::Recents)) {
                    page == Panel::Projects
                } else {
                    self.panel == page || matches!(self.panel,Panel::Search|Panel::Outline) && page == Panel::Files
                };
            strip = strip.child(
                div()
                    .id(id)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .gap_1()
                    .min_w_0()
                    .w(px(if width.is_none() { 60. } else { 68. }))
                    .h(px(if short { 48. } else { 54. }))
                    .text_size(px(11.))
                    .text_color(rgb(if selected { BLUE } else { MUTED }))
                    .when(selected, |element| element.bg(rgb(SELECT)))
                    .child(icon(glyph, if selected { BLUE } else { TEXT }))
                    .child(div().truncate().child(text))
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        if page == Panel::Tasks {
                            workspace.open_jobs(&zed_actions::Spawn::modal(), window, cx);
                        } else {
                            workspace.toggle(page, window, cx)
                        }
                    })),
            );
        }
        if let Some(width) = width {
            // Reserve the clock and radios outside the scrollable area so a
            // swipe never moves a command under the system status indicators.
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(width)
                .pt(px(if short { 160. } else { 166. }))
                .bg(rgb(PANEL))
                .child(
                    div()
                        .id("duo-rail")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(strip),
                )
        } else {
            strip
        }
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        if let Some(sheet) = &self.snippet_sheet {
            if let Some(commands) = EditorCommands::for_window(window) {
                commands.update(None, 0, false, false, cx);
            }
            let safe = window.insets().safe_area;
            return self
                .snippets_view(sheet, cx)
                .pt(safe.top)
                .pl(safe.left)
                .pr(safe.right)
                .pb(safe.bottom.max(keyboard_area(window)));
        }
        if let Some(picture) = self.picture.as_mut() {
            if let Some(commands) = EditorCommands::for_window(window) {
                commands.update(None, 0, false, false, cx);
            }
            return picture.render(window, cx);
        }
        self.reconcile_markdown(window, cx);
        self.reconcile_embedded(window, cx);
        self.prepare_palette(window, cx);
        let safe = window.insets().safe_area;
        let keyboard = keyboard_area(window);
        let width = window.viewport_size().width - safe.left - safe.right;
        let height = window.viewport_size().height - safe.top - safe.bottom.max(keyboard);
        if let Some(Form::Download(plan))=&self.form {
            if let Some(commands)=EditorCommands::for_window(window){ commands.update(None,0,false,false,cx); }
            return self.download_sheet(plan,cx)
                .pt(safe.top).pl(safe.left).pr(safe.right).pb(safe.bottom.max(keyboard));
        }
        if let Some(form @ (Form::CloneUrl | Form::CloneName(_) | Form::CloneConfirm(..))) =
            &self.form
        {
            if let Some(commands) = EditorCommands::for_window(window) {
                commands.update(None, 0, false, false, cx);
            }
            return self
                .clone_sheet(form, height, cx)
                .pt(safe.top)
                .pl(safe.left)
                .pr(safe.right)
                .pb(safe.bottom.max(keyboard));
        }
        let wide = self.wide_layout(window);
        let closing = matches!(
            self.form,
            Some(Form::Close(..) | Form::Trash(..) | Form::TrashList(_))
        );
        let show_panel = if wide {
            self.sidebar
        } else {
            !matches!(self.form, Some(Form::Close(..)))
                && (self.compact_panel || self.tabs.is_empty())
        };
        self.sync_outline(show_panel,window,cx);
        let rail = safe.left.max(safe.right) >= px(70.) && height >= px(320.);
        let top_nav = !rail && safe.top >= px(64.) && width >= px(535.);
        if rail || top_nav {
            self.menu_open = false;
        }
        let left_rail = rail && safe.left > safe.right;
        let right_rail = rail && !left_rail;
        let compact = height < px(385.);
        let tabs_hidden = height < px(290.) || (self.form.is_some() && compact);
        let header_height = px(if compact { 40. } else { 46. });
        let show_keys = keyboard > safe.bottom + px(60.);
        let file_visible = self.file_visible(window);
        if !file_visible {
            self.file_menu_open = false;
        }
        if let Some(commands) = EditorCommands::for_window(window) {
            let document = self
                .tabs
                .get(self.active)
                .filter(|_| self.accepts_editor_commands(window, cx));
            let filter = self.palette_target(window, cx);
            commands.update(
                document,
                filter,
                self.tab_picker.is_some(),
                matches!(self.form, Some(Form::QuickOpen)),
                cx,
            );
        }
        // The compact panel replaced the editor in the dispatch tree. Target
        // the original editor only once it has been painted again.
        if let Some((editor, action)) = self.pending_command.take()
            && file_visible
            && self
                .tabs
                .get(self.active)
                .is_some_and(|tab| tab.editor == editor)
        {
            window.on_next_frame(move |window, cx| {
                let focus = editor.focus_handle(cx);
                if focus.is_focused(window)
                    && window.is_action_available_in(action.as_ref(), &focus, cx)
                {
                    focus.dispatch_action(action.as_ref(), window, cx);
                }
            });
        }
        let mut top = row()
            .flex_none()
            .h(header_height)
            .pl(px(14.))
            .pr_2()
            .bg(rgb(TITLE))
            .border_b_1()
            .border_color(rgb(LINE));
        if !rail && !top_nav && self.composer.is_none() {
            top = top.child(button(
                cx,
                "menu",
                if self.menu_open { "close" } else { "menu" },
                "",
                TEXT,
                |workspace, window, cx| {
                    workspace.menu_open = !workspace.menu_open;
                    window.dismiss_virtual_keyboard();
                    cx.notify();
                },
            ));
        }
        if self.form.is_none() && !wide && show_panel && !self.tabs.is_empty() {
            top = top.child(button(
                cx,
                "back-editor",
                "arrow_left",
                "Éditeur",
                BLUE,
                |workspace, window, cx| {
                    workspace.compact_panel = false;
                    workspace.menu_open = false;
                    workspace.focus(window, cx);
                    cx.notify();
                },
            ));
        }
        top = top.child(
            row()
                .pl_2()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(icon(
                    if matches!(self.form, Some(Form::Find | Form::ModalFind)) {
                        "magnifying_glass"
                    } else if matches!(self.project, Some(Project::Server(_))) {
                        "server"
                    } else {
                        "folder_open"
                    },
                    BLUE,
                ))
                .child(label(self.header_title(tabs_hidden, file_visible))),
        );
        if self.form.is_some() && !closing {
            top = top.child(button(
                cx,
                "cancel-form",
                "",
                if self.continuing_thread() { "Annuler" } else if self.picking_context() { "Terminé" } else if matches!(self.form, Some(Form::Find | Form::ActionFilter)) {
                    "Fermer"
                } else {
                    "Annuler"
                },
                BLUE,
                |workspace, window, cx| if workspace.picking_context(){ workspace.open_context(false,window,cx) }else{workspace.dismiss(window, cx)},
            ));
        }
        if let Some(tab) = self.tabs.get(self.active)
            && file_visible
        {
            top = top
                .child(button(
                    cx,
                    "search",
                    "magnifying_glass",
                    if width >= px(540.) { "Chercher" } else { "" },
                    TEXT,
                    |workspace, window, cx| workspace.present(Form::Find, window, cx),
                ))
                .child(button(
                    cx,
                    "write",
                    if tab.dirty { "download" } else { "check" },
                    if width >= px(540.) { "Enregistrer" } else { "" },
                    if tab.dirty && !self.busy { BLUE } else { MUTED },
                    |workspace, window, cx| workspace.save(window, cx),
                ));
        }
        let inline_notice =
            self.cloning.is_none() && !self.error && width >= px(800.) && self.form.is_none();
        if !self.notice.is_empty() && inline_notice {
            top = top.child(
                div()
                    .px_2()
                    .max_w(px(220.))
                    .truncate()
                    .text_color(rgb(BLUE))
                    .child(self.notice.clone()),
            );
        }
        if file_visible && let Some(tab) = self.tabs.get(self.active) {
            if (tabs_hidden || self.tabs_in_panes())
                && let Some(mode) = vim::ios_mode(tab.editor.read(cx), cx)
            {
                top = top.child(self.mode_button(mode, cx));
            }
            let language = if tab.notebook.as_ref().is_some_and(|n| !n.raw) {
                SharedString::from("Notebook")
            } else if self.embedded_kind().is_some() {
                SharedString::from(languages::suffix(&tab.path).to_ascii_uppercase())
            } else {
                tab.language_name()
            };
            let color = if self.file_menu_open { BLUE } else { TEXT };
            top = top.child(
                row()
                    .id("file-menu")
                    .px_2()
                    .gap_1()
                    .h(px(40.))
                    .flex_none()
                    .rounded_md()
                    .when(self.file_menu_open, |element| element.bg(rgb(SELECT)))
                    .text_color(rgb(color))
                    .child(language)
                    .child(icon(
                        if self.file_menu_open {
                            "chevron_up"
                        } else {
                            "chevron_down"
                        },
                        color,
                    ))
                    .on_click(cx.listener(|workspace, _, _, cx| {
                        workspace.menu_open = false;
                        workspace.submenu = Menu::File;
                        workspace.file_menu_open = !workspace.file_menu_open;
                        cx.notify();
                    })),
            );
        }
        let mut center = div().flex().flex_1().min_h_0();
        // Compact panels replace the editor. Keep a non-text dispatch target
        // in compact mode. A side-by-side diff only takes keyboard focus
        // on explicit review, allowing the user to return to the editor.
        let reviewing = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.thread.proposal.is_some());
        let thread = self.tabs.get(self.active).map(|t| &t.thread);
        let output = thread.and_then(|t| t.output.as_ref());
        let searching = output.is_some_and(|o| o.searching);
        let reading = output.is_some();
        let field_focused =
            output.is_some_and(|o| o.searching && o.field.focus_handle(cx).is_focused(window));
        let readable = thread.is_some_and(|t| t.can_read());
        let agent_panel = show_panel
            && self.form.is_none()
            && self.panel == Panel::Agent
            && (!wide
                || field_focused
                || thread.is_some_and(|t| t.profiles.is_some() || t.menu.is_some())
                || self.agent_focus.is_focused(window));
        let focus_git_panel = show_panel
            && (!wide || self.tabs.is_empty() || self.git_focus.is_focused(window))
            && self.form.is_none()
            && self.panel == Panel::Git;
        let compact_debug = show_panel
            && !wide
            && self.form.is_none()
            && matches!(self.panel, Panel::Debug | Panel::Repl);
        let environment = show_panel && self.form.is_none() && self.panel == Panel::Environments;
        if self.picking_context() {
            if !self.mentions().is_some_and(|p| matches!(p.page,thread_mention::Page::List(_)) && p.field.focus_handle(cx).is_focused(window)){
                window.focus(&self.agent_focus, cx);
            }
        } else if environment && !wide {
            if !self.environment_focus.is_focused(window) {
                window.focus(&self.environment_focus, cx)
            }
        } else if compact_debug {
            if !self.debug_focus.is_focused(window) {
                window.focus(&self.debug_focus, cx)
            }
        } else if focus_git_panel {
            if !self.git_focus.is_focused(window) {
                window.focus(&self.git_focus, cx);
            }
        } else if agent_panel {
            if !field_focused && !self.agent_focus.is_focused(window) {
                window.focus(&self.agent_focus, cx);
            }
        } else if field_focused
            || self.agent_focus.is_focused(window)
            || self.git_focus.is_focused(window)
            || self.debug_focus.is_focused(window)
            || (!environment && self.environment_focus.is_focused(window))
        {
            self.focus(window, cx);
        }
        if show_panel {
            let panel = self
                .panel_view(wide, window, cx)
                .when(environment, |p| {
                    p.track_focus(&self.environment_focus)
                        .key_context("DuoToolchain")
                        .on_key_down(cx.listener(|w, e: &gpui::KeyDownEvent, win, cx| {
                            let key = e.keystroke.key.as_str();
                            if e.keystroke.modifiers == gpui::Modifiers::default()
                                && matches!(key, "up" | "down" | "enter" | "escape" | "backspace")
                            {
                                cx.stop_propagation();
                                if let Err(e) = w.environment_key(key, win, cx) {
                                    w.message(format!("{e:#}"), true, cx);
                                }
                            }
                        }))
                })
                .when(compact_debug, |p| {
                    p.track_focus(&self.debug_focus)
                        .key_context(if self.panel == Panel::Repl {
                            "DuoRepl"
                        } else {
                            "DuoDebug"
                        })
                })
                .when(self.panel == Panel::Git && self.form.is_none(), |p| {
                    let p = p.track_focus(&self.git_focus)
                        .on_mouse_down(MouseButton::Left, cx.listener(|w, _, win, cx| {
                            win.focus(&w.git_focus, cx);
                            win.dismiss_virtual_keyboard();
                        }));
                    if let Some(page)=self.stash_page() {
                        return stash_view::picker(p,true,page.query.selected.is_some(),self.stash.pending.is_some() || self.stash.creating,cx);
                    }
                    if self.git_report.as_ref().and_then(|r|r.picker.as_ref()).is_some_and(|p|!p.query.compare) {
                        return stash_view::picker(p,false,false,false,cx);
                    }
                    let p = git_tabs::listen(p, cx);
                    if let Some(page) = self.git_report.as_ref().and_then(|r| r.log.as_ref()) {
                        git_graph::listen(p, page, self.graph.picking.is_some(), cx)
                    } else if self.git_report.as_ref().is_some_and(|r| r.comparison.is_some()) {
                        comparison_view::listen(p, cx).key_context("DuoGit comparison")
                    } else if self.git_changes_visible() {
                        git_panel::listen(p, cx).key_context(if self.git_options { "DuoGit" } else { "DuoGit changes" })
                    } else {
                        p.key_context("DuoGit")
                    }
                });
            let decision = self
                .tabs
                .get(self.active)
                .and_then(|t| t.thread.pending.as_ref()?.permission.as_ref());
            center = center.child(panel.when(agent_panel, |p| {
                agent_thinking::listen(queue_view::listen(p,cx),cx).when(readable, |p| thread_search::listen(p, cx, searching))
                    .track_focus(&self.agent_focus)
                    .key_context(if searching {
                        "DuoAgent DuoThreadSearch"
                    } else if reading {
                        "DuoAgent DuoTranscript"
                    } else if reviewing {
                        "DuoAgent DuoAgentDiff"
                    } else {
                        "DuoAgent"
                    })
                    .on_action(cx.listener(|w, _: &thread_history::CycleModeSelector, win, cx| {
                        w.profile_op(agent_profiles::Op::Cycle, win, cx)
                    }))
                    .on_action(cx.listener(|w, _: &zed_actions::agent::Keep, win, cx| {
                        w.review_command("agent::Keep", win, cx)
                    }))
                    .on_action(cx.listener(|w, _: &zed_actions::agent::Reject, win, cx| {
                        w.review_command("agent::Reject", win, cx)
                    }))
                    .on_action(cx.listener(|w, _: &zed_actions::agent::KeepAll, win, cx| {
                        w.review_command("agent::KeepAll", win, cx)
                    }))
                    .on_action(
                        cx.listener(|w, _: &zed_actions::agent::RejectAll, win, cx| {
                            w.review_command("agent::RejectAll", win, cx)
                        }),
                    )
                    .on_action(
                        cx.listener(|w, _: &zed_actions::agent::UndoLastReject, win, cx| {
                            w.review_command("agent::UndoLastReject", win, cx)
                        }),
                    )
                    .on_action(cx.listener(
                        |w, _: &agent_profiles::ToggleProfileSelector, win, cx| {
                            let open = w
                                .tabs
                                .get(w.active)
                                .is_some_and(|t| t.thread.profiles.is_some());
                            w.profile_op(
                                if open {
                                    agent_profiles::Op::Close
                                } else {
                                    agent_profiles::Op::Open
                                },
                                win,
                                cx,
                            )
                        },
                    ))
                    .on_action(
                        cx.listener(|w, a: &agent_profiles::ManageProfiles, win, cx| {
                            w.profile_op(
                                agent_profiles::Op::Manage(
                                    a.customize_tools.clone().unwrap_or_default(),
                                ),
                                win,
                                cx,
                            )
                        }),
                    )
                    .on_key_down(cx.listener(|w, e: &gpui::KeyDownEvent, win, cx| {
                        if e.keystroke.modifiers != gpui::Modifiers::default() {
                            return;
                        }
                        let Some(picker) = w
                            .tabs
                            .get(w.active)
                            .and_then(|t| t.thread.profiles.as_ref())
                        else {
                            return;
                        };
                        use agent_profiles::{Op, Picker};
                        let op = match (picker, e.keystroke.key.as_str()) {
                            (Picker::Select(_), "down") => Op::Navigate(1),
                            (Picker::Select(_), "up") => Op::Navigate(-1),
                            (Picker::Select(_), "enter") => Op::Confirm,
                            (Picker::Select(_), "escape") => Op::Close,
                            (Picker::Manage { .. }, "escape") => Op::Open,
                            _ => return,
                        };
                        cx.stop_propagation();
                        w.profile_op(op, win, cx)
                    }))
                    .when_some(decision, |d, a| {
                        let id = a.id;
                        let ready = matches!(a.state, agent_access::State::Ready { .. });
                        d.key_context(if ready {
                            "AgentPreview"
                        } else {
                            "AgentRequest"
                        })
                        .on_action(cx.listener(move |w, _: &agent_access::RejectOnce, _, cx| {
                            w.decide_tool(id, false, cx)
                        }))
                        .when(ready, |d| {
                            d.on_action(cx.listener(
                                move |w, _: &agent_access::AllowOnce, _, cx| {
                                    w.decide_tool(id, true, cx)
                                },
                            ))
                        })
                    })
            }));
        }
        if wide && let Some(preview) = self.switcher_preview(cx) {
            center = center.child(preview);
        } else if let Some((page, report)) = self.split_review(wide) {
            center = center.child(self.review_body(page, report, true, cx));
        } else if wide || !show_panel {
            center = center.child(self.editor_view(
                width
                    - if wide && show_panel {
                        self.panel_width()
                    } else {
                        px(0.)
                    },
                show_keys && self.form.is_none(),
                tabs_hidden,
                window,
                cx,
            ));
        }
        // With top navigation this is a vertical flex child. A long sidebar
        // must scroll inside it instead of stretching it to the list height.
        let mut surface = div().flex().flex_col().flex_1().min_w_0().min_h_0().child(top);
        if !rail && !top_nav && self.menu_open {
            surface = surface.child(self.navigation(None, show_panel, false, cx));
        }
        let filtering = matches!(
            self.form,
            Some(
                Form::ActionFilter | Form::Recents | Form::SwitchTabs | Form::QuickOpen | Form::Symbols | Form::Rename
            )
        );
        let message_full = self.composer.as_ref().is_some_and(|s|s.expanded || compact);
        if !closing && !filtering && !self.picking_context() && let Some(form) = &self.form {
            surface = surface.child(if form.composing() {
                self.composer_view(form, compact, cx)
            } else if matches!(form, Form::GitFilter) {
                git_graph::search_keys(self.form_view(form, cx), cx)
            } else {
                self.form_view(form, cx)
            });
        }
        if self.cloning.is_some() || (!self.notice.is_empty() && !inline_notice) {
            surface = surface.child(self.notice_view(height, cx));
        }
        if self.form.is_some() && !closing && (!filtering || wide) {
            // Keep the search target and source panel visible without allowing
            // a background tap to change the destination of an open form.
            let browsing_actions = wide
                && show_panel
                && (matches!(
                    self.form,
                    Some(Form::Recents | Form::SwitchTabs | Form::QuickOpen | Form::Symbols | Form::Rename)
                ) || self.panel == Panel::Actions
                    && matches!(self.form, Some(Form::Find | Form::ActionFilter)));
            center = center.relative().child(
                div()
                    .absolute()
                    .inset_0()
                    .when(browsing_actions, |overlay| overlay.left(self.panel_width()))
                    .occlude(),
            );
        }
        if self.picking_context() {
            surface = surface.child(self.context_view(cx));
        } else if !message_full {
            surface = surface.child(center);
        }

        if top_nav {
            surface = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    row()
                        .h(safe.top)
                        .flex_none()
                        .pl_4()
                        .child(self.navigation(None, show_panel, false, cx).w(px(465.))),
                )
                .child(surface);
        }
        div()
            .size_full()
            .flex()
            .bg(rgb(PANEL))
            .text_size(px(14.))
            .text_color(rgb(TEXT))
            .pt(if top_nav { px(0.) } else { safe.top })
            .pb(safe.bottom.max(keyboard))
            .capture_action(cx.listener(
                |w, _: &zed_actions::assistant::ToggleFocus, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.toggle(Panel::Agent, window, cx)
                    } else {
                        cx.propagate()
                    }
                },
            ))
            .when(self.tabs.get(self.active).is_some(), |d| {
                let d = tab_switcher::actions(d, self.tab_picker.is_some(), cx);
                predictions::actions(panes::actions(d, cx), cx)
                    .capture_action(cx.listener(
                        |w, _: &zed_actions::agent::OpenAgentDiff, win, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.review_command("agent::OpenAgentDiff", win, cx);
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(|w, action: &zed_actions::Extensions, win, cx| {
                cx.stop_propagation();
                w.open_extensions(action, win, cx)
            }))
            .capture_action(cx.listener(|w, _: &market::CopyInstalledExtensionsIntoClipboard, _, cx| {
                cx.stop_propagation();
                w.copy_extensions(cx)
            }))
            .capture_action(cx.listener(|w, _: &market::ReloadExtensions, _, cx| {
                cx.stop_propagation();
                w.reload_extensions(cx)
            }))
            .capture_action(cx.listener(|w, _: &zed_actions::agent::AddSelectionToThread, win, cx| {
                cx.stop_propagation();
                w.open_context(true, win, cx)
            }))
            .capture_action(cx.listener(|w, _: &context_picker::OpenAddContextMenu, win, cx| {
                cx.stop_propagation();
                w.open_context(false, win, cx)
            }))
            .capture_action(cx.listener(|w, action: &thread_mention::NewNativeAgentThreadFromSummary, window, cx| {
                if w.form.is_none() {
                    cx.stop_propagation();
                    w.continue_thread(action.from_session_id.clone(),window,cx);
                }else{cx.propagate()}
            }))
            .capture_action(cx.listener(|w, _: &thread_history::ToggleNewThreadMenu, window, cx| {
                if w.form.is_none() {
                    cx.stop_propagation();
                    w.toggle_thread_menu(agent::ThreadMenu::New,window,cx);
                }else{cx.propagate()}
            }))
            .capture_action(cx.listener(|w, _: &thread_history::NewThread, window, cx| {
                cx.stop_propagation();
                if w.form.is_none() {
                    w.thread_command("thread-new",window,cx)
                }
            }))
                    .capture_action(cx.listener(
                        |w, _: &thread_history::ToggleThreadHistory, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.thread_command("thread-history", window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &zed_actions::agents_sidebar::FocusSidebarFilter, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.thread_command("thread-filter", window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &thread_history::RenameSelectedThread, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.thread_command("thread-name", window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &thread_history::ArchiveSelectedThread, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.thread_command("thread-archive", window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &thread_history::OpenActiveThreadAsMarkdown, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.open_thread_markdown(window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(|w, _: &thread_history::LoadThreadFromClipboard, window, cx| {
                        if w.form.is_none() {
                            cx.stop_propagation();
                            w.thread_command("thread-import",window,cx);
                        } else { cx.propagate(); }
                    }))
                    .capture_action(cx.listener(|w, _: &thread_history::ToggleOptionsMenu, window, cx| {
                        if w.form.is_none() {
                            cx.stop_propagation();
                            w.toggle_thread_options(window,cx);
                        } else { cx.propagate(); }
                    }))
                    .capture_action(cx.listener(
                        |w, _: &thread_history::CopyThreadToClipboard, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.thread_command("thread-copy", window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &thread_history::RemoveSelectedThread, window, cx| {
                            if w.form.is_none() {
                                cx.stop_propagation();
                                w.thread_command("thread-delete", window, cx)
                            } else {
                                cx.propagate()
                            }
                        },
                    ))
            })
            .capture_action(cx.listener(|w, _: &git::Clone, window, cx| {
                if w.form.is_none() {
                    cx.stop_propagation();
                    w.begin_clone(window, cx)
                } else {
                    cx.propagate()
                }
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::GoToHunk, window, cx| {
                if w.accepts_editor_commands(window, cx) && w.tabs[w.active].conflicts.is_some() {
                    cx.stop_propagation();
                    w.jump_conflict(true, window, cx)
                }
            }))
            .capture_action(
                cx.listener(|w, _: &editor::actions::GoToPreviousHunk, window, cx| {
                    if w.accepts_editor_commands(window, cx) && w.tabs[w.active].conflicts.is_some()
                    {
                        cx.stop_propagation();
                        w.jump_conflict(false, window, cx)
                    }
                }),
            )
            .when(self.git_supported(), |d| {
                stash_view::bind(d,cx).capture_action(cx.listener(|w, _: &git_tabs::Toggle, window, cx| {
                    cx.stop_propagation();
                    w.toggle_git_panel(window,cx)
                }))
                .capture_action(cx.listener(|w, _: &git_tabs::ShowBranchChanges, window, cx| {
                    cx.stop_propagation();
                    w.git_target(git_tabs::Target::Branch,window,cx)
                }))
                .capture_action(cx.listener(|w, _: &git_tabs::ShowUncommittedChanges, window, cx| {
                    cx.stop_propagation();
                    w.git_target(git_tabs::Target::Working,window,cx)
                }))
                .capture_action(cx.listener(|w, _: &git_tabs::CompareAgainstBase, window, cx| {
                    cx.stop_propagation();
                    w.git_target(git_tabs::Target::ChooseBase,window,cx)
                }))
                .capture_action(cx.listener(|w, _: &git::Commit, window, cx| {
                    if w.form.is_none()
                        && w.panel == Panel::Git
                        && w.git_report.is_some()
                        && (if w.wide_layout(window) {
                            w.sidebar
                        } else {
                            w.compact_panel
                        })
                    {
                        cx.stop_propagation();
                        w.prompt_commit(window, cx);
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::Init, window, cx| {
                    if w.form.is_some() {
                        cx.propagate();
                        return;
                    }
                    cx.stop_propagation();
                    w.initialize_git(window, cx);
                }))
                .capture_action(cx.listener(|w, _: &git::OpenModifiedFiles, window, cx| {
                    if w.form.is_some() {
                        cx.propagate();
                        return;
                    }
                    cx.stop_propagation();
                    w.open_modified_files(window, cx);
                }))
                .when(show_panel && self.panel == Panel::Git && self.form.is_none(), |d| {
                    let Some(report) = &self.git_report else { return d };
                    if git_documents::selected_file(report, true).is_some() {
                        d.capture_action(cx.listener(|w, _: &git_documents::OpenFileAtHead, window, cx| {
                            cx.stop_propagation();
                            w.open_git_document(true, window, cx);
                        }))
                    } else if git_documents::selected_file(report, false).is_some() {
                        d.capture_action(cx.listener(|w, _: &git::ViewFile, window, cx| {
                            cx.stop_propagation();
                            w.open_git_document(false, window, cx);
                        }))
                    } else { d }
                })
                .capture_action(cx.listener(|w, _: &git::StageAll, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.git_index_action("stage-all", window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::UnstageAll, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.git_index_action("unstage-all", window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::StageFile, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.git_index_action("stage-file", window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::UnstageFile, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.git_index_action("unstage-file", window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &comparison_view::Diff, window, cx| {
                    w.dispatch_comparison("git::Diff", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &comparison_view::DiffHead, window, cx| {
                    w.dispatch_comparison("git::DiffHead", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &comparison_view::DiffBranch, window, cx| {
                    w.dispatch_comparison("git::DiffBranch", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &comparison_view::ToggleDiffBase, window, cx| {
                    w.dispatch_comparison("git::ToggleDiffBase", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &comparison_view::CompareWithBranch, window, cx| {
                    w.dispatch_comparison("git::CompareWithBranch", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &comparison_view::Add, window, cx| {
                    w.dispatch_comparison("git::DiffHead", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &zed_actions::git::ViewUncommittedChanges, window, cx| {
                    w.dispatch_comparison("git::DiffHead", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &zed_actions::git::ViewStagedChanges, window, cx| {
                    w.dispatch_comparison("git::ViewStagedChanges", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &zed_actions::git::ViewUnstagedChanges, window, cx| {
                    w.dispatch_comparison("git::ViewUnstagedChanges", window, cx)
                }))
                .capture_action(cx.listener(|w, _: &git::OpenFileDiff, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.git_index_action("file-diff", window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::Fetch, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.open_remotes(SyncMode::Fetch, false, window, cx);
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::FetchFrom, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.open_remotes(SyncMode::Fetch, false, window, cx);
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::Push, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.open_remotes(SyncMode::Push, false, window, cx);
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::PushTo, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.open_remotes(SyncMode::Push, false, window, cx);
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::Pull, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.open_remotes(SyncMode::Pull, false, window, cx);
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(
                    cx.listener(|w, _: &zed_actions::git::CreateRemote, window, cx| {
                        if w.form.is_none() {
                            cx.stop_propagation();
                            w.open_remotes(SyncMode::All, true, window, cx);
                        } else {
                            cx.propagate()
                        }
                    }),
                )
                .capture_action(cx.listener(|w, _: &zed_actions::git::Branch, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.branch_action(branch_switch::Intent::Open, window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &zed_actions::git::Switch, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.branch_action(branch_switch::Intent::Open, window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(
                    |w, _: &zed_actions::git::CheckoutBranch, window, cx| {
                        if w.form.is_none() {
                            cx.stop_propagation();
                            w.branch_action(branch_switch::Intent::Open, window, cx)
                        } else {
                            cx.propagate()
                        }
                    },
                ))
                .capture_action(cx.listener(|w, _: &git::CopyBranchName, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.branch_action(branch_switch::Intent::Copy, window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, action: &git::RenameBranch, window, cx| {
                    if w.form.is_none() {
                        cx.stop_propagation();
                        w.branch_action(
                            branch_switch::Intent::Rename(action.branch.clone()),
                            window,
                            cx,
                        )
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(|w, _: &git::Blame, window, cx| {
                    if w.accepts_editor_commands(window, cx) {
                        cx.stop_propagation();
                        w.blame_action(blame::Action::Gutter, window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(
                    |w, _: &editor::actions::ToggleGitBlameInline, window, cx| {
                        if w.accepts_editor_commands(window, cx) {
                            cx.stop_propagation();
                            w.blame_action(blame::Action::Inline, window, cx)
                        } else {
                            cx.propagate()
                        }
                    },
                ))
                .capture_action(
                    cx.listener(|w, _: &editor::actions::BlameHover, window, cx| {
                        if w.accepts_editor_commands(window, cx) {
                            cx.stop_propagation();
                            w.blame_action(blame::Action::Inspect, window, cx)
                        } else {
                            cx.propagate()
                        }
                    }),
                )
                .capture_action(cx.listener(
                    |w, _: &editor::actions::OpenGitBlameCommit, window, cx| {
                        if w.accepts_editor_commands(window, cx) {
                            cx.stop_propagation();
                            w.blame_action(blame::Action::Commit, window, cx)
                        } else {
                            cx.propagate()
                        }
                    },
                ))
                .capture_action(cx.listener(|w, _: &git::FileHistory, window, cx| {
                    if w.accepts_editor_commands(window, cx) {
                        cx.stop_propagation();
                        w.open_git_history(true, window, cx)
                    } else {
                        cx.propagate()
                    }
                }))
                .capture_action(cx.listener(
                    |w, _: &tools_view::git_log_view::Open, window, cx| {
                        if w.accepts_editor_commands(window, cx) {
                            cx.stop_propagation();
                            w.open_git_history(false, window, cx)
                        } else {
                            cx.propagate()
                        }
                    },
                ))
            })
            .when(
                self.panel == Panel::Git
                    && self.form.is_none()
                    && (if wide {
                        self.sidebar
                    } else {
                        self.compact_panel
                    })
                    && self.git_report.as_ref().is_some_and(|r| r.picker.is_some()),
                |d| {
                    d.capture_action(cx.listener(
                        |w, _: &tools_view::branch_view::ShowAllBranches, _, cx| {
                            cx.stop_propagation();
                            w.branch_scope(Some(source_control::branches::Scope::All), cx);
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &tools_view::branch_view::ShowLocalBranches, _, cx| {
                            cx.stop_propagation();
                            w.branch_scope(Some(source_control::branches::Scope::Local), cx);
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &tools_view::branch_view::ShowRemoteBranches, _, cx| {
                            cx.stop_propagation();
                            w.branch_scope(Some(source_control::branches::Scope::Remote), cx);
                        },
                    ))
                    .capture_action(cx.listener(
                        |w, _: &tools_view::branch_view::CycleBranchFilter, _, cx| {
                            cx.stop_propagation();
                            w.branch_scope(None, cx);
                        },
                    ))
                },
            )
            .when(
                self.panel == Panel::Git
                    && self.form.is_none()
                    && (if wide {
                        self.sidebar
                    } else {
                        self.compact_panel
                    })
                    && self
                        .git_report
                        .as_ref()
                        .is_some_and(|r| r.log.as_ref().is_some_and(|p| p.detail.is_none())),
                |d| {
                    d.capture_action(cx.listener(
                        |w, _: &tools_view::git_log_view::FocusSearch, window, cx| {
                            cx.stop_propagation();
                            w.present(Form::GitFilter, window, cx);
                        },
                    ))
                },
            )
            .when(
                self.panel == Panel::Git
                    && (if wide {
                        self.sidebar
                    } else {
                        self.compact_panel
                    })
                    && self
                        .git_report
                        .as_ref()
                        .is_some_and(|r| r.log.as_ref().is_some_and(|p| p.detail.is_some())),
                |d| {
                    d.capture_action(cx.listener(
                        |w, _: &tools_view::git_log_view::CopyCommitSha, _, cx| {
                            cx.stop_propagation();
                            w.copy_git_sha(cx);
                        },
                    ))
                },
            )
            .capture_action(
                cx.listener(|w, _: &snippets::ConfigureSnippets, window, cx| {
                    if w.accepts_editor_commands(window, cx) {
                        cx.stop_propagation();
                        w.show_snippets(window, cx)
                    } else {
                        cx.propagate()
                    }
                }),
            )
            .when(
                self.navigation_server().is_some() || self.local_tools_active(),
                |root| {
                    root.capture_action(cx.listener(
                        |w, _: &editor::actions::Format, window, cx| {
                            if w.accepts_editor_commands(window, cx) {
                                cx.stop_propagation();
                                w.navigate_symbol(Method::Formatting, window, cx);
                            } else {
                                cx.propagate();
                            }
                        },
                    ))
                },
            )
            .when(
                self.navigation_server()
                    .is_some_and(|s| s != "rust-analyzer"),
                |root| {
                    root.capture_action(cx.listener(
                        |w, _: &editor::actions::FormatSelections, window, cx| {
                            w.capture_navigation(Method::RangeFormatting, window, cx)
                        },
                    ))
                },
            )
            .when(self.navigation_server().is_some(), |root| {
                root.on_action(cx.listener(
                    |w, _: &editor::actions::ToggleAutoSignatureHelp, window, cx| {
                        if w.accepts_editor_commands(window, cx) {
                            w.toggle_signatures(window, cx);
                        } else {
                            cx.propagate();
                        }
                    },
                ))
            })
            .capture_action(cx.listener(|w, _: &editor::actions::Rename, window, cx| {
                w.capture_navigation(Method::Rename, window, cx)
            }))
            .capture_action(
                cx.listener(|w, _: &editor::actions::ConfirmRename, window, cx| {
                    if matches!(w.form, Some(Form::Rename)) {
                        cx.stop_propagation();
                        w.submit(window, cx)
                    } else {
                        cx.propagate()
                    }
                }),
            )
            .capture_action(cx.listener(|w, _: &Undo, window, cx| {
                if w.accepts_editor_commands(window, cx) && w.replay_rename(false, window, cx) {
                    cx.stop_propagation()
                } else {
                    cx.propagate()
                }
            }))
            .capture_action(cx.listener(|w, _: &Redo, window, cx| {
                if w.accepts_editor_commands(window, cx) && w.replay_rename(true, window, cx) {
                    cx.stop_propagation()
                } else {
                    cx.propagate()
                }
            }))
            .capture_action(
                cx.listener(|w, _: &editor::actions::GoToDefinition, window, cx| {
                    w.capture_navigation(Method::Definition, window, cx)
                }),
            )
            .capture_action(
                cx.listener(|w, _: &editor::actions::FindAllReferences, window, cx| {
                    w.capture_navigation(Method::References, window, cx)
                }),
            )
            .capture_action(cx.listener(
                |w, _: &editor::actions::GoToTypeDefinition, window, cx| {
                    w.capture_navigation(Method::TypeDefinition, window, cx)
                },
            ))
            .capture_action(cx.listener(
                |w, _: &editor::actions::GoToImplementation, window, cx| {
                    w.capture_navigation(Method::Implementation, window, cx)
                },
            ))
            .capture_action(cx.listener(|w, _: &editor::actions::ToggleBookmark, win, cx| {
                if w.accepts_editor_commands(win,cx) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Toggle,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::ToggleBookmarkWithLabel, win, cx| {
                if w.accepts_editor_commands(win,cx) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Name,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::EditBookmark, win, cx| {
                if w.accepts_editor_commands(win,cx) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Edit,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::GoToNextBookmark, win, cx| {
                if w.accepts_editor_commands(win,cx) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Next,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::GoToPreviousBookmark, win, cx| {
                if w.accepts_editor_commands(win,cx) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Previous,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &bookmarks::Toggle, win, cx| {
                if w.project.is_some() && (w.form.is_none() || w.browsing_marks()) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Find,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::ViewBookmarks, win, cx| {
                if w.project.is_some() && (w.form.is_none()) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::View,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &workspace::ClearBookmarks, win, cx| {
                if w.project.is_some() && (w.form.is_none()) {
                    cx.stop_propagation();
                    w.bookmark_action(bookmarks::Action::Clear,win,cx);
                } else { cx.propagate() }
            }))
            .capture_action(cx.listener(|w, _: &zed_actions::ShowIncomingCalls, win, cx| {
                w.capture_navigation(Method::IncomingCalls,win,cx)
            }))
            .capture_action(cx.listener(|w, _: &zed_actions::ShowOutgoingCalls, win, cx| {
                w.capture_navigation(Method::OutgoingCalls,win,cx)
            }))
            .capture_action(cx.listener(|w, _: &diagnostics::Deploy, win, cx| {
                if w.paired_diagnostics() && w.accepts_editor_commands(win,cx) {
                    cx.stop_propagation();
                    w.open_project_diagnostics(win,cx);
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(
                cx.listener(|w, _: &diagnostics::DeployCurrentFile, window, cx| {
                    w.capture_navigation(Method::Diagnostics, window, cx)
                }),
            )
            .capture_action(cx.listener(|w, _: &editor::actions::Hover, window, cx| {
                w.capture_navigation(Method::Hover, window, cx)
            }))
            .on_action(
                cx.listener(|w, _: &zed_actions::workspace::CopyPath, window, cx| {
                    w.copy_project_path(false, false, window, cx)
                }),
            )
            .on_action(cx.listener(
                |w, _: &zed_actions::workspace::CopyRelativePath, window, cx| {
                    w.copy_project_path(false, true, window, cx)
                },
            ))
            .on_action(cx.listener(|w, action: &workspace::SaveAll, window, cx| {
                if w.form.is_some() {
                    return;
                }
                match action.save_intent {
                    None | Some(workspace::SaveIntent::SaveAll) => w.save_all(window, cx),
                    Some(workspace::SaveIntent::Skip) => {}
                    _ => w.message("Mode d’enregistrement groupé non pris en charge", true, cx),
                }
            }))
            .when(
                self.settings.editing_mode != modal::EditingMode::Standard,
                |root| {
                    root.capture_action(cx.listener(|w, _: &vim::CountCommand, window, cx| {
                        cx.stop_propagation();
                        let count = vim::ios_tab_count(cx).unwrap_or(1);
                        w.open_ex(
                            if count > 1 {
                                format!(".,.+{}", count - 1)
                            } else {
                                ".".into()
                            },
                            window,
                            cx,
                        );
                    }))
                    .capture_action(cx.listener(|w, _: &vim::VisualCommand, window, cx| {
                        cx.stop_propagation();
                        w.open_ex("'<,'>".into(), window, cx);
                    }))
                    .on_action(cx.listener(Workspace::start_modal_find))
                    .on_action(cx.listener(|w, _: &vim::IosSearchSubmit, window, cx| {
                        if matches!(w.form, Some(Form::ModalFind)) {
                            w.submit_return(window, cx);
                        } else {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(|w, _: &vim::IosGoToTab, window, cx| {
                        w.modal_tab(true, window, cx)
                    }))
                    .on_action(cx.listener(
                        |w, _: &vim::IosGoToPreviousTab, window, cx| w.modal_tab(false, window, cx),
                    ))
                },
            )
            .on_action(cx.listener(|w, _: &vim::ToggleVimMode, window, cx| {
                w.toggle_modal(modal::EditingMode::Vim, window, cx)
            }))
            .on_action(cx.listener(|w, _: &vim::ToggleHelixMode, window, cx| {
                w.toggle_modal(modal::EditingMode::Helix, window, cx)
            }))
            .on_action(cx.listener(|w, action: &workspace::Save, window, cx| {
                if w.form.is_some() || w.tabs.is_empty() {
                    return;
                }
                match action.save_intent {
                    None | Some(workspace::SaveIntent::Save) => w.save(window, cx),
                    Some(workspace::SaveIntent::SaveWithoutFormat) => {
                        w.save_unformatted(None, window, cx)
                    }
                    Some(workspace::SaveIntent::SaveAs) => w.present(Form::Copy, window, cx),
                    Some(workspace::SaveIntent::SaveAll) => w.save_all(window, cx),
                    Some(workspace::SaveIntent::Skip) => {}
                    _ => w.message("Mode d’enregistrement non pris en charge", true, cx),
                }
            }))
            .on_action(cx.listener(|w, _: &language_selector::Toggle, window, cx| {
                w.select_document_option(document_selectors::Kind::Language, window, cx)
            }))
            .on_action(cx.listener(|w, _: &line_ending_selector::Toggle, window, cx| {
                w.select_document_option(document_selectors::Kind::Ending, window, cx)
            }))
            .on_action(cx.listener(|w, _: &workspace::SaveAs, window, cx| {
                if w.form.is_none() && !w.tabs.is_empty() {
                    w.present(Form::Copy, window, cx)
                }
            }))
            .on_action(
                cx.listener(|w, _: &workspace::SaveWithoutFormat, window, cx| {
                    if w.form.is_none() {
                        w.save_unformatted(None, window, cx)
                    }
                }),
            )
            .on_action(cx.listener(
                |w, a: &zed_actions::search::NewSearchInDirectory, window, cx| {
                    w.search_directory(a.directory.clone(), window, cx)
                },
            ))
            .on_action(
                cx.listener(|workspace, action: &workspace::DeploySearch, window, cx| {
                    workspace.deploy_search(action.clone(), window, cx)
                }),
            )
            .on_action(cx.listener(|w, _: &outline_panel::ToggleFocus, win, cx| {
                w.outline_command(outline_panel::Command::Focus,win,cx)
            }))
            .on_action(cx.listener(|w, _: &outline_panel::Toggle, win, cx| {
                w.outline_command(outline_panel::Command::Toggle,win,cx)
            }))
            .on_action(cx.listener(
                |workspace, _: &zed_actions::outline::ToggleOutline, window, cx| {
                    workspace.open_symbols(false, window, cx)
                },
            ))
            .on_action(cx.listener(
                |workspace, _: &workspace::ToggleProjectSymbols, window, cx| {
                    workspace.open_symbols(true, window, cx)
                },
            ))
            .on_action(
                cx.listener(|workspace, action: &finder::ToggleFileFinder, window, cx| {
                    workspace.open_finder(action, window, cx)
                }),
            )
            .on_action(cx.listener(
                |workspace, _: &editor::actions::ToggleGoToLine, window, cx| {
                    if workspace.form.is_none() && !workspace.tabs.is_empty() {
                        workspace.present(Form::GoToLine, window, cx);
                    }
                },
            ))
            .on_action(cx.listener(|workspace, _: &workspace::GoBack, window, cx| {
                workspace.navigate_history(true, window, cx)
            }))
            .on_action(
                cx.listener(|workspace, _: &workspace::GoForward, window, cx| {
                    workspace.navigate_history(false, window, cx)
                }),
            )
            .on_action(cx.listener(
                |w, _: &zed_actions::buffer_search::UseSelectionForFind, window, cx| {
                    w.use_selection_for_find(window, cx)
                },
            ))
            .on_action(cx.listener(|w, _: &search::SelectNextMatch, window, cx| {
                w.repeat_find(search::Direction::Next, window, cx)
            }))
            .on_action(
                cx.listener(|w, _: &search::SelectPreviousMatch, window, cx| {
                    w.repeat_find(search::Direction::Previous, window, cx)
                }),
            )
            .on_action(
                cx.listener(|w, a: &zed_actions::buffer_search::Deploy, window, cx| {
                    w.deploy_buffer_search(a, window, cx)
                }),
            )
            .on_action(cx.listener(
                |w, _: &zed_actions::buffer_search::DeployReplace, window, cx| {
                    w.deploy_buffer_search(
                        &zed_actions::buffer_search::Deploy::replace(),
                        window,
                        cx,
                    )
                },
            ))
            .on_action(cx.listener(|w, _: &svg_preview::OpenPreview, window, cx| {
                w.open_embedded(true, preview::Mode::Single, window, cx)
            }))
            .on_action(
                cx.listener(|w, _: &svg_preview::OpenPreviewToTheSide, window, cx| {
                    w.open_embedded(true, preview::Mode::Side, window, cx)
                }),
            )
            .on_action(
                cx.listener(|w, _: &svg_preview::OpenFollowingPreview, window, cx| {
                    w.open_embedded(true, preview::Mode::Follow, window, cx)
                }),
            )
            .on_action(
                cx.listener(|w, _: &tabular_data_preview::OpenPreview, window, cx| {
                    w.open_embedded(false, preview::Mode::Single, window, cx)
                }),
            )
            .on_action(cx.listener(
                |w, _: &tabular_data_preview::OpenPreviewToTheSide, window, cx| {
                    w.open_embedded(false, preview::Mode::Side, window, cx)
                },
            ))
            .on_action(
                cx.listener(|w, _: &markdown_preview::OpenPreview, window, cx| {
                    w.open_markdown(preview::Mode::Single, "", window, cx)
                }),
            )
            .on_action(cx.listener(
                |w, _: &markdown_preview::OpenPreviewToTheSide, window, cx| {
                    w.open_markdown(preview::Mode::Side, "", window, cx)
                },
            ))
            .on_action(cx.listener(
                |w, _: &markdown_preview::OpenFollowingPreview, window, cx| {
                    w.open_markdown(preview::Mode::Follow, "", window, cx)
                },
            ))
            .on_action(cx.listener(|workspace, _: &FindText, window, cx| {
                workspace.present(Form::Find, window, cx)
            }))
            .on_action(cx.listener(|workspace, _: &NewFile, window, cx| {
                workspace.present(
                    if workspace.project.is_some() {
                        Form::File
                    } else {
                        Form::Project
                    },
                    window,
                    cx,
                )
            }))
            .on_action(
                cx.listener(|w, action: &zed_actions::OpenRecent, window, cx| {
                    w.open_recents(action, window, cx)
                }),
            )
            .on_action(cx.listener(|workspace, _: &ShowProjects, window, cx| {
                workspace.toggle(Panel::Projects, window, cx)
            }))
            .on_action(
                cx.listener(|w, _: &zed_actions::command_palette::Toggle, window, cx| {
                    if w.settings.editing_mode != modal::EditingMode::Standard
                        && w.accepts_editor_commands(window, cx)
                    {
                        w.open_ex(String::new(), window, cx);
                    } else {
                        w.open_palette(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|workspace, _: &ShowActions, window, cx| {
                workspace.open_palette(window, cx)
            }))
            .on_action(
                cx.listener(|workspace, action: &zed_actions::OpenRemote, window, cx| {
                    workspace.open_remote_action(action, window, cx)
                }),
            )
            .capture_action(
                cx.listener(|w, _: &zed_actions::toolchain::Select, window, cx| {
                    if w.form.is_none() && w.python_file() {
                        cx.stop_propagation();
                        w.open_toolchains(None, window, cx)
                    }
                }),
            )
            .capture_action(cx.listener(
                |w, _: &zed_actions::toolchain::AddToolchain, window, cx| {
                    if w.form.is_none() && w.panel == Panel::Environments {
                        cx.stop_propagation();
                        w.add_toolchain(window, cx)
                    }
                },
            ))
            .capture_action(
                cx.listener(|w, _: &zed_actions::notebook::OpenNotebook, win, cx| {
                    if w.form.is_none()
                        && w.tabs
                            .get(w.active)
                            .is_some_and(|t| notebook::matches(&t.path))
                    {
                        cx.stop_propagation();
                        w.notebook_op(notebook::Op::Open, win, cx)
                    }
                }),
            )
            .when(self.git_supported() && self.form.is_none(), |root| {
                root.capture_action(cx.listener(|w, action: &git_graph::OpenAtCommit, window, cx| {
                    cx.stop_propagation();
                    w.graph_at(action.sha.clone(), window, cx);
                }))
            })
            .map(|root| repl_view::bind(root, cx))
            .map(|root| debug_view::bind(root, cx))
            .capture_action(cx.listener(|w, action: &zed_actions::Spawn, window, cx| {
                if w.form.is_none() {
                    cx.stop_propagation();
                    w.open_jobs(action, window, cx);
                }
            }))
            .capture_action(cx.listener(|w, action: &zed_actions::Rerun, window, cx| {
                if w.form.is_none() {
                    cx.stop_propagation();
                    w.rerun_job(action, window, cx);
                }
            }))
            .on_action(cx.listener(|workspace, _: &ShowServers, window, cx| {
                workspace.toggle(Panel::Servers, window, cx)
            }))
            .capture_key_down(
                cx.listener(|workspace, event: &gpui::KeyDownEvent, window, cx| {
                    if workspace.form.is_none() && workspace.panel==Panel::Agent && event.keystroke.key=="escape"
                        && let Some(menu @ (agent::ThreadMenu::New | agent::ThreadMenu::Thinking)) = workspace.tabs.get(workspace.active).and_then(|tab|tab.thread.menu){
                        cx.stop_propagation();
                        workspace.toggle_thread_menu(menu,window,cx);
                        return;
                    }
                    if workspace.symbol_picker().is_some()
                        && matches!(event.keystroke.key.as_str(), "escape" | "enter" | "up" | "down" | "pageup" | "pagedown")
                    {
                        cx.stop_propagation();
                        workspace.symbol_context_key(&event.keystroke.key, window, cx);
                        return;
                    }
                    if workspace.picking_context() && matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                        cx.stop_propagation();
                        if workspace.directory_picker().is_some() {
                            if event.keystroke.key == "escape" {
                                window.focus(&workspace.agent_focus, cx);
                                window.dismiss_virtual_keyboard();
                                workspace.close_directory(cx);
                            } else {
                                workspace.filter_directories(window, cx);
                            }
                        } else if let Some(picker)=workspace.mentions(){
                            use thread_mention::{Action,Page};
                            let action=match (&picker.page,event.keystroke.key.as_str()){
                                (Page::List(_),"enter")=>Action::Search,
                                (Page::List(_),"escape")=>Action::Close,
                                (_,"escape")=>Action::Return,
                                _=>return,
                            };
                            workspace.mention_action(action,window,cx);
                        }else{workspace.open_context(false, window, cx);}
                        return;
                    }
                    if matches!(workspace.form, Some(Form::Trash(..) | Form::TrashList(_))) {
                        if event.keystroke.key == "escape" {
                            workspace.dismiss(window, cx)
                        }
                        cx.stop_propagation();
                        return;
                    }
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == gpui::Modifiers::default()
                        && workspace.form.is_none()
                        && !workspace.file_menu_open
                        && !workspace.menu_open
                        && workspace.panel == Panel::Agent
                        && (if workspace.wide_layout(window) {
                            workspace.sidebar && workspace.agent_focus.is_focused(window)
                        } else {
                            workspace.compact_panel
                        })
                        && let Some(id) = workspace
                            .tabs
                            .get(workspace.active)
                            .and_then(|t| t.thread.pending.as_ref())
                            .map(|p| p.id)
                    {
                        workspace.stop_agent(id, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if workspace.file_menu_open {
                        workspace.file_menu_open = false;
                        cx.notify();
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            return;
                        }
                    }
                    if workspace.form.is_some()
                        && !matches!(workspace.form, Some(Form::Close(..) | Form::Trust(..)))
                    {
                        if matches!(workspace.form, Some(Form::Ex))
                            && workspace.ex_key(&event.keystroke.key, window, cx)
                        {
                            cx.stop_propagation();
                            return;
                        }
                        if matches!(
                            workspace.form,
                            Some(
                                Form::ActionFilter
                                    | Form::Recents
                                    | Form::SwitchTabs
                                    | Form::QuickOpen
                                    | Form::Symbols
                            )
                        ) {
                            if (!workspace.tabs_focus.is_focused(window) && !workspace.diagnostic_focus.is_focused(window) && !workspace.ending_focus.is_focused(window) && workspace.palette_target(window, cx) == 0)
                                || event.keystroke.modifiers != gpui::Modifiers::default()
                            {
                                return;
                            }
                            let key = match event.keystroke.key.as_str() {
                                "up" => Some(Command::Previous),
                                "down" => Some(Command::Next),
                                "escape" => Some(Command::Dismiss),
                                "enter" => Some(Command::Confirm),
                                _ => None,
                            };
                            if let Some(key) = key {
                                cx.stop_propagation();
                                workspace.palette_key(key, window, cx);
                                return;
                            }
                        }
                        if workspace.composer.is_some() && event.keystroke.modifiers != gpui::Modifiers::default() {
                            return;
                        }
                        match event.keystroke.key.as_str() {
                            "enter" => {
                                cx.stop_propagation();
                                workspace.submit_return(window, cx)
                            }
                            "escape" => {
                                cx.stop_propagation();
                                workspace.dismiss(window, cx)
                            }
                            _ => {}
                        }
                    }
                }),
            )
            .child(if left_rail {
                self.navigation(Some(safe.left), show_panel, height < px(600.), cx)
            } else {
                div().w(safe.left).flex_none()
            })
            .child(surface)
            .child(if right_rail {
                self.navigation(Some(safe.right), show_panel, height < px(600.), cx)
            } else {
                div().w(safe.right).flex_none()
            })
            .when_some(self.form.as_ref().filter(|_| closing), |root, form| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_end()
                        .when(
                            matches!(form, Form::Trash(..) | Form::TrashList(_)),
                            |overlay| overlay.bg(gpui::rgba(0x00000066)),
                        )
                        .pb(safe.bottom.max(keyboard) + px(8.))
                        .pl(safe.left)
                        .pr(safe.right)
                        .child(
                            div()
                                .id("close-dialog")
                                .occlude()
                                .w((width - px(16.)).min(px(440.)))
                                .max_h((height - px(16.)).max(px(44.)))
                                .overflow_y_scroll()
                                .child(self.form_view(form, cx)),
                        ),
                )
            })
            .when(self.file_menu_open, |root| {
                root.child(
                    div()
                        .id("close-document-options")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|workspace, _, _, cx| {
                            workspace.file_menu_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .right(safe.right + px(8.))
                        .top(safe.top + header_height + px(4.))
                        .child(self.file_menu(
                            show_keys,
                            (height - header_height - px(12.)).max(px(44.)),
                            cx,
                        )),
                )
            })
    }
}

// On a Duo fold UIKit can report a keyboard notification for the outgoing
// display. The input guide belongs to our actual view, in its own coordinates.
pub(super) fn keyboard_area(window: &Window) -> gpui::Pixels {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return window.insets().ime.bottom;
    };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else {
        return window.insets().ime.bottom;
    };
    // SAFETY: GPUI lends its UIView to the render callback on the main thread.
    // The reference never escapes this function or outlives the window.
    let view = unsafe { handle.ui_view.cast::<objc2_ui_kit::UIView>().as_ref() };
    px(view.keyboardLayoutGuide().layoutFrame().size.height as f32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelAction {
    Heading,
    Editor(&'static str),
    File(&'static str),
    Choice(&'static str),
    Section(&'static str),
    Navigate(Panel),
}

impl PanelAction {
    fn identifier(self) -> String {
        match self {
            Self::Editor(name) => format!("editor::{name}"),
            Self::File("git::CompareWithBranch") => "git::CompareWithBranch git_panel::CompareAgainstBase".into(),
            Self::File("git::DiffBranch") => "git::DiffBranch git::BranchDiff".into(),
            Self::File("git::DiffHead") => "git::DiffHead git::Add git::ViewUncommittedChanges".into(),
            Self::File("undo") => "editor::Undo".into(),
            Self::File("redo") => "editor::Redo".into(),
            Self::File("replace-project") => "pane::DeploySearch replace_enabled".into(),
            Self::File("recents") => "projects::OpenRecent recent projects".into(),
            Self::File("quick-open") => "file_finder::Toggle".into(),
            Self::File("back") => "pane::GoBack".into(),
            Self::File("forward") => "pane::GoForward".into(),
            Self::File("outline") => "outline::Toggle".into(),
            Self::File("project-symbols") => "project_symbols::Toggle".into(),
            Self::File("blame") => "git::Blame".into(),
            Self::File("inline-blame") => "editor::ToggleGitBlameInline".into(),
            Self::File("blame-info") => "editor::BlameHover".into(),
            Self::File("blame-commit") => "editor::OpenGitBlameCommit".into(),
            Self::File("branches") => "git::Switch".into(),
            Self::File("rename-branch") => "git::RenameBranch".into(),
            Self::File("copy-branch") => "git::CopyBranchName".into(),
            Self::File("thread-new-menu") => "agent::ToggleNewThreadMenu".into(),
            Self::File("thread-summary") => "agent::NewNativeAgentThreadFromSummary".into(),
            Self::File("thread-new") => "agent::NewThread".into(),
            Self::File("thread-history") => "agents_sidebar::ToggleThreadHistory".into(),
            Self::File("thread-filter") => "agents_sidebar::FocusSidebarFilter".into(),
            Self::File("thread-name") => "agent::RenameSelectedThread".into(),
            Self::File("thread-archive") => "agent::ArchiveSelectedThread".into(),
            Self::File("thread-markdown") => "agent::OpenActiveThreadAsMarkdown".into(),
            Self::File("thread-import") => "agent::LoadThreadFromClipboard".into(),
            Self::File("thread-options") => "agent::ToggleOptionsMenu".into(),
            Self::File("agent-cycle-profile") => "agent::CycleModeSelector".into(),
            Self::File("thread-copy") => "agent::CopyThreadToClipboard".into(),
            Self::File("thread-delete") => "agent::RemoveSelectedThread".into(),
            Self::File("agent-select-profile") => "agent::ToggleProfileSelector".into(),
            Self::File("agent-manage-profiles") => "agent::ManageProfiles".into(),
            Self::File("notebook") => "notebook::OpenNotebook".into(),
            Self::File("toolchain") => "toolchain::Select".into(),
            Self::File("repl") => "repl::Sessions".into(),
            Self::File("debug") => "debugger::Start".into(),
            Self::File("tasks") => "task::Spawn".into(),
            Self::File("rerun") => "task::Rerun".into(),
            Self::File("clone") => "git::Clone".into(),
            Self::File("fetch") => "git::Fetch".into(),
            Self::File("push") => "git::Push".into(),
            Self::File("pull") => "git::Pull".into(),
            Self::File("add-remote") => "git::CreateRemote".into(),
            Self::File("stage-all") => "git::StageAll".into(),
            Self::File("unstage-all") => "git::UnstageAll".into(),
            Self::File("stage-file") => "git::StageFile".into(),
            Self::File("unstage-file") => "git::UnstageFile".into(),
            Self::File("file-diff") => "git::OpenFileDiff".into(),
            Self::File("git-log") => "git_graph::Open".into(),
            Self::File("git-history") => "git::FileHistory".into(),
            Self::File("svg-view") => "svg::OpenPreview".into(),
            Self::File("svg-side") => "svg::OpenPreviewToTheSide".into(),
            Self::File("svg-follow") => "svg::OpenFollowingPreview".into(),
            Self::File("grid-view") => "tabular_data::OpenPreview".into(),
            Self::File("grid-side") => "tabular_data::OpenPreviewToTheSide".into(),
            Self::File("md-view") => "markdown::OpenPreview".into(),
            Self::File("md-side") => "markdown::OpenPreviewToTheSide".into(),
            Self::File("md-follow") => "markdown::OpenFollowingPreview".into(),
            Self::File("snippets") => "snippets::ConfigureSnippets".into(),
            Self::File("word-completion") => "editor::ShowWordCompletions".into(),
            Self::File("go-line") => "go_to_line::Toggle".into(),
            Self::File("find") => "zed_mobile::FindText buffer_search::Deploy".into(),
            Self::File("new") => "workspace::NewFile".into(),
            Self::File("save") => "workspace::Save".into(),
            Self::File("save-all") => "workspace::SaveAll".into(),
            Self::File("save-plain") => "workspace::SaveWithoutFormat".into(),
            Self::File("copy-as") => "workspace::SaveAs".into(),
            Self::File(command) if command.contains("::") => command.into(),
            Self::File(command) if Method::from_command(command).is_some() => command.into(),
            Self::File(command) => format!("workspace::{command}"),
            Self::Navigate(Panel::Git) => "git_panel::ToggleFocus git_panel::Toggle source control".into(),
            Self::Navigate(Panel::Search) => "pane::DeploySearch project_search::Deploy".into(),
            Self::Navigate(Panel::Files) => "project_panel::ToggleFocus".into(),
            Self::Navigate(Panel::Agent) => "agent::ToggleFocus".into(),
            Self::Navigate(Panel::Servers) => {
                "projects::OpenRemote zed_mobile::ShowServers remote".into()
            }
            Self::Navigate(Panel::Projects) => "zed_mobile::ShowProjects".into(),
            Self::Navigate(Panel::Extensions) => "zed::Extensions".into(),
            _ => String::new(),
        }
    }

    fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Navigate(Panel::Extensions) => Some("⇧⌘X"),
            Self::File("agent::ToggleThinkingEffortMenu") => Some("⌥⌘'"),
            Self::File("agent::ToggleThinkingMode") => Some("⌥⌘K"),
            Self::File("agent::CycleThinkingEffort") => Some("⌃'"),
            Self::File("agent-cycle-profile") => Some("⇧⇥"),
            Self::File("thread-new-menu") => Some("⌥⇧⌘N"),
            Self::File("thread-options") => Some("⌥⌘M"),
            Self::File("language_selector::Toggle") => Some("⌘K M"),
            Self::File("recents") => Some("⌥⌘O"),
            Self::Navigate(Panel::Search) => Some("⇧⌘F"),
            Self::File("replace-project") => Some("⇧⌘H"),
            Self::File("back") => Some("⌃−"),
            Self::File("git::OpenModifiedFiles") => Some("⌘⌥G M"),
            Self::File("git::Diff") => Some("⌃⇧D"),
            Self::File(command) if command.starts_with("git::") => None,
            Self::File("forward") => Some("⌃⇧−"),
            Self::File("agent::AddSelectionToThread") => Some("⌘>"),
            Self::File("agent::OpenAddContextMenu") => Some("⌃;"),
            Self::File("agent::OpenAgentDiff") => Some("⌃⇧R"),
            Self::File("agent::Keep") => Some("⌘Y"),
            Self::File("agent::Reject") => Some("⌥⌘Z"),
            Self::File("agent::KeepAll") => Some("⌥⇧Y"),
            Self::File("agent::RejectAll") => Some("⌥⇧Z"),
            Self::File("agent::UndoLastReject") => Some("⌥⇧U"),
            Self::File(command) if command.contains("::") => command.into(),
            Self::File(command) if Method::from_command(command).is_some() => {
                Method::from_command(command)
                    .map(|method| method.shortcut())
                    .filter(|key| !key.is_empty())
            }
            Self::File("word-completion") => Some("⌃⇧Espace"),
            Self::File("quick-open") => Some("⌘P"),
            Self::File("outline_panel::ToggleFocus") => Some("⇧⌘B"),
            Self::File("outline") => Some("⇧⌘O"),
            Self::File("project-symbols") => Some("⌘T"),
            Self::File("go-line") => Some("⌃G"),
            Self::File("undo") => Some("⌘Z"),
            Self::File("redo") => Some("⇧⌘Z"),
            Self::File("save") => Some("⌘S"),
            Self::File("save-all") => Some("⌥⌘S"),
            Self::File("save-plain") => Some("⌘K S"),
            Self::File("copy-as") => Some("⇧⌘S"),
            _ => None,
        }
    }
}

pub(super) fn action_key(text: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    text.nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("Sélection", ""),
    ("Tout sélectionner", "SelectAll"),
    ("Sélectionner la ligne", "SelectLine"),
    ("Ajouter l’occurrence suivante", "SelectNext"),
    ("Étendre la sélection", "SelectLargerSyntaxNode"),
    ("Réduire la sélection", "SelectSmallerSyntaxNode"),
    ("Édition", ""),
    ("Couper", "Cut"),
    ("Copier", "Copy"),
    ("Coller", "Paste"),
    ("Commenter / décommenter", "ToggleComments"),
    ("Indenter", "Indent"),
    ("Désindenter", "Outdent"),
    ("Dupliquer la ligne", "DuplicateLineDown"),
    ("Déplacer vers le haut", "MoveLineUp"),
    ("Déplacer vers le bas", "MoveLineDown"),
    ("Supprimer la ligne", "DeleteLine"),
    ("Affichage", ""),
    ("Retour à la ligne", "ToggleSoftWrap"),
    ("Replier / déplier", "ToggleFold"),
    ("Tout replier", "FoldAll"),
    ("Tout déplier", "UnfoldAll"),
];

pub(super) fn editor_action(name: &str, cx: &App) -> Result<Box<dyn gpui::Action>> {
    let options = match name {
        "ToggleComments" => {
            Some(serde_json::json!({"advance_downwards":false,"comment_empty_lines":true}))
        }
        "SelectNext" => Some(serde_json::json!({"replace_newest":false})),
        _ => None,
    };
    Ok(cx.build_action(&format!("editor::{name}"), options)?)
}
impl Workspace {
    fn extension_list(
        &self,
        mut list: gpui::Stateful<gpui::Div>,
        cx: &Cx,
    ) -> gpui::Stateful<gpui::Div> {
        use theme::ActiveTheme;
        let active = &cx.theme().name;
        let market = &self.market;
        let heading = |caption: String| {
            div()
                .pl_3()
                .py_2()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(caption)
        };
        list = list.child(
            row()
                .pl_3()
                .pr_1()
                .gap_1()
                .child(label(active.clone()).text_color(rgb(BLUE)))
                .when(
                    !market.pending && active.as_ref() != "One Dark",
                    |element| {
                        element.child(button(
                            cx,
                            "default-theme",
                            "undo",
                            "One Dark",
                            MUTED,
                            |workspace, _, cx| {
                                if let Err(error) = workspace.choose_theme("One Dark", cx) {
                                    workspace.message(error.to_string(), true, cx);
                                }
                            },
                        ))
                    },
                ),
        );
        if market.management {
            if !market.pending {
                if let Some(prefs)=&market.preferences{
                    let automatic=row().child(button(cx,"extension-startup",if prefs.check_on_startup{"check"}else{""},if prefs.check_on_startup{"Actualiser au lancement"}else{"Activer les mises à jour auto"},BLUE,|w,_,cx|w.toggle_auto_update(None,cx)));
                    #[cfg(target_env="sim")]
                    let automatic=smoke::market_update_smoke::locate(automatic,"startup");
                    list=list.child(automatic);
                }
                if !market.installed.is_empty(){
                    let check=row().child(button(cx,"check-updates","cloud_download","Vérifier les mises à jour",BLUE,|w,_,cx|w.check_updates(cx)));
                    #[cfg(target_env="sim")]
                    let check=smoke::market_update_smoke::locate(check,"check");
                    list=list.child(check);
                }
                list=list.child(row().child(button(cx,"reload-extensions","refresh_title","Recharger les extensions",TEXT,|w,_,cx|w.reload_extensions(cx))));
            }
            list=list.child(row().child(button(cx,"copy-extensions","copy","Copier la liste",TEXT,|w,_,cx|w.copy_extensions(cx))));
            list=list.child(heading("Catégories".into()).border_t_1().border_color(rgb(LINE)));
            for (i,(category,name)) in [
                (zed_actions::ExtensionCategoryFilter::Themes,"Thèmes"),
                (zed_actions::ExtensionCategoryFilter::IconThemes,"Icônes"),
                (zed_actions::ExtensionCategoryFilter::Languages,"Langages"),
                (zed_actions::ExtensionCategoryFilter::Grammars,"Grammaires"),
                (zed_actions::ExtensionCategoryFilter::Snippets,"Extraits"),
                (zed_actions::ExtensionCategoryFilter::LanguageServers,"Serveurs de langage"),
                (zed_actions::ExtensionCategoryFilter::ContextServers,"Serveurs MCP"),
                (zed_actions::ExtensionCategoryFilter::DebugAdapters,"Débogueurs"),
            ].into_iter().enumerate(){
                let selected=market.category.is_some_and(|(_,label)|label==name);
                list=list.child(button(cx,("category",i),if selected{"check"}else{""},name,if selected{BLUE}else{TEXT},move |w,win,cx|w.open_extensions(&zed_actions::Extensions{category_filter:Some(category),id:None},win,cx)).w_full().justify_start().pl_3());
            }
            return list;
        }
        if !market.update_status.is_empty(){
            list=list.child(heading(market.update_status.clone()));
        }
        if market.updates.len()>1 && !market.pending{
            let all=row().child(button(cx,"update-all","download","Tout mettre à jour",BLUE,|w,_,cx|w.upgrade_extensions(None,cx)));
            #[cfg(target_env="sim")]
            let all=smoke::market_update_smoke::locate(all,"all");
            list=list.child(all);
        }
        if !market.status.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(13.))
                    .text_color(rgb(if market.pending { BLUE } else { ORANGE }))
                    .child(market.status.clone()),
            );
        }
        for warning in market.warnings.values() {
            list = list.child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(13.))
                    .text_color(rgb(ORANGE))
                    .child(warning.clone()),
            );
        }
        if !market.warnings.is_empty() && !market.pending {
            list = list.child(button(
                cx,
                "retry-extensions",
                "refresh_title",
                "Réessayer",
                BLUE,
                |workspace, _, cx| {
                    if let Err(error) = workspace.retry_extensions(cx) {
                        workspace.message(error.to_string(), true, cx);
                    }
                },
            ));
        }
        if !market.installed.is_empty() {
            list = list.child(heading(format!("Installées · {}", market.installed.len())));
        }
        for (index, (id, extension)) in market.installed.iter().enumerate() {
            let expanded = market.expanded.as_ref() == Some(id);
            let name = id.clone();
            list = list.child(
                row()
                    .id(("installed", index))
                    .px_2()
                    .h(px(43.))
                    .gap_1()
                    .child(icon(
                        if expanded {
                            "chevron_down"
                        } else {
                            "chevron_right"
                        },
                        MUTED,
                    ))
                    .child(label(extension.name.clone()))
                    .when(market.preferences.as_ref().is_some_and(|p|!p.automatic(id)),|line|line.child(div().text_size(px(11.)).text_color(rgb(BLUE)).child("Fixe")))
                    .when(!extension.enabled,|line|line.child(div().text_size(px(11.)).text_color(rgb(MUTED)).child("Désactivée")))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(extension.version.clone()),
                    )
                    .on_click(cx.listener(move |workspace, _, _, cx| {
                        workspace.market.expanded =
                            if expanded { None } else { Some(name.clone()) };
                        cx.notify();
                    })),
            );
            if let Some(item)=market.updates.get(id) && !market.pending {
                let name=id.clone();
                let update=row().pl_2().child(button(cx,("upgrade",index),"download","Mettre à jour",BLUE,move|w,_,cx|w.upgrade_extensions(Some(&name),cx)))
                    .child(label(format!("v{}",item.manifest.version)).text_size(px(12.)).text_color(rgb(MUTED)));
                #[cfg(target_env="sim")]
                let update=if id=="catppuccin" {smoke::market_update_smoke::locate(update,"one")}else{update};
                list=list.child(update);
            }
            if expanded {
                if !market.pending && let Some(prefs)=&market.preferences{
                    let key=id.clone();
                    let automatic=prefs.automatic(id);
                    let setting=row().pl_2().child(button(cx,("auto-update",index),if automatic{"check"}else{""},if automatic{"Mises à jour auto"}else{"Activer les mises à jour auto"},BLUE,move |w,_,cx|w.toggle_auto_update(Some(&key),cx)));
                    #[cfg(target_env="sim")]
                    let setting=smoke::market_update_smoke::locate(setting,"setting");
                    list=list.child(setting);
                    let key=id.clone();
                    let title=extension.name.clone();
                    let versions=row().pl_2().child(button(cx,("versions",index),"clock","Autre version…",TEXT,move |w,_,cx|w.show_versions(key.clone(),title.clone(),cx)));
                    #[cfg(target_env="sim")]
                    let versions=smoke::market_update_smoke::locate(versions,"versions");
                    list=list.child(versions);
                }
                for (variant_index, variant) in extension.variants.iter().enumerate() {
                    let current = active == variant;
                    let name = variant.clone();
                    list = list.child(
                        row()
                            .id(("variant", variant_index))
                            .pl_3()
                            .pr_2()
                            .h(px(38.))
                            .gap_1()
                            .when(current, |element| {
                                element.bg(rgb(SELECT)).child(icon("check", GREEN))
                            })
                            .child(label(name.clone()).text_size(px(13.)))
                            .when(market.pending, |row| row.text_color(rgb(MUTED)))
                            .when(!market.pending, |row| {
                                row.on_click(cx.listener(move |workspace, _, _, cx| {
                                    if let Err(error) = workspace.choose_theme(&name, cx) {
                                        workspace.message(error.to_string(), true, cx);
                                    }
                                }))
                            }),
                    );
                }
                if id == "html" || id == "toml" {
                    list = list.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_color(rgb(GREEN))
                            .text_size(px(12.))
                            .child(if id == "toml" {
                                "TOML actif · WebAssembly · Taplo local"
                            } else {
                                "HTML actif · WebAssembly · Service local"
                            }),
                    );
                }
                if !extension.snippets.is_empty() {
                    let state = if extension.enabled {
                        "actifs"
                    } else {
                        "suspendus"
                    };
                    let can_insert = extension.enabled
                        && !market.pending
                        && self
                            .tabs
                            .get(self.active)
                            .is_some_and(|t| !t.editor.read(cx).read_only(cx));
                    for (i, (scope, items)) in extension.snippets.iter().enumerate() {
                        let language = if scope == "snippets" {
                            "Tous langages"
                        } else {
                            scope.as_str()
                        };
                        let mut info = row().pl_3().pr_1().min_h(px(44.)).child(
                            label(format!("{language} · {} extraits {state}", items.len()))
                                .text_size(px(13.))
                                .text_color(rgb(if extension.enabled { GREEN } else { MUTED })),
                        );
                        if can_insert {
                            let name = id.clone();
                            let scope = scope.clone();
                            info = info.child(button(
                                cx,
                                ("browse-snippets", i),
                                "",
                                "Insérer…",
                                BLUE,
                                move |w, window, cx| w.show_pack(&name, &scope, window, cx),
                            ));
                        }
                        list = list.child(info);
                    }
                    if !market.pending && extension.variants.is_empty() {
                        let name = id.clone();
                        list = list.child(button(
                            cx,
                            ("toggle-snippets", index),
                            "code",
                            if extension.enabled {
                                "Désactiver"
                            } else {
                                "Activer"
                            },
                            BLUE,
                            move |w, _, cx| {
                                if let Err(error) = w.toggle_snippet_pack(&name, cx) {
                                    w.message(error.to_string(), true, cx);
                                }
                            },
                        ));
                    }
                }
                if market.pending {
                    continue;
                }
                let name = id.clone();
                list = list.child(button(
                    cx,
                    "remove-theme",
                    "trash",
                    "Désinstaller",
                    MUTED,
                    move |workspace, _, cx| {
                        if let Err(error) = workspace.remove_extension(&name, cx) {
                            workspace.message(error.to_string(), true, cx);
                        }
                    },
                ));
            }
        }
        if !market.query.is_empty() || market.category.is_some() {
            list = list.child(button(
                cx,
                "all-themes",
                "arrow_left",
                "Catalogue Zed",
                BLUE,
                |workspace, _, cx| {workspace.market.category=None;workspace.refresh_extensions(String::new(), cx)},
            ));
        }
        let title = if market.query.is_empty() && market.snippets_only {
            "Extraits de code"
        } else if market.query.is_empty() {
            market.category.map_or("Catalogue Zed",|(_,label)|label)
        } else {
            market.query.as_str()
        };
        let items: Vec<_> = market
            .items
            .iter()
            .filter(|item| {
                !market.installed.contains_key(item.id.as_ref())
                    && (!market.snippets_only
                        || (market::has_snippets(item) && market::supported(item)))
            })
            .collect();
        let toggle = button(
            cx,
            "catalog-snippets",
            "",
            if market.snippets_only {
                "Tout voir"
            } else {
                "Extraits"
            },
            BLUE,
            |w, _, cx| {
                w.market.snippets_only = !w.market.snippets_only;
                w.market.shown = 16;
                cx.notify();
            },
        );
        let header = row()
            .pl_3()
            .pr_1()
            .child(
                label(format!("{title} · {}", items.len()))
                    .text_color(rgb(MUTED))
                    .text_size(px(12.)),
            )
            .when(market.category.is_none(), |row|row.child(toggle));
        #[cfg(target_env = "sim")]
        let header = smoke::locate_market_control(header, false);
        list = list.child(header);
        if market.snippets_only && items.is_empty() && !market.pending {
            list = list.child(heading("Aucun autre extrait compatible".into()));
        }
        let count = items.len();
        for (index, item) in items.into_iter().take(market.shown).enumerate() {
            let compatible = market::supported(item);
            let detail = if compatible && matches!(item.id.as_ref(), "html" | "toml") {
                "Langage · WebAssembly".to_owned()
            } else if compatible && market::has_snippets(item) {
                format!(
                    "Extraits de code · v{} · {} téléchargements",
                    item.manifest.version, item.download_count
                )
            } else if compatible {
                format!(
                    "v{}  ·  {} téléchargements",
                    item.manifest.version, item.download_count
                )
            } else {
                "Non compatible avec ce port iOS".to_owned()
            };
            let mut title = row().gap_1().child(label(item.manifest.name.clone()));
            if !market.pending && market.preferences.is_some(){
                let key=item.id.to_string();
                let name=item.manifest.name.clone();
                title=title.child(button(cx,("releases",index),"ellipsis","",MUTED,move |w,_,cx|w.show_versions(key.clone(),name.clone(),cx)));
            }
            if compatible && !market.pending {
                let item = item.clone();
                title = title.child(button(
                    cx,
                    ("install", index),
                    "download",
                    "Installer",
                    BLUE,
                    move |workspace, _, cx| workspace.install_extension(item.clone(), cx),
                ));
            }
            #[cfg(target_env = "sim")]
            let title =
                if item.id.as_ref() == "python-snippets" && market.snippets_only && !market.pending
                {
                    smoke::locate_market_control(title, true)
                } else {
                    title
                };
            #[cfg(target_env = "sim")]
            let title = if item.id.as_ref() == "toml" && compatible && !market.pending {
                smoke::market_update_smoke::locate(title,"toml-install")
            } else { title };
            list = list.child(catalogue_row(title, detail));
        }
        if count > market.shown {
            list = list.child(button(
                cx,
                "more",
                "chevron_down",
                "Afficher la suite",
                BLUE,
                |workspace, _, cx| {
                    workspace.market.shown += 20;
                    cx.notify();
                },
            ));
        }
        list
    }
}
