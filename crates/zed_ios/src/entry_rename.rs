//! Project panel renames do not create a new Editor. A live buffer can have
//! edits, two views, pending checkpoints and undo history at the same time.
use super::*;
use editor::{MultiBufferOffset, SelectionEffects};
use std::sync::Arc;
use storage::RenameSource;

actions!(
    project_panel,
    [
        Rename,
        OpenContextMenu,
        NewDirectory,
        NewFile,
        Open,
        Undo,
        Redo
    ]
);

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Undo,
    Redo,
}
#[derive(Clone)]
struct Step {
    source: Arc<RenameSource>,
    name: String,
}
#[derive(Default)]
pub(super) struct History {
    undo: std::collections::VecDeque<Step>,
    redo: Vec<Step>,
}
impl History {
    pub(super) fn refresh_parent(&mut self, path: &str, update: storage::ParentUpdate) {
        let Some(after) = update.after else { return };
        for step in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if step.source.folder
                && step.source.path == path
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
        Some(format!("{verb} · {} → {}", step.source.path, step.name))
    }
    // Only advance after the filesystem has accepted the operation.
    fn commit(&mut self, source: &RenameSource, new: &str, replay: Option<Direction>) {
        let inverse = Step {
            source: Arc::new(RenameSource {
                path: new.to_owned(),
                ..source.clone()
            }),
            name: leaf(&source.path).to_owned(),
        };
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
    pub(super) fn tree_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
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
                self.choose(join(&self.directory, &e.name), e.folder, window, cx)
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
    pub(super) fn inspect_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.execute(path, Operation::InspectRename { folder }, window, cx);
    }
    pub(super) fn rename_prompt(
        &mut self,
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
        self.check_destination(&source, &name)?;
        let path = source.path.clone();
        self.dismiss(window, cx);
        self.execute(path, Operation::Rename { source, name }, window, cx);
        Ok(())
    }
    fn check_destination(&self, source: &RenameSource, name: &str) -> Result<()> {
        let new = source.destination(name)?;
        ensure!(
            parent(&source.path) != self.directory || !self.entries.iter().any(|e| e.name == name),
            storage::NAME_TAKEN
        );
        ensure!(
            !self.tabs.iter().any(|t| Change::under(&t.path, &new)),
            "Destination déjà ouverte"
        );
        Ok(())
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
        let Some(Step { source, name }) = self.entry_history.next(direction).cloned() else {
            return;
        };
        if let Err(e) = self
            .can_rename_entry()
            .and_then(|_| self.check_destination(&source, &name))
        {
            return self.message(e.to_string(), true, cx);
        }
        self.start(
            project,
            source.path.clone(),
            Operation::Rename { source, name },
            Some(Completion::ReplayEntry(direction)),
            window,
            cx,
        );
    }
    pub(super) fn entry_renamed(
        &mut self,
        source: &RenameSource,
        name: &str,
        replay: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = join(parent(&source.path), name);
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
        self.entry_history.commit(source, &new, replay);
        if parent(&source.path) == self.directory {
            if let Some(entry) = self
                .entries
                .iter_mut()
                .find(|e| e.name == leaf(&source.path))
            {
                entry.name = name.to_owned();
            }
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
            // Both names use the same parent descriptor. Descendant directories
            // also keep their identity when their ancestor moves.
            t.checkpoint(remote, cx);
            if source.folder {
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
