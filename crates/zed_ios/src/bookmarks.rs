use super::*;
use editor::{MultiBuffer, MultiBufferOffset, SelectionEffects, ToOffset, scroll::Autoscroll};
use language::Point;
use project::bookmark_store::Bookmark;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

actions!(project_bookmarks, [Toggle]);

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub row: u32,
    pub label: String,
}

type Files = BTreeMap<String, Vec<Saved>>;
pub(crate) type Catalog = BTreeMap<String, Files>;
pub(super) type Marks = Rc<RefCell<Vec<Bookmark>>>;

#[derive(Clone)]
pub(super) struct Prompt {
    pub clear: bool,
    pub label: String,
    scope: String,
    owner: Option<gpui::EntityId>,
    anchors: Vec<language::Anchor>,
    editing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Toggle,
    Name,
    Edit,
    Next,
    Previous,
    Find,
    View,
    Clear,
}

pub(super) const COMMANDS: [(&str, &str, Action); 8] = [
    (
        "editor::ToggleBookmark",
        "Basculer le signet",
        Action::Toggle,
    ),
    (
        "editor::ToggleBookmarkWithLabel",
        "Basculer avec un nom…",
        Action::Name,
    ),
    ("editor::EditBookmark", "Renommer le signet…", Action::Edit),
    ("editor::GoToNextBookmark", "Signet suivant", Action::Next),
    (
        "editor::GoToPreviousBookmark",
        "Signet précédent",
        Action::Previous,
    ),
    (
        "project_bookmarks::Toggle",
        "Signets du projet",
        Action::Find,
    ),
    (
        "editor::ViewBookmarks",
        "Voir les extraits des signets",
        Action::View,
    ),
    (
        "workspace::ClearBookmarks",
        "Effacer les signets du projet…",
        Action::Clear,
    ),
];

fn positions(doc: &Document, cx: &App) -> BTreeMap<u32, Bookmark> {
    let text = doc.buffer.read(cx).text_snapshot();
    doc.marks
        .borrow()
        .iter()
        .filter(|b| text.can_resolve(&b.anchor))
        .map(|b| (b.anchor.summary::<Point>(&text).row, b.clone()))
        .collect()
}

fn rows(doc: &Document, cx: &App) -> Vec<Saved> {
    positions(doc, cx)
        .into_iter()
        .map(|(row, b)| Saved {
            row,
            label: b.label,
        })
        .collect()
}

impl Workspace {
    fn bookmark_scope(&self) -> Result<String> {
        self.settings.require_readable()?;
        self.project
            .as_ref()
            .context("Ouvrez un projet")?
            .bookmark_scope(&self.settings)
    }

    pub(super) fn attach_bookmarks(
        &self,
        project: Option<&Project>,
        path: &str,
        buffer: &Entity<Buffer>,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Marks {
        let text = buffer.read(cx).text_snapshot();
        let mut entries = Vec::new();
        if let Some(saved) = project
            .and_then(|p| p.bookmark_scope(&self.settings).ok())
            .and_then(|scope| self.settings.bookmarks.get(&scope)?.get(path))
        {
            for item in saved {
                if item.row <= text.max_point().row {
                    entries.push(Bookmark {
                        anchor: text.anchor_after(Point::new(item.row, 0)),
                        label: item.label.clone(),
                    });
                }
            }
        }
        let entries = Rc::new(RefCell::new(entries));
        let target = editor.entity_id();
        let view = cx.weak_entity();
        let addon = editor::StandaloneBookmarks {
            entries: entries.clone(),
            toggle: Rc::new(move |row, cx| {
                if let Err(error) = view.update(cx, |w, cx| {
                    if w.form.is_none()
                        && !w.busy
                        && let Some(doc) = w.tabs.iter().find(|d| d.editor.entity_id() == target)
                    {
                        if let Err(error) =
                            w.toggle_rows(doc.editor.clone(), BTreeSet::from([row]), cx)
                        {
                            w.message(error.to_string(), true, cx);
                        }
                    }
                }) {
                    eprintln!("Signet fermé · {error}");
                }
            }),
        };
        editor.update(cx, |e, cx| {
            e.register_addon(addon);
            e.set_show_bookmarks(true, cx)
        });
        entries
    }

    pub(super) fn store_marks(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(doc) = self
            .tabs
            .iter()
            .find(|d| d.editor == *editor && d.draft_title.is_none())
        else {
            return;
        };
        if doc.marks.borrow().is_empty() {
            return;
        }
        self.persist_marks(editor, cx);
    }

    fn persist_marks(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(doc) = self.tabs.iter().find(|d| d.editor == *editor) else {
            return;
        };
        let Ok(scope) = self.bookmark_scope() else {
            return;
        };
        let next = rows(doc, cx);
        let files = self.settings.bookmarks.entry(scope.clone()).or_default();
        if next.is_empty() {
            files.remove(&doc.path);
            if files.is_empty() {
                self.settings.bookmarks.remove(&scope);
            }
        } else if files.get(&doc.path) == Some(&next) {
            return;
        } else {
            files.insert(doc.path.clone(), next);
        }
        self.settings.checkpoint(cx);
        editor.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub(super) fn move_bookmarks(
        &mut self,
        change: &entry_rename::Change<'_>,
        remove: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok(scope) = self.bookmark_scope() else {
            return;
        };
        let Some(files) = self.settings.bookmarks.get_mut(&scope) else {
            return;
        };
        let old = std::mem::take(files);
        for (mut path, records) in old {
            if change.occupied(&path) {
                continue;
            }
            if !remove {
                change.rebase(&mut path);
            }
            files.insert(path, records);
        }
        self.settings.checkpoint(cx);
    }

    fn toggle_rows(
        &mut self,
        editor: Entity<Editor>,
        targets: BTreeSet<u32>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.bookmark_scope()?;
        let doc = self
            .tabs
            .iter()
            .find(|d| d.editor == editor && d.draft_title.is_none())
            .context("Enregistrez le fichier avant de créer un signet")?;
        let mut marks = positions(doc, cx);
        let text = doc.buffer.read(cx).text_snapshot();
        let remove = targets.iter().all(|row| marks.contains_key(row));
        for row in targets {
            ensure!(row <= text.max_point().row, "Position périmée");
            if remove {
                marks.remove(&row);
            } else {
                marks.entry(row).or_insert_with(|| Bookmark {
                    anchor: text.anchor_after(Point::new(row, 0)),
                    label: String::new(),
                });
            }
        }
        *doc.marks.borrow_mut() = marks.into_values().collect();
        self.persist_marks(&editor, cx);
        Ok(())
    }

    pub(super) fn bookmark_action(
        &mut self,
        action: Action,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == Action::Find && self.browsing_marks() {
            return self.dismiss(win, cx);
        }
        if self.busy || self.form.is_some() {
            return;
        }
        if let Err(error) = self.run_bookmark(action, win, cx) {
            self.message(error.to_string(), true, cx)
        }
    }

    fn run_bookmark(
        &mut self,
        action: Action,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let scope = self.bookmark_scope()?;
        if matches!(action, Action::Find | Action::View) {
            return self.open_bookmarks(scope, action == Action::View, win, cx);
        }
        if action == Action::Clear {
            ensure!(
                self.settings
                    .bookmarks
                    .get(&scope)
                    .is_some_and(|files| !files.is_empty()),
                "Aucun signet dans le projet"
            );
            self.present(
                Form::Bookmark(Prompt {
                    scope,
                    owner: None,
                    editing: false,
                    clear: true,
                    anchors: vec![],
                    label: String::new(),
                }),
                win,
                cx,
            );
            return Ok(());
        }
        let doc = self
            .tabs
            .get(self.active)
            .filter(|d| d.draft_title.is_none())
            .context("Ouvrez un fichier enregistré")?;
        let editor = doc.editor.clone();
        let text = doc.buffer.read(cx).text_snapshot();
        let marks = positions(doc, cx);
        let e = editor.read(cx);
        let multi = e.buffer().read(cx).snapshot(cx);
        let offset = e.selections.newest_anchor().head().to_offset(&multi).0;
        let current = text.offset_to_point(offset).row;
        if matches!(action, Action::Next | Action::Previous) {
            let offsets: Vec<_> = marks
                .values()
                .map(|m| text.offset_for_anchor(&m.anchor))
                .collect();
            let at = if action == Action::Next {
                offsets
                    .iter()
                    .find(|&&i| i > offset)
                    .or_else(|| offsets.first())
            } else {
                offsets
                    .iter()
                    .rfind(|&&i| i < offset)
                    .or_else(|| offsets.last())
            }
            .copied()
            .context("Aucun signet dans ce fichier")?;
            self.compact_panel = false;
            self.record_location(cx);
            let at = MultiBufferOffset(at);
            editor.update(cx, |e, cx| {
                e.change_selections(
                    SelectionEffects::scroll(Autoscroll::center()).unfold(),
                    win,
                    cx,
                    |s| s.select_ranges([at..at]),
                )
            });
            self.focus(win, cx);
            return Ok(());
        }
        let mut targets: BTreeSet<_> = e
            .selections
            .disjoint_anchors()
            .iter()
            .map(|s| text.offset_to_point(s.head().to_offset(&multi).0).row)
            .collect();
        targets.insert(current);
        if action == Action::Toggle
            || action == Action::Name && targets.iter().all(|row| marks.contains_key(row))
        {
            return self.toggle_rows(editor, targets, cx);
        }
        let editing = action == Action::Edit;
        let (anchors, label) = if editing {
            let mark = marks
                .get(&current)
                .context("Aucun signet sur cette ligne")?;
            (vec![mark.anchor], mark.label.clone())
        } else {
            (
                targets
                    .into_iter()
                    .filter(|row| !marks.contains_key(row))
                    .map(|row| text.anchor_after(Point::new(row, 0)))
                    .collect(),
                String::new(),
            )
        };
        self.present(
            Form::Bookmark(Prompt {
                scope,
                owner: Some(editor.entity_id()),
                anchors,
                label,
                editing,
                clear: false,
            }),
            win,
            cx,
        );
        Ok(())
    }

    pub(super) fn submit_bookmark(
        &mut self,
        prompt: Prompt,
        label: String,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(prompt.scope == self.bookmark_scope()?, "Projet modifié");
        if prompt.clear {
            self.settings.bookmarks.remove(&prompt.scope);
            for tab in &self.tabs {
                tab.marks.borrow_mut().clear();
                tab.editor.update(cx, |_, cx| cx.notify());
            }
            self.settings.checkpoint(cx);
        } else {
            ensure!(
                label.len() <= 1024 && !label.chars().any(char::is_control),
                "Nom invalide · 1 024 octets maximum"
            );
            let tab = self
                .tabs
                .get(self.active)
                .filter(|d| Some(d.editor.entity_id()) == prompt.owner)
                .context("Onglet modifié")?;
            let text = tab.buffer.read(cx).text_snapshot();
            let mut marks = positions(tab, cx);
            for anchor in prompt.anchors {
                ensure!(text.can_resolve(&anchor), "Position périmée");
                let row = anchor.summary::<Point>(&text).row;
                ensure!(marks.contains_key(&row) == prompt.editing, "Signet modifié");
                marks.insert(
                    row,
                    Bookmark {
                        anchor,
                        label: label.clone(),
                    },
                );
            }
            *tab.marks.borrow_mut() = marks.into_values().collect();
            self.persist_marks(&tab.editor.clone(), cx);
        }
        self.dismiss(win, cx);
        Ok(())
    }
}

struct Item {
    label: String,
    line: u32,
    dest: project_find::Destination,
    anchor: language::Anchor,
}
pub(super) struct Browser {
    pub preview: bool,
    pub viewer: Option<Entity<Editor>>,
    entries: Vec<Item>,
}
impl Browser {
    pub fn new(overview: bool) -> Self {
        Self {
            preview: overview,
            viewer: None,
            entries: Vec::new(),
        }
    }
    pub fn destination(&self, id: usize) -> Option<project_find::Destination> {
        Some(self.entries.get(id)?.dest.clone())
    }
    pub fn rows(&self, input: &str) -> Vec<symbols::Row> {
        let row = |id: usize| {
            let e = &self.entries[id];
            symbols::Row {
                id,
                label: e.label.clone().into(),
                path: Arc::from(e.dest.path.as_str()),
                line: e.line,
                depth: 0,
                ancestor: false,
            }
        };
        if input.is_empty() {
            return (0..self.entries.len()).map(row).collect();
        }
        if input.len() > 1024 {
            return Vec::new();
        }
        let candidates = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                fuzzy_nucleo::StringMatchCandidate::new(i, format!("{} {}", e.label, e.dest.path))
            })
            .collect::<Vec<_>>();
        fuzzy_nucleo::match_strings(&candidates, input, Default::default())
            .into_iter()
            .map(|m| row(m.candidate_id))
            .collect()
    }
    fn populate(
        &mut self,
        files: Vec<(String, String, Vec<Saved>)>,
        win: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> usize {
        let multi =
            cx.new(|_| MultiBuffer::new(language::Capability::Read).with_title("Signets".into()));
        let mut titles = editor::ExcerptTitles::default();
        let mut stale = 0;
        for (path, source, records) in files {
            let hash = crate::project_search::hash(&source);
            let buffer = cx.new(|cx| {
                let mut buffer = Buffer::local_normalized(
                    language::Rope::from(source.as_str()),
                    language::LineEnding::Unix,
                    cx,
                );
                if let Ok(Some(language)) = languages::load(&path, cx) {
                    buffer.set_language(Some(language), cx);
                }
                buffer
            });
            let text = buffer.read(cx).text_snapshot();
            titles.0.insert(text.remote_id(), path.clone());
            let mut ranges = Vec::new();
            for record in records {
                let row = record.row;
                if row > text.max_point().row {
                    stale += 1;
                    continue;
                }
                let at = Point::new(row, 0);
                let start = text.point_to_offset(at);
                let line = &source[start..start + text.line_len(row) as usize];
                let label = if !record.label.is_empty() {
                    record.label
                } else if line.trim().is_empty() {
                    format!("Ligne {}", row + 1)
                } else {
                    line.trim().chars().take(240).collect()
                };
                self.entries.push(Item {
                    label,
                    line: row + 1,
                    dest: project_find::Destination {
                        path: path.clone(),
                        hash,
                        range: start..start,
                    },
                    anchor: text.anchor_after(at),
                });
                ranges.push(at..Point::new(row, text.line_len(row)));
            }
            if !ranges.is_empty() {
                multi.update(cx, |m, cx| m.set_excerpts_for_buffer(buffer, ranges, 2, cx));
            }
        }
        if !self.entries.is_empty() {
            self.viewer = Some(cx.new(|cx| {
                let mut e = Editor::for_multibuffer(multi, None, win, cx);
                e.register_addon(titles);
                e.set_read_only(true);
                e
            }));
        }
        stale
    }
}

impl Workspace {
    pub(super) fn browsing_marks(&self) -> bool {
        self.symbols.as_ref().is_some_and(|s| s.bookmarks.is_some())
    }

    fn open_bookmarks(
        &mut self,
        scope: String,
        overview: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let project = self.project.clone().context("Projet fermé")?;
        let pin = match &project {
            Project::Server(r) => {
                self.profiles.require_key_ready()?;
                storage::pin(r, &self.settings)
            }
            _ => None,
        };
        let mut files = self
            .settings
            .bookmarks
            .get(&scope)
            .cloned()
            .unwrap_or_default();
        let mut buffers = BTreeMap::new();
        for doc in self.tabs.iter().filter(|d| d.draft_title.is_none()) {
            let records = rows(doc, cx);
            if records.is_empty() {
                files.remove(&doc.path);
                continue;
            }
            files.insert(doc.path.clone(), records);
            buffers.insert(doc.path.clone(), doc.editor.read(cx).text(cx));
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.symbols = Some(symbols::Picker::bookmarks(
            (self.sidebar, self.compact_panel),
            overview,
            stop.clone(),
        ));
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Symbols, win, cx);
        let owner = self.input.entity_id();
        let task = cx.background_spawn(async move {
            let mut loaded = Vec::new();
            let mut skipped = 0;
            let mut remaining = 16 * 1024 * 1024;
            for (path, records) in files {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let text = if let Some(source) = buffers.remove(&path) {
                    source
                } else {
                    let Ok(Reply::Document(mut source, ..)) =
                        storage::perform(&project, &path, &Operation::Read, pin.clone())
                    else {
                        skipped += records.len();
                        continue;
                    };
                    language::LineEnding::normalize(&mut source);
                    source
                };
                if text.len() > remaining {
                    skipped += records.len();
                    continue;
                }
                remaining -= text.len();
                loaded.push((path, text, records));
            }
            (loaded, skipped)
        });
        cx.spawn_in(win, async move |view, cx| {
            let (loaded, skipped) = task.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                if w.input.entity_id() != owner || w.bookmark_scope().ok().as_ref() != Some(&scope)
                {
                    return;
                }
                let Some(state) = w.symbols.as_mut() else {
                    return;
                };
                let Some(browser) = state.bookmarks.as_mut() else {
                    return;
                };
                let skipped = skipped + browser.populate(loaded, win, cx);
                state.pending = false;
                if skipped > 0 {
                    state.message = format!(
                        "{skipped} signet(s) indisponible(s) · fichier, ligne ou limite de 16 Mio"
                    )
                }
                w.filter_symbols(cx);
                w.follow_bookmark(win, cx);
                cx.notify();
            }) {
                eprintln!("Signets fermés · {error}")
            }
        })
        .detach();
        Ok(())
    }

    pub(super) fn follow_bookmark(&self, win: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.symbols.as_ref() else {
            return;
        };
        let Some(browser) = state.bookmarks.as_ref().filter(|b| b.preview) else {
            return;
        };
        let Some(viewer) = &browser.viewer else {
            return;
        };
        let Some(item) = state
            .rows
            .get(state.selected)
            .and_then(|r| browser.entries.get(r.id))
        else {
            return;
        };
        viewer.update(cx, |e, cx| {
            let snap = e.buffer().read(cx).snapshot(cx);
            if let Some(anchor) = snap.anchor_in_buffer(item.anchor) {
                e.change_selections(
                    SelectionEffects::scroll(Autoscroll::center()),
                    win,
                    cx,
                    |s| s.select_anchor_ranges([anchor..anchor]),
                );
            }
        });
    }
}
