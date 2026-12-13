use super::*;
use crate::buffer_find::{History, Options};
pub(super) use ::search::{
    FocusSearch, NextHistoryQuery, PreviousHistoryQuery, ReplaceAll, ReplaceNext, SelectAllMatches,
    SelectNextMatch, SelectPreviousMatch, ToggleCaseSensitive, ToggleRegex, ToggleReplace,
    ToggleSelection, ToggleWholeWord,
};
use editor::{HighlightKey, MultiBufferOffset, SelectionEffects, ToOffset};
use std::ops::Range;
use theme::ActiveTheme;

#[derive(Default)]
pub(super) struct Controls {
    pub menu: bool,
    pub replace: bool,
    pub replacement: Option<Entity<Editor>>,
    pub scoped: bool,
    pub case: bool,
    pub regex: bool,
    pub word: bool,
    original: Vec<Range<editor::Anchor>>,
    history: History,
    events: Option<gpui::Subscription>,
    resume_at: Option<usize>,
}

impl Controls {
    pub(super) fn record_modal(&mut self, query: &str, options: &Options) {
        self.finish(query);
        self.case = options.case;
        self.regex = options.regex;
        self.word = options.word;
    }
    pub(super) fn begin(&mut self, editor: &Editor, cx: &App) {
        let snapshot = editor.buffer().read(cx).read(cx);
        self.original = editor
            .selections
            .disjoint_anchors()
            .iter()
            .filter_map(|s| {
                let start = s.start.to_offset(&snapshot);
                let end = s.end.to_offset(&snapshot);
                (start != end).then(|| snapshot.anchor_before(start)..snapshot.anchor_after(end))
            })
            .collect();
        self.scoped = false;
        self.menu = false;
        self.replace = false;
        self.resume_at = None;
    }
    pub(super) fn finish(&mut self, query: &str) {
        self.history.record(query);
        self.events = None;
        self.original.clear();
        self.scoped = false;
    }
    pub fn has_selection(&self) -> bool {
        !self.original.is_empty()
    }

    fn options(&self, editor: &Editor, cx: &App) -> Options {
        let scope = self.scoped.then(|| {
            let snapshot = editor.buffer().read(cx).read(cx);
            self.original
                .iter()
                .map(|r| r.start.to_offset(&snapshot).0..r.end.to_offset(&snapshot).0)
                .collect()
        });
        Options {
            scope,
            regex: self.regex,
            case: self.case,
            word: self.word,
        }
    }
}

const HIGHLIGHT: HighlightKey = HighlightKey::BufferSearchHighlights;

pub(super) use crate::buffer_find::Direction;
use crate::buffer_find::{active_match_index, step};

pub(super) struct Search {
    editor: Entity<Editor>,
    revision: usize,
    query: String,
    hits: Vec<Range<usize>>,
    options: Options,
    error: Option<String>,
    resume_at: Option<usize>,
    current: Option<usize>,
    task: Option<gpui::Task<()>>,
    pending: Vec<Direction>,
    dismiss: bool,
}

impl Search {
    fn set_results(&mut self, result: Result<Vec<Range<usize>>>) {
        match result {
            Ok(hits) => self.hits = hits,
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub(super) fn position(&self) -> String {
        if self.task.is_some() {
            return "…".into();
        }
        if self.error.is_some() {
            return "⚠".into();
        }
        let current = self.current.map_or(0, |index| index + 1);
        format!("{current}/{}", self.hits.len())
    }

    pub(super) fn dismiss_when_ready(&mut self) -> bool {
        self.dismiss = self.task.is_some();
        self.dismiss
    }

    fn matches(&self, tab: &Document, query: &str, cx: &App) -> bool {
        self.editor == tab.editor
            && query == self.query
            && self.options == tab.find.options(tab.editor.read(cx), cx)
            && self.revision == tab.editor.read(cx).buffer().read(cx).read(cx).edit_count()
    }

    fn show(
        &mut self,
        tab: &mut Document,
        immediate: Option<Direction>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<()> {
        if let Some(error) = &self.error {
            anyhow::bail!("{error}");
        }
        let navigate = immediate.is_some() || !self.pending.is_empty();
        let mut select = navigate;
        if let Some(offset) = self.resume_at.take() {
            let next = self.hits.partition_point(|r| r.start < offset);
            self.current = Some(if next < self.hits.len() { next } else { 0 });
            select = true;
        }
        // A queued step starts from the same match that typing alone would select.
        if self.current.is_none() && (immediate.is_none() || self.query == tab.query) {
            let editor = self.editor.read(cx);
            let snapshot = editor.buffer().read(cx).read(cx);
            let selection = editor
                .selections
                .newest_anchor()
                .map(|anchor| anchor.to_offset(&snapshot));
            if self.query == tab.query {
                self.current = self
                    .hits
                    .binary_search_by_key(&selection.start.0, |hit| hit.start)
                    .ok()
                    .filter(|&i| self.hits[i].end == selection.end.0);
            }
            if immediate.is_none() && self.current.is_none() {
                self.current = active_match_index(&self.hits, selection.head().0);
                select = true;
            }
        }
        for direction in self.pending.drain(..).chain(immediate) {
            self.current = step(self.current, self.hits.len(), direction);
        }
        let Some(hit) = self.current.and_then(|index| self.hits.get(index)) else {
            self.current = None;
            ensure!(!navigate, "Aucun résultat");
            return Ok(());
        };
        let range = MultiBufferOffset(hit.start)..MultiBufferOffset(hit.end);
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
            if select {
                editor.change_selections(
                    SelectionEffects::scroll(Autoscroll::center())
                        .from_search(true)
                        .unfold(),
                    window,
                    cx,
                    |selections| selections.select_ranges([range]),
                );
            } else {
                // Reopening Find can retain an exact selection hidden since the last search.
                editor.unfold_ranges(&[range], false, false, cx);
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
        if matches!(self.form, Some(Form::Find)) && self.index_find(window, cx) {
            self.show_find(window, cx);
        }
    }

    pub(super) fn use_selection_for_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if !tab.editor.focus_handle(cx).is_focused(window) {
            return;
        }
        let value = {
            let editor = tab.editor.read(cx);
            let multi = editor.buffer().read(cx).read(cx);
            let s = editor
                .selections
                .newest_anchor()
                .map(|a| a.to_offset(&multi).0);
            let snapshot = tab.buffer.read(cx).snapshot();
            let range = if s.start == s.end {
                let (word, kind) = snapshot.surrounding_word(s.start, None);
                if kind != Some(language::CharKind::Word) {
                    return;
                }
                word
            } else {
                s.start..s.end
            };
            let text = snapshot.text_for_range(range).collect::<String>();
            if tab.find.regex {
                regex::escape(&text)
            } else {
                text
            }
        };
        if value.is_empty() || value.contains(['\n', '\r']) || value.len() > 1024 {
            self.message(
                "Sélectionnez une seule ligne de 1 024 octets au maximum",
                true,
                cx,
            );
            return;
        }
        tab.find.history.record(&value);
        tab.query = value;
        tab.find_draft = None;
        self.clear_find(cx);
        cx.notify();
    }

    pub(super) fn repeat_find(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !tab.editor.focus_handle(cx).is_focused(window) {
            return;
        }
        if tab.query.is_empty() {
            self.present(Form::Find, window, cx);
            return;
        }
        let ready = self.index_find(window, cx);
        if let Some(search) = self.search.as_mut() {
            search.pending.push(direction);
            if ready {
                self.show_find(window, cx);
            }
        }
    }

    // Report newly available results so a direct submission can show its first hit.
    fn index_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let query = if self.form.is_none() {
            self.tabs
                .get(self.active)
                .map(|tab| tab.query.clone())
                .unwrap_or_default()
        } else {
            self.input.read(cx).text(cx)
        };
        if let Some(tab) = self.tabs.get(self.active)
            && self
                .search
                .as_ref()
                .is_some_and(|search| search.matches(tab, &query, cx))
        {
            return false;
        }
        self.clear_find(cx);
        self.notice.clear();
        cx.notify();
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return false;
        };
        if query.is_empty() || query.contains(['\r', '\n']) {
            return false;
        }
        let snapshot = tab.buffer.read(cx).snapshot();
        let mut search = Search {
            editor: tab.editor.clone(),
            revision: tab.editor.read(cx).buffer().read(cx).read(cx).edit_count(),
            query,
            hits: Vec::new(),
            options: tab.find.options(tab.editor.read(cx), cx),
            resume_at: tab.find.resume_at.take(),
            error: None,
            current: None,
            task: None,
            pending: Vec::new(),
            dismiss: false,
        };
        // Zed yields after 20,000 matches. Small files can update during the keystroke.
        if snapshot.len() <= 8192 {
            use futures::FutureExt as _;
            let result = search
                .options
                .matches(&snapshot, &search.query)
                .now_or_never();
            if let Some(result) = result {
                search.set_results(result);
                self.search = Some(search);
                return true;
            }
        }
        let query = search.query.clone();
        let options = search.options.clone();
        let revision = search.revision;
        let editor = search.editor.entity_id();
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(80));
        search.task = Some(cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let (query, results) = cx
                .background_spawn(async move {
                    let results = options.matches(&snapshot, &query).await;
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
                    || if workspace.form.is_none() {
                        tab.query != query
                            || workspace.busy
                            || !tab.editor.focus_handle(cx).is_focused(window)
                    } else {
                        workspace.input.read(cx).text(cx) != query
                    }
                {
                    if workspace.form.is_none() {
                        workspace.clear_find(cx);
                    }
                    return;
                }
                search.task = None;
                search.set_results(results);
                workspace.show_find(window, cx);
            }) {
                eprintln!("Find: {error}");
            }
        }));
        self.search = Some(search);
        false
    }

    fn show_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = &mut self.search
            && let Some(tab) = self.tabs.get_mut(self.active)
        {
            match search.show(tab, None, window, cx) {
                Err(error) => self.message(error.to_string(), true, cx),
                Ok(()) if search.dismiss => self.dismiss(window, cx),
                Ok(()) => cx.notify(),
            }
        }
        if self.form.is_none() {
            self.clear_find(cx);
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
        self.index_find(window, cx);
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
        tab.find.history.record(&search.query);
        if search.task.is_some() {
            search.pending.push(direction);
        } else {
            search.show(tab, Some(direction), window, cx)?;
        }
        self.notice.clear();
        cx.notify();
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Menu,
    Case,
    Word,
    Regex,
    Scope,
    Replace,
    SelectAll,
    Next,
    All,
    Older,
    Newer,
}

impl Workspace {
    pub(super) fn deploy_buffer_search(
        &mut self,
        action: &zed_actions::buffer_search::Deploy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy
            || self.tabs.is_empty()
            || self.form.is_some() && !matches!(self.form, Some(Form::Find))
        {
            return;
        }
        if !matches!(self.form, Some(Form::Find)) {
            let tab = &self.tabs[self.active];
            let editor = tab.editor.read(cx);
            let snapshot = editor.buffer().read(cx).read(cx);
            let empty = action.selection_search_enabled
                && !editor
                    .selections
                    .disjoint_anchors()
                    .iter()
                    .any(|s| s.start.to_offset(&snapshot) != s.end.to_offset(&snapshot));
            drop(snapshot);
            if empty {
                self.message(
                    "Sélectionnez du texte avant d’ouvrir la recherche",
                    true,
                    cx,
                );
                return;
            }
            self.present(Form::Find, window, cx);
        } else {
            window.focus(&self.input.focus_handle(cx), cx);
        }
        let find = &self.tabs[self.active].find;
        if action.selection_search_enabled && !find.scoped {
            self.find_command(Command::Scope, window, cx);
        }
        if action.replace_enabled && !self.tabs[self.active].find.replace {
            self.find_command(Command::Replace, window, cx);
        }
    }

    pub(super) fn find_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.busy && matches!(self.form, Some(Form::Find)) && !self.tabs.is_empty() {
            if let Err(error) = self.try_find_command(command, window, cx) {
                self.message(error.to_string(), true, cx);
            }
            cx.notify();
        }
    }

    fn try_find_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        use self::Command::*;
        let find = &mut self.tabs[self.active].find;
        match command {
            Menu => {
                find.menu = !find.menu;
                return Ok(());
            }
            Case => find.case = !find.case,
            Word => find.word = !find.word,
            Regex => find.regex = !find.regex,
            Scope => {
                ensure!(
                    find.has_selection(),
                    "Sélectionnez du texte avant d’ouvrir la recherche"
                );
                find.scoped = !find.scoped;
            }
            Older | Newer => {
                if let Some(query) = find
                    .history
                    .step(&self.input.read(cx).text(cx), matches!(command, Older))
                {
                    self.input
                        .update(cx, |field, cx| field.set_text(query, window, cx));
                    window.focus(&self.input.focus_handle(cx), cx);
                }
            }
            Replace => {
                find.menu = false;
                find.replace = !find.replace;
                if find.replace {
                    let field = find.replacement.get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut field = Editor::single_line(window, cx);
                            field.set_placeholder_text("Remplacer par", window, cx);
                            field
                        })
                    });
                    find.events = Some(cx.subscribe_in(field, window, |w,field,event:&EditorEvent,window,cx| {
                        if matches!(event,EditorEvent::InputIgnored{text} if matches!(text.as_ref(),"\n"|"\r"))
                            && w.tabs.get(w.active).is_some_and(|tab| tab.find.replace && tab.find.replacement.as_ref() == Some(field)) {
                            w.find_command(Next,window,cx);
                        }
                    }));
                    window.focus(&field.focus_handle(cx), cx);
                    window.request_virtual_keyboard();
                } else {
                    find.events = None;
                    window.focus(&self.input.focus_handle(cx), cx);
                }
                return Ok(());
            }
            SelectAll | Next | All => {
                let selecting = matches!(command, SelectAll);
                let one = matches!(command, Next);
                ensure!(
                    self.input.update(cx, |field, cx| field
                        .marked_text_range(window, cx)
                        .is_none()),
                    "Terminez la saisie"
                );
                // Never apply against a refreshed index until the new selection is visible.
                if self.index_find(window, cx) {
                    self.show_find(window, cx);
                    anyhow::bail!("Résultats actualisés. Vérifiez la sélection.");
                }
                let search = self.search.as_ref().context("Saisissez un motif")?;
                ensure!(search.task.is_none(), "Recherche en cours");
                if let Some(error) = &search.error {
                    anyhow::bail!("{error}");
                }
                let index = search.current.context("Aucun résultat")?;
                let tab = &mut self.tabs[self.active];
                let editor = tab.editor.clone();
                let bytes = |r: &Range<usize>| MultiBufferOffset(r.start)..MultiBufferOffset(r.end);
                if selecting {
                    ensure!(
                        search.hits.len() <= 10_000,
                        "Plus de 10 000 résultats. Limitez la sélection."
                    );
                    editor.update(cx, |editor, cx| {
                        editor.change_selections(
                            SelectionEffects::scroll(Autoscroll::fit()).unfold(),
                            window,
                            cx,
                            |s| s.select_ranges(search.hits.iter().map(bytes)),
                        );
                    });
                    self.dismiss(window, cx);
                    return Ok(());
                }
                ensure!(tab.find.replace, "Ouvrez le remplacement");
                let field = tab
                    .find
                    .replacement
                    .as_ref()
                    .context("Remplacement indisponible")?;
                ensure!(
                    field.update(cx, |field, cx| field
                        .marked_text_range(window, cx)
                        .is_none()),
                    "Terminez la saisie"
                );
                let replacement = field.read(cx).text(cx);
                let hits = if one {
                    &search.hits[index..=index]
                } else {
                    &search.hits[..]
                };
                let resume_at = editor.update(cx, |e, cx| -> Result<_> {
                    ensure!(!e.read_only(cx), storage::READ_ONLY);
                    ensure!(
                        e.marked_text_range(window, cx).is_none(),
                        "Terminez la saisie"
                    );
                    let text = e.text(cx);
                    let edits = search.options.edits(
                        &text,
                        &search.query,
                        &replacement,
                        hits,
                        storage::MAX as usize,
                    )?;
                    let (first, after) = &edits[0];
                    let next = first.start + after.len() + usize::from(first.is_empty());
                    e.finalize_last_transaction(cx);
                    e.transact(window, cx, |e, _, cx| {
                        e.edit(edits.into_iter().map(|(r, t)| (bytes(&r), t)), cx)
                    });
                    e.finalize_last_transaction(cx);
                    Ok(next)
                })?;
                tab.find.history.record(&search.query);
                tab.find.resume_at = one.then_some(resume_at);
                self.clear_find(cx);
            }
        }
        self.refresh_find(window, cx);
        Ok(())
    }
}
