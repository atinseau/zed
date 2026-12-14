//! The server and local container own the recovery records. Losing the
//! workspace undo stack must never make a trashed file unrecoverable.
use super::*;
use entry_rename::{Change, Direction, Step};
use storage::{TrashItem, TrashRequest};

impl Workspace {
    pub(super) fn list_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        self.tree_menu = false;
        self.execute(
            String::new(),
            Operation::Trash(TrashRequest::List),
            window,
            cx,
        );
    }
    pub(super) fn trash_blocker(&self, item: &TrashItem, cx: &App) -> Option<String> {
        self.tabs
            .iter()
            .find(|t| {
                Change::under(&t.path, &item.path) && (t.dirty || t.buffer.read(cx).is_dirty())
            })
            .map(|t| {
                format!(
                    "Enregistrez « {} » avant de continuer. Le brouillon reste ouvert.",
                    t.path
                )
            })
    }
    pub(super) fn confirm_trash(
        &mut self,
        mut request: TrashRequest,
        replay: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.can_rename_entry()?;
        let project = self.project.clone().context("Projet fermé")?;
        let item = match &mut request {
            TrashRequest::List => return Ok(()),
            TrashRequest::Put(i) => {
                if let Some(reason) = self.trash_blocker(i, cx) {
                    anyhow::bail!(reason)
                }
                // Every trip to the trash gets a distinct receipt, including redo.
                i.id = uuid::Uuid::new_v4().to_string();
                i.timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis() as u64;
                i
            }
            TrashRequest::Restore(i) => {
                ensure!(
                    !self.tabs.iter().any(|t| Change::under(&t.path, &i.path)),
                    "Fermez d’abord les onglets homonymes"
                );
                i
            }
        };
        let path = item.path.clone();
        if self.form.is_some() {
            self.dismiss(window, cx)
        }
        self.start(
            project,
            path,
            Operation::Trash(request),
            replay.map(Completion::ReplayEntry),
            window,
            cx,
        );
        Ok(())
    }
    pub(super) fn restore_item(
        &mut self,
        item: TrashItem,
        replay: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.confirm_trash(TrashRequest::Restore(item), replay, window, cx) {
            self.message(e.to_string(), true, cx)
        }
    }
    pub(super) fn trash_reply(
        &mut self,
        request: TrashRequest,
        mut records: Vec<TrashItem>,
        replay: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (item, restore) = match request {
            TrashRequest::List => {
                if records.iter().any(|i| i.validate().is_err()) {
                    return self.message("Corbeille illisible", true, cx);
                }
                records.sort_unstable_by_key(|i| std::cmp::Reverse(i.timestamp));
                self.present(Form::TrashList(records.into()), window, cx);
                return;
            }
            TrashRequest::Put(i) => (i, false),
            TrashRequest::Restore(i) => (i, true),
        };
        self.invalidate_language_items();
        self.invalidate_blame(cx);
        self.git_report = None;
        self.git_error.clear();
        self.project_find = Default::default();
        self.rename_history.clear();
        self.tree_menu = false;
        let path = &item.path;
        let mut unsaved = false;
        if !restore {
            for i in (0..self.tabs.len()).rev() {
                let tab = &self.tabs[i];
                if Change::under(&tab.path, path) {
                    if tab.dirty || tab.buffer.read(cx).is_dirty() {
                        unsaved = true;
                        continue;
                    }
                    self.close(i, window, cx);
                }
            }
            // Prune closed tabs, quick-open recents and navigation anchors.
            let remove = Change::removed(path);
            self.finder.rename_entry(&remove);
            self.history.rename_entry(&remove);
            self.rename_closed(&remove);
            self.move_bookmarks(&remove,true,cx);
            self.skipped.retain(|p| !remove.occupied(p));
            if self
                .entry_history
                .clipboard()
                .is_some_and(|s| Change::under(&s.path, path))
            {
                self.entry_history.clear_clipboard()
            }
        }
        let reload = !restore && Change::under(&self.directory, path);
        if reload {
            self.directory = parent(path).to_owned();
            self.entries.clear();
        }
        if self.directory == parent(path) {
            self.entries.retain(|e| e.name != leaf(path));
            self.tree_selection = restore.then(|| path.clone());
            if restore {
                self.entries.push(Entry {
                    name: leaf(path).to_owned(),
                    folder: item.folder,
                });
                self.entries = storage::sorted(std::mem::take(&mut self.entries));
            }
        }
        let message = if unsaved {
            format!("Corbeille · {path} · Brouillon conservé. Enregistrez une copie.")
        } else if restore {
            format!("Restauration · {path}")
        } else {
            format!("Corbeille · {path}")
        };
        if restore && replay.is_none() {
            self.entry_history.remove_receipt(&item.id);
        }
        self.entry_history.advance(
            if restore {
                Step::Trash(item)
            } else {
                Step::Restore(item)
            },
            replay,
        );
        self.remember(cx);
        self.panel = Panel::Files;
        self.sidebar = true;
        self.compact_panel = true;
        window.focus(&self.tree_focus, cx);
        window.dismiss_virtual_keyboard();
        self.message(message, unsaved, cx);
        if reload {
            self.execute(self.directory.clone(), Operation::List, window, cx)
        }
    }
}
