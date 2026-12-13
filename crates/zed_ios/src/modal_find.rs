//! Modal search previews never move the caret. Only a confirmed, current result
//! may be passed to Vim, including when a delete or change operator is pending.
use super::*;
use crate::buffer_find::{Options, modal_match_index};
use editor::{HighlightKey, MultiBufferOffset, ToOffset, display_map::ToDisplayPoint};
use std::ops::Range;
use vim::{IosQuery, IosSearch, IosSearchMotion};

pub(super) struct Session {
    pub action: IosSearch,
    pub position: String,
    motion: IosSearchMotion,
    editor: Entity<Editor>,
    options: Options,
    query: String,
    task: Option<gpui::Task<()>>,
    initial_scroll: gpui::Point<f64>,
    scrolled: bool,
}

impl Session {
    fn clear_preview(&self, cx: &mut App) {
        self.editor.update(cx, |e, cx| {
            e.clear_background_highlights(HighlightKey::BufferSearchHighlights, cx)
        });
    }
}

impl Workspace {
    pub(super) fn clear_modal_find(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(state) = self.modal_find.take() {
            state.clear_preview(cx);
            if state.scrolled {
                state.editor.update(cx, |e, cx| {
                    e.set_scroll_position(state.initial_scroll, window, cx);
                });
            }
        }
    }

    pub(super) fn start_modal_find(
        &mut self,
        action: &IosSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.accepts_editor_commands(window, cx) {
            return;
        }
        let tab = &self.tabs[self.active];
        let editor = tab.editor.clone();
        let Some(motion) = IosSearchMotion::begin(action, &editor, window, cx) else {
            return;
        };
        let (query, regex, case, word) = match &action.query {
            IosQuery::Prompt { regex, case } => (tab.query.clone(), *regex, *case, false),
            IosQuery::Word {
                query,
                regex,
                case,
                whole_word,
                ..
            } => (query.clone(), *regex, *case, *whole_word),
            IosQuery::Repeat => (
                tab.query.clone(),
                tab.find.regex,
                tab.find.case,
                tab.find.word,
            ),
            IosQuery::Pattern(value) => (
                if value.is_empty() {
                    tab.query.clone()
                } else {
                    value.clone()
                },
                true,
                true,
                false,
            ),
        };
        let prompt = matches!(action.query, IosQuery::Prompt { .. });
        self.clear_modal_find(window, cx);
        self.clear_find(cx);
        if prompt {
            self.present(Form::ModalFind, window, cx);
            if !query.is_empty() {
                self.input
                    .update(cx, |e, cx| e.set_placeholder_text(&query, window, cx));
            }
        }
        let empty = query.is_empty();
        self.modal_find = Some(Session {
            initial_scroll: editor.update(cx, |e, cx| e.scroll_position(cx)),
            scrolled: false,
            action: action.clone(),
            motion,
            editor,
            query,
            options: Options {
                case,
                regex,
                word,
                scope: None,
            },
            task: None,
            position: String::new(),
        });
        if !prompt || !empty {
            self.update_modal_find(!prompt, window, cx);
        }
        cx.notify();
    }

    pub(super) fn update_modal_find(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.modal_find.as_mut() else {
            return;
        };
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.editor == state.editor)
        else {
            self.clear_modal_find(window, cx);
            return;
        };
        state.task = None;
        state.clear_preview(cx);
        self.notice.clear();
        cx.notify();
        if matches!(state.action.query, IosQuery::Prompt { .. }) {
            state.query = self.input.read(cx).text(cx);
            if state.query.is_empty() {
                state.query.clone_from(&tab.query);
            }
        }
        if state.query.is_empty() {
            state.position.clear();
            if commit {
                if self.form.is_none() {
                    self.clear_modal_find(window, cx);
                }
                self.message("Aucun motif de recherche", true, cx);
            }
            return;
        }
        let snapshot = tab.buffer.read(cx).snapshot();
        let options = state.options.clone();
        let query = state.query.clone();
        if snapshot.len() <= 8192 {
            use futures::FutureExt as _;
            if let Some(result) = options.matches(&snapshot, &query).now_or_never() {
                self.finish_modal_find(result, commit, window, cx);
                return;
            }
        }
        state.position = "…".into();
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(if commit {
                0
            } else {
                80
            }));
        state.task = Some(cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let result = cx
                .background_spawn(async move { options.matches(&snapshot, &query).await })
                .await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.finish_modal_find(result, commit, window, cx)
            });
        }));
    }

    fn finish_modal_find(
        &mut self,
        result: Result<Vec<Range<usize>>>,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let can_repeat = self.accepts_editor_commands(window, cx);
        let Some(state) = self.modal_find.as_mut() else {
            return;
        };
        state.task = None;
        let prompt = matches!(state.action.query, IosQuery::Prompt { .. });
        let focused = if prompt {
            matches!(self.form, Some(Form::ModalFind))
                && self.input.focus_handle(cx).is_focused(window)
        } else {
            can_repeat
        };
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| {
            !self.busy
                && focused
                && tab.editor == state.editor
                && state.motion.current(&tab.editor, cx)
        }) else {
            self.clear_modal_find(window, cx);
            if matches!(self.form, Some(Form::ModalFind)) {
                self.dismiss(window, cx);
                self.message("La cible a changé. Relancez la recherche.", true, cx);
            }
            return;
        };
        let hits = match result {
            Err(error) => {
                state.position = "⚠".into();
                if !prompt {
                    self.clear_modal_find(window, cx);
                }
                self.message(error.to_string(), true, cx);
                return;
            }
            Ok(hits) => hits,
        };
        let selected = {
            let editor = tab.editor.read(cx);
            let snapshot = editor.buffer().read(cx).read(cx);
            let sel = editor.selections.newest_anchor();
            let start = sel.start.to_offset(&snapshot).0;
            let end = sel.end.to_offset(&snapshot).0;
            // A forward visual selection includes the character under the block.
            let caret = if self.settings.editing_mode == modal::EditingMode::Helix
                || sel.reversed
                || start == end
            {
                start
            } else {
                snapshot
                    .clip_offset(MultiBufferOffset(end - 1), editor::Bias::Left)
                    .0
            };
            modal_match_index(&hits, caret, state.action.backwards, state.action.count).map(|i| {
                let range = snapshot.anchor_before(MultiBufferOffset(hits[i].start))
                    ..snapshot.anchor_after(MultiBufferOffset(hits[i].end));
                (i, range)
            })
        };
        let Some((index, hit)) = selected else {
            state.position = "0/0".into();
            if !prompt {
                self.clear_modal_find(window, cx);
            }
            if commit {
                self.message("Aucun résultat", true, cx);
            }
            cx.notify();
            return;
        };
        if !commit {
            state.position = format!("{}/{}", index + 1, hits.len());
            tab.editor.update(cx, |e, cx| {
                let row = f64::from(hit.start.to_display_point(&e.display_snapshot(cx)).row().0);
                if let Some(lines) = e.visible_line_count() {
                    let mut pos = e.scroll_position(cx);
                    if row < pos.y || row + 1. > pos.y + lines {
                        pos.y = (row - lines / 2.).floor().max(0.);
                        e.set_scroll_position(pos, window, cx);
                        state.scrolled = true;
                    }
                }
                e.highlight_background(
                    HighlightKey::BufferSearchHighlights,
                    &[hit],
                    |_, theme| theme.colors().search_active_match_background,
                    cx,
                );
            });
            cx.notify();
            return;
        }
        let state = self.modal_find.take().unwrap();
        state.clear_preview(cx);
        tab.query.clone_from(&state.query);
        tab.find.record_modal(&state.query, &state.options);
        if prompt {
            self.dismiss(window, cx);
            window.request_virtual_keyboard();
        }
        state
            .motion
            .finish(&state.action, state.query, hit, window, cx);
        self.notice.clear();
        cx.notify();
    }
}
