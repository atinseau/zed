//! Project panel renames do not create a new Editor. A live buffer can have
//! edits, two views, pending checkpoints and undo history at the same time.
use super::*;
use editor::{MultiBufferOffset, SelectionEffects};
use std::sync::Arc;
use storage::{EntryTarget, RenameSource};

actions!(
    project_panel,
    [
        Rename,
        DownloadFromRemote,
        Duplicate,
        NewSearchInDirectory,
        Trash,
        Cut,
        Copy,
        Paste,
        ExpandSelectedEntry,
        CollapseSelectedEntry,
        SelectParent,
        SelectNextDirectory,
        SelectPrevDirectory,
        OpenContextMenu,
        NewDirectory,
        NewFile,
        Open,
        Undo,
        Redo
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Rename,
    Download,
    Duplicate,
    Trash,
    Cut,
    Copy,
}
#[derive(Clone, Copy)]
pub(super) enum Direction {
    Undo,
    Redo,
}
#[derive(Clone)]
pub(super) enum Step {
    Move {
        source: Arc<RenameSource>,
        target: EntryTarget,
    },
    Trash(storage::TrashItem),
    Restore(storage::TrashItem),
    Unavailable,
}
#[derive(Default)]
pub(super) struct History {
    clipboard: Option<(Intent, Arc<RenameSource>)>,
    undo: std::collections::VecDeque<Step>,
    redo: Vec<Step>,
}
impl History {
    pub(super) fn clear_clipboard(&mut self) {
        self.clipboard = None;
    }
    pub(super) fn clipboard(&self) -> Option<&Arc<RenameSource>> {
        self.clipboard.as_ref().map(|(_, source)| source)
    }
    pub(super) fn cut(&self) -> Option<&Arc<RenameSource>> {
        self.clipboard
            .as_ref()
            .filter(|(kind, _)| *kind == Intent::Cut)
            .map(|(_, s)| s)
    }
    pub(super) fn refresh_parent(&mut self, update: storage::ParentUpdate) {
        let Some(after) = update.after else { return };
        for step in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if let Step::Move { source, .. } = step
                && source.folder
                && source.path == update.relative
                && source.version == update.before
            {
                Arc::make_mut(source).version = after.clone();
            }
        }
    }
    fn next(&self, direction: Direction) -> Option<&Step> {
        match direction {
            Direction::Undo => self.undo.back(),
            Direction::Redo => self.redo.last(),
        }
    }
    pub(super) fn label(&self, direction: Direction) -> Option<String> {
        let step = self.next(direction)?;
        let verb = match direction {
            Direction::Undo => "Annuler",
            Direction::Redo => "Rétablir",
        };
        let title = match step {
            Step::Move { source, target } => format!("{} → {}", source.path, target.path),
            Step::Trash(item) => format!("Corbeille · {}", item.path),
            Step::Restore(item) => format!("Restaurer · {}", item.path),
            Step::Unavailable => "Corbeille indisponible".to_string(),
        };
        Some(format!("{verb} · {title}"))
    }
    pub(super) fn remove_receipt(&mut self, id: &str) {
        self.undo
            .retain(|step| !matches!(step,Step::Restore(i) if i.id==id));
    }
    pub(super) fn created(&mut self, item: Option<storage::TrashItem>) {
        self.advance(item.map(Step::Trash).unwrap_or(Step::Unavailable), None);
    }
    pub(super) fn tracks_creation(&self, path: &str) -> bool {
        self.undo
            .iter()
            .any(|s| matches!(s,Step::Trash(i) if i.path==path))
    }
    pub(super) fn saved_entry(&mut self, item: storage::TrashItem) {
        for step in self.undo.iter_mut().rev() {
            if let Step::Trash(old) = step
                && old.path == item.path
                && old.parent == item.parent
                && !old.folder
            {
                *old = item;
                break;
            }
        }
    }
    // Only advance after the filesystem has accepted the operation.
    fn commit(
        &mut self,
        source: &RenameSource,
        new: &str,
        destination: &DocumentParent,
        replay: Option<Direction>,
    ) {
        let inverse = Step::Move {
            source: Arc::new(RenameSource {
                path: new.to_owned(),
                parent: destination.clone(),
                ..source.clone()
            }),
            target: EntryTarget {
                duplicate: false,
                path: source.path.clone(),
                expected: Some(source.parent.clone()),
                paste: None,
            },
        };
        if let Some((kind, clip)) = &mut self.clipboard {
            if **clip == *source {
                if let Step::Move { source, .. } = &inverse {
                    *clip = source.clone();
                }
                *kind = Intent::Copy;
            } else {
                Change {
                    old: &source.path,
                    new,
                }
                .rebase(&mut Arc::make_mut(clip).path);
            }
        }
        self.advance(inverse, replay);
    }
    pub(super) fn advance(&mut self, inverse: Step, replay: Option<Direction>) {
        match replay {
            Some(Direction::Undo) => {
                self.undo.pop_back();
                self.redo.push(inverse);
                return;
            }
            Some(Direction::Redo) => {
                self.redo.pop();
            }
            None => self.redo.clear(),
        }
        self.undo.push_back(inverse);
        if self.undo.len() > 100 {
            self.undo.pop_front();
        }
    }
}

pub(super) struct Change<'a> {
    old: &'a str,
    new: &'a str,
}
impl<'a> Change<'a> {
    pub(super) fn removed(path: &'a str) -> Self {
        Self {
            old: path,
            new: path,
        }
    }
    pub(super) fn under(path: &str, root: &str) -> bool {
        path == root || path.strip_prefix(root).is_some_and(|s| s.starts_with('/'))
    }
    pub(super) fn rebase(&self, path: &mut String) -> bool {
        if !Self::under(path, self.old) {
            return false;
        }
        path.replace_range(..self.old.len(), self.new);
        true
    }
    pub(super) fn occupied(&self, path: &str) -> bool {
        Self::under(path, self.new)
    }
}

impl Workspace {
    pub(super) fn selected_entry_index(&self) -> Option<usize> {
        let selected = self
            .tree_selection
            .as_deref()
            .or_else(|| self.tabs.get(self.active).map(|t| t.path.as_str()));
        self.entries
            .iter()
            .position(|e| selected == Some(join(&self.directory, &e.name).as_str()))
    }
    pub(super) fn tree_index(&self) -> Option<usize> {
        self.selected_entry_index()
            .or_else(|| (!self.entries.is_empty()).then_some(0))
    }
    pub(super) fn search_selected_directory(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() || self.panel != Panel::Files {
            return;
        }
        let Some(i) = self.selected_entry_index() else {
            return;
        };
        let entry = &self.entries[i];
        let directory = if entry.folder {
            join(&self.directory, &entry.name)
        } else {
            self.directory.clone()
        };
        self.tree_menu = false;
        window.dispatch_action(
            Box::new(zed_actions::search::NewSearchInDirectory { directory }),
            cx,
        );
    }
    pub(super) fn copy_project_path(
        &mut self,
        tree: bool,
        relative: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() {
            return;
        }
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let path = if tree && self.panel == Panel::Files {
            let Some(i) = self.selected_entry_index() else {
                return;
            };
            join(&self.directory, &self.entries[i].name)
        } else if !tree && self.accepts_editor_commands(window, cx) {
            self.tabs[self.active].path.clone()
        } else {
            return;
        };
        let (text, notice) = if relative {
            (path, "Chemin relatif copié")
        } else {
            match project {
                Project::Local(local) => {
                    let full = storage::projects().join(&local.name).join(path);
                    let Some(text) = full.to_str() else {
                        return self.message("Chemin non UTF-8", true, cx);
                    };
                    (text.to_owned(), "Chemin absolu copié")
                }
                Project::Server(server) => {
                    // A paired root is a virtual SFTP namespace. Never infer the Mac's host path.
                    let Some(root) = server.canonical_root.get().filter(|r| r.starts_with('/'))
                    else {
                        return self.message("Racine SSH indisponible", true, cx);
                    };
                    (
                        format!("{}/{path}", root.trim_end_matches('/')),
                        "Chemin SFTP copié",
                    )
                }
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.tree_menu = false;
        self.message(notice, false, cx);
    }
    pub(super) fn select_entry(
        &mut self,
        index: usize,
        menu: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let path = join(&self.directory, &entry.name);
        self.tree_nav.pending = None;
        self.tree_nav.caption = None;
        if menu { self.tree_nav.open=false; }
        self.tree_open_menu = false;
        self.tree_menu = menu && !(self.tree_menu && self.tree_selection.as_ref() == Some(&path));
        self.tree_selection = Some(path);
        if self.tree_menu {
            self.file_scroll.scroll_to_top_of_item(self.tree_row(index));
        } else {
            self.file_scroll.scroll_to_item(self.tree_row(index));
        }
        window.focus(&self.tree_focus, cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
    }
    pub(super) fn browse_directory(
        &mut self,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() || self.panel != Panel::Files {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let (directory, select) = if up {
            if self.directory.is_empty() {
                return;
            }
            (
                parent(&self.directory).to_owned(),
                Some(self.directory.clone()),
            )
        } else {
            let Some(entry) = self
                .tree_index()
                .and_then(|i| self.entries.get(i))
                .filter(|e| e.folder)
            else {
                return;
            };
            (join(&self.directory, &entry.name), None)
        };
        self.tree_menu = false;
        self.start(
            project,
            directory,
            Operation::List,
            Some(Completion::BrowseTree(select)),
            window,
            cx,
        );
    }
    pub(super) fn step_directory(
        &mut self,
        previous: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.tree_index() else {
            return;
        };
        let n = self.entries.len();
        let selected = self
            .tree_selection
            .as_ref()
            .is_some_and(|s| *s == join(&self.directory, &self.entries[current].name));
        let next = (usize::from(selected)..n)
            .map(|step| {
                if previous {
                    (current + n - step) % n
                } else {
                    (current + step) % n
                }
            })
            .find(|&index| self.entries[index].folder);
        if let Some(i) = next {
            self.select_entry(i, false, window, cx);
        }
    }
    pub(super) fn tree_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if key == "escape" && (self.tree_nav.open || self.tree_nav.pending.is_some()) {
            self.tree_nav = Default::default();
            self.notice.clear();
            cx.notify();
            return;
        }
        if key == "escape" && !self.tree_menu && !self.busy {
            self.entry_history.clear_clipboard();
            self.notice.clear();
            cx.notify();
            return;
        }
        let Some(i) = self.tree_index() else { return };
        match key {
            "up" => self.select_entry(i.saturating_sub(1), false, window, cx),
            "down" => self.select_entry((i + 1).min(self.entries.len() - 1), false, window, cx),
            "escape" if self.tree_menu && self.tree_open_menu => {
                self.tree_open_menu = false;
                cx.notify();
            }
            "escape" => {
                self.tree_menu = false;
                cx.notify();
            }
            "open" => self.open_tree_selection(view::entry_open::Target::PreviewTab, window, cx),
            _ => {}
        }
    }
    pub(super) fn can_rename_entry(&self) -> Result<()> {
        ensure!(
            !self.busy && !self.local_format_pending(),
            "Opération en cours"
        );
        ensure!(
            self.tabs
                .iter()
                .all(|t| t.thread.pending.is_none() && t.thread.proposal.is_none()),
            "Terminez la demande ou la revue de l’agent avant de modifier les fichiers"
        );
        Ok(())
    }
    pub(super) fn inspect_entry(
        &mut self,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() || self.panel != Panel::Files {
            return;
        }
        if let Err(e) = self.can_rename_entry() {
            return self.message(e.to_string(), true, cx);
        }
        let Some(i) = self.selected_entry_index() else {
            return;
        };
        let entry = &self.entries[i];
        let path = join(&self.directory, &entry.name);
        let folder = entry.folder;
        self.tree_selection = Some(path.clone());
        self.tree_menu = false;
        if let Some(project) = self.project.clone() {
            self.start(
                project,
                path,
                Operation::InspectRename { folder },
                Some(Completion::PrepareEntry(intent)),
                window,
                cx,
            );
        }
    }
    pub(super) fn rename_prompt(
        &mut self,
        intent: Intent,
        source: Arc<RenameSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel != Panel::Files
            || self.tree_selection.as_ref() != Some(&source.path)
            || self.form.is_some()
        {
            return;
        }
        if !source.folder
            && let Some(tab) = self.tabs.iter().find(|t| t.path == source.path)
            && tab.parent != source.parent
        {
            return self.message(storage::STALE_RENAME, true, cx);
        }
        if intent == Intent::Download {
            return self.choose_download(source, None, window, cx);
        }
        if intent == Intent::Duplicate {
            // Duplicate never reads or replaces either clipboard, even during a cut.
            return self.transfer_into(source, true, self.directory.clone(), window, cx);
        }
        if intent == Intent::Trash {
            match storage::TrashItem::from_source(&source) {
                Ok(item) => self.present(
                    Form::Trash(storage::TrashRequest::Put(item), None),
                    window,
                    cx,
                ),
                Err(e) => self.message(e.to_string(), true, cx),
            }
            return;
        }
        if intent != Intent::Rename {
            self.entry_history.clipboard = Some((intent, source));
            self.tree_menu = false;
            self.file_scroll.scroll_to_item(0);
            window.focus(&self.tree_focus, cx);
            window.dismiss_virtual_keyboard();
            cx.notify();
            return;
        }
        let name = leaf(&source.path);
        let end = if source.folder {
            name.len()
        } else {
            std::path::Path::new(name)
                .file_stem()
                .map(|s| s.len())
                .unwrap_or(name.len())
        };
        self.present(Form::RenameEntry(source), window, cx);
        self.input.update(cx, |field, cx| {
            field.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(end)])
            })
        });
    }
    pub(super) fn submit_entry_rename(
        &mut self,
        source: Arc<RenameSource>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.can_rename_entry()?;
        ensure!(
            parent(&source.path) == self.directory,
            storage::STALE_RENAME
        );
        if name == leaf(&source.path) {
            self.dismiss(window, cx);
            return Ok(());
        }
        let target = EntryTarget {
            duplicate: false,
            path: join(parent(&source.path), &name),
            expected: None,
            paste: None,
        };
        self.check_destination(&source, &target)?;
        let path = source.path.clone();
        self.dismiss(window, cx);
        self.execute(
            path,
            Operation::TransferEntry { source, target },
            window,
            cx,
        );
        Ok(())
    }
    fn check_destination(&self, source: &RenameSource, target: &EntryTarget) -> Result<()> {
        target.validate(source)?;
        let new = &target.path;
        ensure!(
            parent(new) != self.directory || !self.entries.iter().any(|e| e.name == leaf(new)),
            storage::NAME_TAKEN
        );
        ensure!(
            !self.tabs.iter().any(|t| Change::under(&t.path, new)),
            "Destination déjà ouverte"
        );
        Ok(())
    }
    pub(super) fn paste_entry(
        &mut self,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel != Panel::Files || self.form.is_some() {
            return;
        }
        let Some((intent, source)) = self.entry_history.clipboard.clone() else {
            return;
        };
        let mut dir = self.directory.clone();
        if selected
            && let Some(path) = &self.tree_selection
            && path != &source.path
            && self
                .entries
                .iter()
                .any(|e| e.folder && join(&dir, &e.name) == *path)
        {
            dir = path.clone();
        }
        self.transfer_into(source, intent == Intent::Copy, dir, window, cx)
    }
    fn transfer_into(
        &mut self,
        source: Arc<RenameSource>,
        duplicate: bool,
        dir: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.can_rename_entry() {
            return self.message(e.to_string(), true, cx);
        }
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let reserved = self
            .tabs
            .iter()
            .filter_map(|t| {
                t.path
                    .strip_prefix(&prefix)?
                    .split('/')
                    .next()
                    .map(str::to_owned)
            })
            .collect();
        let target = EntryTarget {
            duplicate,
            path: join(&dir, leaf(&source.path)),
            expected: None,
            paste: Some(reserved),
        };
        if let Err(e) = target.validate(&source) {
            return self.message(e.to_string(), true, cx);
        }
        self.tree_menu = false;
        self.execute(
            source.path.clone(),
            Operation::TransferEntry { source, target },
            window,
            cx,
        );
    }
    pub(super) fn replay_entry(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() || self.panel != Panel::Files {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        if let Err(e) = self.can_rename_entry() {
            return self.message(e.to_string(), true, cx);
        }
        let (source, target) = match self.entry_history.next(direction).cloned() {
            None => return,
            Some(Step::Move { source, target }) => (source, target),
            Some(Step::Trash(item)) => {
                return self.present(
                    Form::Trash(storage::TrashRequest::Put(item), Some(direction)),
                    window,
                    cx,
                );
            }
            Some(Step::Restore(item)) => {
                return self.restore_item(item, Some(direction), window, cx);
            }
            Some(Step::Unavailable) => {
                return self.message(
                    "Corbeille indisponible. Utilisez un projet local ou Ce Mac.",
                    true,
                    cx,
                );
            }
        };
        if let Err(e) = self
            .can_rename_entry()
            .and_then(|_| self.check_destination(&source, &target))
        {
            return self.message(e.to_string(), true, cx);
        }
        self.start(
            project,
            source.path.clone(),
            Operation::TransferEntry { source, target },
            Some(Completion::ReplayEntry(direction)),
            window,
            cx,
        );
    }
    pub(super) fn toggle_paste_open(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.settings.require_readable() {
            return self.message(e.to_string(), true, cx);
        }
        self.settings.disable_open_on_paste = !self.settings.disable_open_on_paste;
        self.settings.checkpoint(cx);
        self.tree_menu = false;
        cx.notify();
    }
    pub(super) fn entry_copied(
        &mut self,
        source: &RenameSource,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.git_report = None;
        self.git_error.clear();
        self.project_find = Default::default();
        self.tree_menu = false;
        if parent(&path) == self.directory {
            let name = leaf(&path);
            self.entries.retain(|e| e.name != name);
            self.entries.push(Entry {
                name: name.to_owned(),
                folder: source.folder,
            });
            self.entries = storage::sorted(std::mem::take(&mut self.entries));
            self.tree_selection = Some(path.clone());
            if let Some(index) = self.tree_index() {
                self.file_scroll.scroll_to_item(
                    index + 1 + usize::from(self.tabs.is_empty() && !self.closed.is_empty()),
                );
            }
            if self.panel == Panel::Files && self.form.is_none() {
                if name != leaf(&source.path) {
                    self.sidebar = true;
                    self.compact_panel = true;
                    self.inspect_entry(Intent::Rename, window, cx);
                    return;
                }
                window.focus(&self.tree_focus, cx);
                window.dismiss_virtual_keyboard();
            }
        }
        self.message(format!("Copie créée · {path}"), false, cx);
    }
    pub(super) fn entry_renamed(
        &mut self,
        source: &RenameSource,
        new: String,
        destination: DocumentParent,
        replay: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = leaf(&new);
        let moved = parent(&source.path) != parent(&new);
        let change = Change {
            old: &source.path,
            new: &new,
        };
        let remote = matches!(self.project, Some(Project::Server(_)));
        let paired = matches!(&self.project,Some(Project::Server(r)) if r.is_paired());
        self.invalidate_language_items();
        self.invalidate_blame(cx);
        self.git_report = None;
        self.git_error.clear();
        self.project_find = Default::default();
        self.rename_history.clear();
        self.finder.rename_entry(&change);
        self.history.rename_entry(&change);
        self.rename_closed(&change);
        self.move_bookmarks(&change,false,cx);
        self.skipped.retain(|p| !change.occupied(p));
        for p in &mut self.skipped {
            change.rebase(p);
        }
        self.entry_history
            .commit(source, &new, &destination, replay);
        if parent(&source.path) == self.directory {
            self.entries.retain(|e| e.name != leaf(&source.path));
            self.tree_selection = None;
        }
        if parent(&new) == self.directory {
            self.entries.retain(|e| e.name != name);
            self.entries.push(Entry {
                name: name.to_owned(),
                folder: source.folder,
            });
            self.entries = storage::sorted(std::mem::take(&mut self.entries));
            self.tree_selection = Some(new.clone());
        } else {
            change.rebase(&mut self.directory);
            if let Some(path) = self.tree_selection.as_mut() {
                change.rebase(path);
            }
        }
        if source.folder {
            for tab in &self.tabs {
                if let Some(server) = semantic::server_name(&tab.path) {
                    diagnostics::invalidate(self, server, cx);
                }
            }
        }
        self.tree_menu = false;
        for server in [
            semantic::server_name(&source.path),
            semantic::server_name(&new),
        ]
        .into_iter()
        .flatten()
        {
            diagnostics::invalidate(self, server, cx);
        }
        let owner = cx.weak_entity();
        let mut threads = Vec::new();
        let mut warning = None;
        let mirror = self.split.as_ref().and_then(|s| s.mirror.clone());
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if change.rebase(&mut t.thread.record.path) {
                threads.push(t.editor.entity_id());
            }
            for link in &mut t.thread.links {
                change.rebase(&mut link.path);
                if let Some(hit) = &mut link.hit {
                    change.rebase(&mut hit.path);
                }
            }
            if !change.rebase(&mut t.path) {
                continue;
            }
            // A move may enter an excluded directory. Consent is local to
            // this path, including when a parent is renamed.
            if t.predictions.take().is_some() {
                t.editor.update(cx, |e, cx| {
                    e.set_edit_prediction_provider::<predictions::Provider>(
                        None,
                        editor::EditPredictionRequestTrigger::ProviderChanged,
                        window,
                        cx,
                    )
                });
            }
            // Descendant directories retain their identity. A directly moved
            // file must use its new parent for the next coordinated save.
            if !source.folder {
                t.parent = destination.clone();
            }
            t.checkpoint(remote, cx);
            if source.folder || name == leaf(&source.path) {
                continue;
            }
            let language = if language_tools::matches(&t.path) {
                self.market.support(&t.path).map(|s| s.language.clone())
            } else {
                languages::load(&t.path, cx).unwrap_or_else(|e| {
                    warning = Some(e);
                    None
                })
            };
            t.buffer
                .update(cx, |b, cx| b.set_language_async(language.clone(), cx));
            t.language = language;
            if let Err(e) = self.snippets.load(&snippets::scope(t.language.as_deref())) {
                warning = Some(e);
            }
            for editor in
                std::iter::once(&t.editor).chain(mirror.as_ref().filter(|_| i == self.active))
            {
                editor.update(cx, |e, cx| {
                    e.dismiss_menus_and_popups(true, window, cx);
                    if !e.read_only(cx) {
                        semantic::completion::attach(
                            e,
                            owner.clone(),
                            paired && semantic::server_name(&t.path).is_some(),
                            self.snippets.clone(),
                        );
                    }
                });
            }
        }
        for thread in threads {
            self.save_thread(thread, cx);
        }
        if let Some(i) = self.tree_index() {
            self.file_scroll.scroll_to_item(
                i + 1 + usize::from(self.tabs.is_empty() && !self.closed.is_empty()),
            );
        }
        self.remember(cx);
        if let Some(e) = warning {
            self.message(
                format!("Renommé · Langage ou extraits indisponibles · {e:#}"),
                true,
                cx,
            );
        } else if moved {
            self.message(format!("Déplacé vers {new}"), false, cx);
        } else {
            self.message(format!("Renommé en {name}"), false, cx);
        }
        if self.panel == Panel::Files && self.form.is_none() && (self.compact_panel || self.sidebar)
        {
            window.focus(&self.tree_focus, cx);
            window.dismiss_virtual_keyboard();
        }
    }
}
