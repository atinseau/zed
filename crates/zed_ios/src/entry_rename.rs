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
    Cut,
    Copy,
}
#[derive(Clone, Copy)]
pub(super) enum Direction {
    Undo,
    Redo,
}
#[derive(Clone)]
struct Step {
    source: Arc<RenameSource>,
    target: EntryTarget,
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
            if step.source.folder
                && step.source.path == update.relative
                && step.source.version == update.before
            {
                Arc::make_mut(&mut step.source).version = after.clone();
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
        Some(format!(
            "{verb} · {} → {}",
            step.source.path, step.target.path
        ))
    }
    // Only advance after the filesystem has accepted the operation.
    fn commit(
        &mut self,
        source: &RenameSource,
        new: &str,
        destination: &DocumentParent,
        replay: Option<Direction>,
    ) {
        let inverse = Step {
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
                *clip = inverse.source.clone();
                *kind = Intent::Copy;
            } else {
                Change {
                    old: &source.path,
                    new,
                }
                .rebase(&mut Arc::make_mut(clip).path);
            }
        }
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
impl Change<'_> {
    fn under(path: &str, root: &str) -> bool {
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
    pub(super) fn tree_index(&self) -> Option<usize> {
        let selected = self
            .tree_selection
            .as_deref()
            .or_else(|| self.tabs.get(self.active).map(|t| t.path.as_str()));
        self.entries
            .iter()
            .position(|e| selected == Some(join(&self.directory, &e.name).as_str()))
            .or_else(|| (!self.entries.is_empty()).then_some(0))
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
        self.tree_menu = menu && !(self.tree_menu && self.tree_selection.as_ref() == Some(&path));
        self.tree_selection = Some(path);
        self.file_scroll.scroll_to_item(
            index + 1 + usize::from(self.tabs.is_empty() && !self.closed.is_empty()),
        );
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
            "escape" => {
                self.tree_menu = false;
                cx.notify();
            }
            "open" => {
                let e = &self.entries[i];
                if e.folder {
                    self.browse_directory(false, window, cx);
                } else {
                    self.choose(join(&self.directory, &e.name), false, window, cx);
                }
            }
            _ => {}
        }
    }
    fn can_rename_entry(&self) -> Result<()> {
        ensure!(
            !self.busy && !self.html_format_pending(),
            "Opération en cours"
        );
        ensure!(
            self.tabs
                .iter()
                .all(|t| t.thread.pending.is_none() && t.thread.proposal.is_none()),
            "Terminez la demande ou la revue de l’agent avant le renommage"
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
        let Some(i) = self.tree_index() else { return };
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
        if let Err(e) = self.can_rename_entry() {
            return self.message(e.to_string(), true, cx);
        }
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
            duplicate: intent == Intent::Copy,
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
        let Some(Step { source, target }) = self.entry_history.next(direction).cloned() else {
            return;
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
        self.entry_history.redo.clear();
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
        self.invalidate_html();
        self.invalidate_blame(cx);
        self.git_report = None;
        self.git_error.clear();
        self.project_find = Default::default();
        self.rename_history.clear();
        self.finder.rename_entry(&change);
        self.history.rename_entry(&change);
        self.rename_closed(&change);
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
            // Descendant directories retain their identity. A directly moved
            // file must use its new parent for the next coordinated save.
            if !source.folder {
                t.parent = destination.clone();
            }
            t.checkpoint(remote, cx);
            if source.folder || name == leaf(&source.path) {
                continue;
            }
            let language = if html::matches(&t.path) {
                self.market.html.as_ref().map(|s| s.language.clone())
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
