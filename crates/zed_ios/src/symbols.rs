use super::*;
use crate::project_search::{Plan, hash};
use editor::ToOffset;
use language::{Outline, OutlineItem};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const MAX_SYMBOLS: usize = 12_000;

struct Location {
    path: Arc<str>,
    hash: [u8; 32],
    line: u32,
    source: Option<Arc<str>>,
}

#[derive(Default)]
struct Builder {
    items: Vec<OutlineItem<usize>>,
    locations: Vec<Location>,
    partial: bool,
    label_bytes: usize,
    capture_source: bool,
}

impl Builder {
    fn append(&mut self, path: String, snapshot: language::BufferSnapshot) {
        let path: Arc<str> = path.into();
        let text = snapshot.text();
        let digest = hash(&text);
        let source = self.capture_source.then(|| Arc::<str>::from(text));
        let items = snapshot.outline_items_as_offsets_containing(0..snapshot.len(), true, None);
        for item in items {
            // Outline constructs a full ancestor path for each candidate.
            self.label_bytes += item.text.len();
            if self.items.len() >= MAX_SYMBOLS || self.label_bytes > 512 * 1024 {
                self.partial = true;
                break;
            }
            if item.depth > 32 || item.text.len() > 1024 {
                self.partial = true;
                continue;
            }
            self.locations.push(Location {
                path: path.clone(),
                hash: digest,
                source: source.clone(),
                line: snapshot.offset_to_point(item.range.start).row + 1,
            });
            self.items.push(item);
        }
    }

    fn finish(self) -> Index {
        Index {
            outline: Outline::new(self.items),
            locations: self.locations,
            partial: self.partial,
        }
    }
}
pub(super) struct Index {
    pub(super) outline: Outline<usize>,
    locations: Vec<Location>,
    pub(super) partial: bool,
}

impl Index {
    pub(super) fn document(path: String, snapshot: language::BufferSnapshot) -> Self {
        let mut builder = Builder::default();
        builder.append(path, snapshot);
        builder.finish()
    }

    pub(super) fn path(&self, id: usize) -> Option<&str> {
        self.locations.get(id).map(|location| location.path.as_ref())
    }

    pub(super) fn excerpt(&self, id: usize, scope: String) -> Result<crate::agent_context::SymbolAttachment> {
        let location = self.locations.get(id).context("Emplacement du symbole indisponible")?;
        let item = self.outline.items.get(id).context("Symbole indisponible")?;
        let name = item.name_ranges.iter().filter_map(|range| item.text.get(range.clone())).collect::<Vec<_>>().join(" ");
        crate::agent_context::SymbolAttachment::from_range(
            scope,
            location.path.to_string(),
            if name.is_empty() { item.text.to_string() } else { name },
            location.source.as_deref().context("Source du symbole indisponible")?,
            item.range.clone(),
        )
    }

    pub(super) fn line(&self, id: usize) -> u32 {
        self.locations[id].line
    }
}

pub(super) struct Row {
    pub label: SharedString,
    pub path: Arc<str>,
    pub depth: usize,
    pub line: u32,
    pub ancestor: bool,
    pub id: usize,
}

pub(super) struct Picker {
    pub previous: (bool, bool),
    pub project: bool,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub pending: bool,
    pub message: String,
    pub scroll: gpui::UniformListScrollHandle,
    pub revision: usize,
    pub input: String,
    cancelled: Arc<AtomicBool>,
    index: Option<Arc<Index>>,
    pub lookup: Option<semantic::Lookup>,
    pub bookmarks: Option<bookmarks::Browser>,
    cursor: Option<usize>,
}

impl Picker {
    pub fn lookup(previous: (bool, bool), method: Method) -> Self {
        let mut picker=Self::empty(previous,Arc::new(AtomicBool::new(false)));
        picker.lookup=Some(semantic::Lookup {calls:None,method,report:None});
        picker
    }
    pub fn bookmarks(previous:(bool,bool),overview:bool,stop:Arc<AtomicBool>)->Self{
        let mut picker=Self::empty(previous,stop);
        picker.bookmarks=Some(bookmarks::Browser::new(overview));
        picker
    }
    fn empty(previous:(bool,bool),cancelled:Arc<AtomicBool>)->Self{
        Self {
            previous,
            project: true,
            rows: Vec::new(),
            selected: 0,
            pending: true,
            message: String::new(),
            scroll: gpui::UniformListScrollHandle::new(),
            revision: 0,
            input: String::new(),
            cancelled,
            index:None, cursor:None, bookmarks:None, lookup:None,
        }
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Workspace {
    pub(super) fn project_symbol_index(
        &self,
        agent: bool,
        cancelled: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Result<gpui::Task<Result<Index>>> {
        let project = self.project.clone().context("Ouvrez un projet")?;
        if matches!(project, Project::Server(_))
            && let Err(error) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
        {
            return Err(error);
        }
        let settings = matches!(project, Project::Server(_)).then(|| self.settings.snapshot());
        let languages = self.market.languages();
        let mut plan = Plan::symbols(
            languages.html.is_some(),
            languages.toml.is_some(),
            agent,
            cancelled.clone(),
        );
        plan.buffers = self
            .tabs
            .iter()
            .filter(|t| t.draft_title.is_none() && (!agent || crate::agent_tools::permitted(&t.path)))
            .map(|t| (t.path.clone(), t.editor.read(cx).text(cx)))
            .collect();
        let load = cx.background_spawn(async move {
            let pin = match (&project, settings) {
                (Project::Server(remote), Some(settings)) => storage::pin(remote, &settings),
                _ => None,
            };
            let Reply::Matches(mut result) =
                storage::perform(&project, "", &Operation::Search(Arc::new(plan)), pin)?
            else {
                anyhow::bail!("Connexion non vérifiée")
            };
            result.sources.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            anyhow::Ok(result)
        });
        let stop = cancelled.clone();
        Ok(cx.spawn(async move |view, cx| {
            let report = load.await?;
            let mut builder = Builder {
                capture_source: agent,
                partial: report.truncated || report.skipped > 0,
                ..Default::default()
            };
            let executor = cx.background_executor().clone();
            for (path, text) in report.sources {
                ensure!(!stop.load(Ordering::Relaxed), "Analyse annulée");
                if builder.items.len() >= MAX_SYMBOLS || builder.label_bytes > 512 * 1024 {
                    builder.partial = true;
                    break;
                }
                let languages = languages.clone();
                let prepared = executor
                    .spawn(async move {
                        let lang = languages.prepare(&path)?;
                        anyhow::Ok((path, language::Rope::from(text.as_str()), lang))
                    })
                    .await;
                let Ok((path, text, Some(lang))) = prepared else {
                    builder.partial = true;
                    continue;
                };
                let task = view.update(cx, |_, cx| {
                    Buffer::build_snapshot(text, Some(lang), None, None, cx)
                })?;
                builder = executor
                    .spawn(async move {
                        builder.append(path, task.await);
                        builder
                    })
                    .await;
            }
            Ok(executor.spawn(async move { builder.finish() }).await)
        }))
    }

    pub(super) fn open_symbols(
        &mut self,
        project_scope: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.form, Some(Form::Symbols)) {
            self.dismiss(window, cx);
            return;
        }
        if self.busy || self.form.is_some() {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut cursor = None;
        let job = if project_scope {
            match self.project_symbol_index(false, cancelled.clone(), cx) {
                Ok(task) => task,
                Err(error) => return self.message(error.to_string(), true, cx),
            }
        } else {
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            if tab.language.is_none() {
                self.message("Aucun plan pour ce langage", false, cx);
                return;
            }
            let editor = tab.editor.read(cx);
            cursor = Some(
                editor
                    .selections
                    .newest_anchor()
                    .head()
                    .to_offset(&editor.buffer().read(cx).read(cx))
                    .0,
            );
            let buffer = tab.buffer.clone();
            let ready = buffer.read(cx).parsing_idle();
            let path = tab.path.clone();
            let stop = cancelled.clone();
            cx.spawn(async move |_, cx| {
                ready.await;
                ensure!(!stop.load(Ordering::Relaxed), "Analyse annulée");
                let snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
                Ok(cx
                    .background_executor()
                    .spawn(async move { Index::document(path, snapshot) })
                    .await)
            })
        };
        self.symbols = Some(Picker {
            previous: (self.sidebar, self.compact_panel),
            project: project_scope,
            rows: Vec::new(),
            input: String::new(),
            selected: 0,
            pending: true,
            message: String::new(),
            index: None,
            lookup: None,
            bookmarks: None,
            revision: 0,
            scroll: gpui::UniformListScrollHandle::new(),
            cursor,
            cancelled: cancelled.clone(),
        });
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Symbols, window, cx);
        cx.spawn(async move |view, cx| {
            let result: Result<Index> = job.await;
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let _ = view.update(cx, |workspace, cx| {
                let Some(state) = workspace.symbols.as_mut() else {
                    return;
                };
                match result {
                    Ok(index) => {
                        if index.partial {
                            state.message =
                                "Analyse partielle · Certains symboles sont exclus".into();
                        }
                        state.index = Some(Arc::new(index));
                        workspace.filter_symbols(cx);
                    }
                    Err(error) => {
                        state.pending = false;
                        state.message = error.to_string();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn filter_symbols(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.symbols.as_mut() else {
            return;
        };
        if let Some(browser)=&state.bookmarks {
            state.input=self.input.read(cx).text(cx);
            state.rows=browser.rows(&state.input);
            state.revision=state.revision.wrapping_add(1);
            state.selected=0;
            state.scroll.scroll_to_item(0,gpui::ScrollStrategy::Nearest);
            cx.notify();
            return;
        }
        if let Some(lookup) = &state.lookup {
            state.input = self.input.read(cx).text(cx);
            state.revision = state.revision.wrapping_add(1);
            state.rows = lookup.rows(&state.input, self.include_warnings);
            if lookup.method.diagnostic() {
                self.action_scroll.scroll_to_item(0);
            }
            state.selected = 0;
            state
                .scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Nearest);
            cx.notify();
            return;
        }
        let Some(index) = state.index.clone() else {
            return;
        };
        state.revision = state.revision.wrapping_add(1);
        let revision = state.revision;
        let cancelled = state.cancelled.clone();
        let cursor = state.cursor;
        state.rows.clear();
        state.input = self.input.read(cx).text(cx);
        let query = state.input.clone();
        state.pending = true;
        cx.notify();
        let executor = cx.background_executor().clone();
        let job = cx.background_spawn(async move {
            let mut rows = Vec::new();
            let mut selected = 0;
            let mut add = |id: usize, ancestor: bool| {
                let item = &index.outline.items[id];
                let loc = &index.locations[id];
                rows.push(Row {
                    id,
                    label: item.text.clone(),
                    path: loc.path.clone(),
                    depth: item.depth,
                    line: loc.line,
                    ancestor,
                });
            };
            if query.trim().is_empty() {
                for (id, item) in index.outline.items.iter().enumerate() {
                    if cursor.is_some_and(|offset| item.range.contains(&offset)) {
                        selected = id
                    }
                    add(id, false);
                }
            } else if query.len() <= 1024 {
                let matches = index.outline.search(query.trim(), executor).await;
                let mut best = None;
                for (i, entry) in matches.iter().enumerate() {
                    if let Some(m) = entry.as_match()
                        && best.is_none_or(|score| m.score > score)
                    {
                        best = Some(m.score);
                        selected = i;
                    }
                    add(entry.candidate_id(), entry.as_match().is_none());
                }
            }
            (rows, selected)
        });
        cx.spawn(async move |view, cx| {
            let (rows, selected) = job.await;
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let _ = view.update(cx, |w, cx| {
                let Some(state) = w.symbols.as_mut().filter(|s| s.revision == revision) else {
                    return;
                };
                state.rows = rows;
                state.selected = selected;

                state.pending = false;
                state
                    .scroll
                    .scroll_to_item(selected, gpui::ScrollStrategy::Nearest);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn symbol_key(&mut self, key: Command, window: &mut Window, cx: &mut Context<Self>) {
        if key == Command::Dismiss {
            self.dismiss(window, cx);
            return;
        }
        let Some(state) = self.symbols.as_mut() else {
            return;
        };
        let count = state.rows.len();
        if count == 0 || state.input != self.input.read(cx).text(cx) {
            return;
        }
        match key {
            Command::Previous => state.selected = (state.selected + count - 1) % count,
            Command::Next => state.selected = (state.selected + 1) % count,
            Command::Confirm => {
                let (revision, i) = (state.revision, state.selected);
                self.pick_symbol(revision, i, window, cx);
                return;
            }
            _ => return,
        }
        if state.lookup.as_ref().is_some_and(|l| l.method.diagnostic()) {
            self.action_scroll.scroll_to_item(state.selected);
        } else {
            state
                .scroll
                .scroll_to_item(state.selected, gpui::ScrollStrategy::Nearest);
        }
        self.follow_bookmark(window,cx);
        cx.notify();
    }

    pub(super) fn pick_symbol(
        &mut self,
        revision: usize,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.symbols else { return };
        if self.busy || revision != state.revision || state.input != self.input.read(cx).text(cx) {
            return;
        }
        if state.lookup.as_ref().is_some_and(|l| l.method.hierarchy()) {
            self.open_call(i, false, window, cx);
            return;
        }
        let Some(row) = state.rows.get(i) else { return };
        let dest = if let Some(browser)=&state.bookmarks {
            let Some(dest)=browser.destination(row.id) else{return};
            dest
        } else if let Some(lookup) = &state.lookup {
            let Some(dest) = lookup.destination(row.id) else {
                return;
            };
            dest
        } else if let Some(index) = &state.index {
            let start = index.outline.items[row.id].range.start;
            project_find::Destination {
                path: row.path.to_string(),
                hash: index.locations[row.id].hash,
                range: start..start,
            }
        } else {
            return;
        };
        let annotations = if !self.tabs.iter().any(|tab| tab.path == dest.path) {
            self.symbols
                .as_mut()
                .and_then(|state| state.lookup.as_mut())
                .filter(|lookup| lookup.method == Method::ProjectDiagnostics)
                .and_then(|lookup| lookup.report.take())
                .and_then(|report| diagnostics::Pending::new(report, &dest.path, self, cx))
        } else {
            None
        };
        self.dismiss(window, cx);
        self.open_annotated_destination(dest, annotations, window, cx);
    }
}
