use super::*;
use editor::{HighlightKey, MultiBufferOffset, SelectionEffects};
use theme::ActiveTheme;

const HIGHLIGHT: HighlightKey = HighlightKey::BufferSearchHighlights;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Previous,
    Next,
}

fn offsets(text: &str, query: &str) -> Vec<usize> {
    text.match_indices(query)
        .map(|(offset, _)| offset)
        .collect()
}

fn step(current: Option<usize>, count: usize, direction: Direction) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match direction {
        Direction::Next => current.map_or(0, |index| (index + 1) % count),
        Direction::Previous => current.unwrap_or(0).checked_sub(1).unwrap_or(count - 1),
    })
}

pub(super) struct Search {
    editor: Entity<Editor>,
    revision: usize,
    query: String,
    offsets: Vec<usize>,
    current: Option<usize>,
    task: Option<gpui::Task<()>>,
    pending: Vec<Direction>,
    dismiss: bool,
}

impl Search {
    pub(super) fn position(&self) -> String {
        if self.task.is_some() {
            return "…".into();
        }
        let current = self.current.map_or(0, |index| index + 1);
        format!("{current}/{}", self.offsets.len())
    }

    pub(super) fn dismiss_when_ready(&mut self) -> bool {
        self.dismiss = self.task.is_some();
        self.dismiss
    }

    fn matches(&self, tab: &Document, query: &str, cx: &App) -> bool {
        self.editor == tab.editor
            && query == self.query
            && self.revision == tab.editor.read(cx).buffer().read(cx).read(cx).edit_count()
    }

    fn show(&mut self, tab: &mut Document, window: &mut Window, cx: &mut App) -> Result<()> {
        let navigate = !self.pending.is_empty();
        if self.current.is_none() && self.query == tab.query {
            let selection = self.editor.update(cx, |editor, cx| {
                editor
                    .selections
                    .newest::<MultiBufferOffset>(&editor.display_snapshot(cx))
                    .range()
            });
            if selection.end.0 - selection.start.0 == self.query.len() {
                self.current = self.offsets.binary_search(&selection.start.0).ok();
            }
        }
        for direction in self.pending.drain(..) {
            self.current = step(self.current, self.offsets.len(), direction);
        }
        let Some(&offset) = self.current.and_then(|index| self.offsets.get(index)) else {
            ensure!(!navigate, "Aucun résultat");
            return Ok(());
        };
        let range = MultiBufferOffset(offset)..MultiBufferOffset(offset + self.query.len());
        if tab.query != self.query {
            tab.query.clone_from(&self.query);
        }
        self.editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).read(cx);
            let anchors = snapshot.anchor_before(range.start)..snapshot.anchor_after(range.end);
            drop(snapshot);
            // Only the active hit needs display anchors, even for millions of matches.
            editor.highlight_background(
                HIGHLIGHT,
                std::slice::from_ref(&anchors),
                |_, theme| theme.colors().search_active_match_background,
                cx,
            );
            editor.highlight_text(
                HIGHLIGHT,
                vec![anchors],
                gpui::HighlightStyle {
                    underline: Some(gpui::UnderlineStyle {
                        thickness: px(2.),
                        color: Some(cx.theme().colors().editor_foreground),
                        wavy: false,
                    }),
                    ..Default::default()
                },
                cx,
            );
            editor.clear_background_highlights(HighlightKey::SelectedTextHighlight, cx);
            if navigate {
                editor.change_selections(
                    SelectionEffects::scroll(Autoscroll::center())
                        .from_search(true)
                        .unfold(),
                    window,
                    cx,
                    |selections| selections.select_ranges([range]),
                );
            }
        });
        Ok(())
    }
}

impl Workspace {
    pub(super) fn clear_find(&mut self, cx: &mut App) {
        if let Some(search) = self.search.take()
            && search.current.is_some()
        {
            search.editor.update(cx, |editor, cx| {
                editor.clear_background_highlights(HIGHLIGHT, cx);
                editor.clear_highlights(HIGHLIGHT, cx);
            });
        }
    }

    pub(super) fn refresh_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.form, Some(Form::Find)) {
            return;
        }
        let query = self.input.read(cx).text(cx);
        if let Some(tab) = self.tabs.get(self.active)
            && self
                .search
                .as_ref()
                .is_some_and(|search| search.matches(tab, &query, cx))
        {
            return;
        }
        self.clear_find(cx);
        self.notice.clear();
        cx.notify();
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if query.is_empty() || query.contains(['\r', '\n']) {
            return;
        }
        let snapshot = tab.buffer.read(cx).text_snapshot();
        let mut search = Search {
            editor: tab.editor.clone(),
            revision: tab.editor.read(cx).buffer().read(cx).read(cx).edit_count(),
            query,
            offsets: Vec::new(),
            current: None,
            task: None,
            pending: Vec::new(),
            dismiss: false,
        };
        if snapshot.len() <= 64 * 1024 {
            search.offsets = offsets(&snapshot.text(), &search.query);
            self.search = Some(search);
            self.show_find(window, cx);
            return;
        }
        let query = search.query.clone();
        let revision = search.revision;
        let editor = search.editor.entity_id();
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(80));
        search.task = Some(cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let (query, results) = cx
                .background_spawn(async move {
                    let results = offsets(&snapshot.text(), &query);
                    (query, results)
                })
                .await;
            if let Err(error) = this.update_in(cx, |workspace, window, cx| {
                let Some(search) = workspace.search.as_mut() else {
                    return;
                };
                let Some(tab) = workspace.tabs.get(workspace.active) else {
                    return;
                };
                if search.revision != revision
                    || search.editor.entity_id() != editor
                    || !search.matches(tab, &query, cx)
                    || workspace.input.read(cx).text(cx) != query
                {
                    return;
                }
                search.task = None;
                search.offsets = results;
                workspace.show_find(window, cx);
            }) {
                eprintln!("Find: {error}");
            }
        }));
        self.search = Some(search);
    }

    fn show_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = &mut self.search
            && let Some(tab) = self.tabs.get_mut(self.active)
        {
            match search.show(tab, window, cx) {
                Err(error) => self.message(error.to_string(), true, cx),
                Ok(()) if search.dismiss => self.dismiss(window, cx),
                Ok(()) => cx.notify(),
            }
        }
    }

    pub(super) fn navigate_find(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.busy || !matches!(self.form, Some(Form::Find)) {
            return Ok(());
        }
        self.refresh_find(window, cx);
        let tab = self
            .tabs
            .get_mut(self.active)
            .context("Ouvrez un fichier")?;
        let Some(search) = self.search.as_mut() else {
            ensure!(
                self.input.read(cx).is_empty(cx),
                "Saisissez une seule ligne"
            );
            anyhow::bail!("Saisissez le texte à rechercher");
        };
        search.pending.push(direction);
        if search.task.is_none() {
            search.show(tab, window, cx)?;
        }
        self.notice.clear();
        cx.notify();
        Ok(())
    }
}
