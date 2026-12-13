//! Ex prompt bound to the active editor. Substitutions stay in memory until
//! all decisions are made and the original document has been revalidated.
use super::*;
use crate::buffer_find::{Options, first_per_line};
use editor::{HighlightKey, MultiBufferOffset, display_map::ToDisplayPoint};
use std::ops::Range;
use vim::{IosEx, IosSubstitution};

type Edit = (Range<usize>, String);
struct Plan {
    query: String,
    options: Options,
    count: usize,
    edits: Vec<Edit>,
    confirm: bool,
    next: usize,
    accepted: Vec<Edit>,
}
impl Plan {
    async fn prepare(spec: IosSubstitution, snapshot: language::BufferSnapshot) -> Result<Self> {
        let options = Options {
            regex: true,
            case: spec.case,
            word: false,
            scope: Some(vec![spec.scope]),
        };
        let mut hits = options.matches(&snapshot, &spec.query).await?;
        let text = snapshot.text();
        if !spec.global {
            first_per_line(&text, &mut hits);
        }
        let edits = if spec.count_only {
            Vec::new()
        } else {
            options.edits(
                &text,
                &spec.query,
                &spec.replacement,
                &hits,
                storage::MAX as usize,
            )?
        };
        Ok(Self {
            query: spec.query,
            options,
            count: hits.len(),
            confirm: spec.confirm && !spec.count_only,
            edits,
            next: 0,
            accepted: Vec::new(),
        })
    }
}
#[derive(Clone, Copy)]
pub(super) enum Choice {
    Yes,
    No,
    All,
}
pub(super) struct Session {
    pub(super) review_focus: gpui::FocusHandle,
    editor: Entity<Editor>,
    revision: usize,
    cursor: Vec<Range<editor::Anchor>>,
    scroll: gpui::Point<f64>,
    task: Option<gpui::Task<()>>,
    plan: Option<Plan>,
}
impl Session {
    fn valid(&self, tab: &Document, cx: &App) -> bool {
        let e = self.editor.read(cx);
        tab.editor == self.editor
            && self.revision == e.buffer().read(cx).read(cx).edit_count()
            && e.selections
                .disjoint_anchor_ranges()
                .eq(self.cursor.iter().cloned())
    }
    pub(super) fn review_position(&self) -> Option<String> {
        let p = self.plan.as_ref()?;
        let (_, after) = p.edits.get(p.next)?;
        Some(format!(
            "{}/{} → {}",
            p.next + 1,
            p.count,
            if after.is_empty() { "∅" } else { after }
        ))
    }
    fn preview(&self, window: &mut Window, cx: &mut App) {
        let Some(p) = &self.plan else { return };
        let r = &p.edits[p.next].0;
        self.editor.update(cx, |e, cx| {
            let snapshot = e.buffer().read(cx).read(cx);
            let hit = snapshot.anchor_before(MultiBufferOffset(r.start))
                ..snapshot.anchor_after(MultiBufferOffset(r.end));
            drop(snapshot);
            let row = f64::from(hit.start.to_display_point(&e.display_snapshot(cx)).row().0);
            let lines = e.visible_line_count().unwrap_or(1.);
            let mut pos = e.scroll_position(cx);
            if row < pos.y || row + 1. > pos.y + lines {
                pos.y = (row - lines / 2.).floor().max(0.);
                e.set_scroll_position(pos, window, cx);
            }
            e.highlight_background(
                HighlightKey::BufferSearchHighlights,
                &[hit],
                |_, theme| theme.colors().search_active_match_background,
                cx,
            );
        });
    }
}

impl Workspace {
    pub(super) fn open_ex(&mut self, initial: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.accepts_editor_commands(window, cx) {
            return;
        }
        let editor = self.tabs[self.active].editor.clone();
        let e = editor.read(cx);
        if vim::ios_mode(e, cx).is_none() {
            return;
        }
        let revision = e.buffer().read(cx).read(cx).edit_count();
        let cursor = e.selections.disjoint_anchor_ranges().collect();
        let scroll = editor.update(cx, |e, cx| e.scroll_position(cx));
        self.present(Form::Ex, window, cx);
        self.ex = Some(Session {
            review_focus: cx.focus_handle(),
            editor,
            revision,
            cursor,
            scroll,
            task: None,
            plan: None,
        });
        if !initial.is_empty() {
            self.set_ex_text(initial, window, cx);
        }
        cx.notify();
    }
    fn set_ex_text(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |e, cx| {
            let n = value.encode_utf16().count();
            e.set_text(value, window, cx);
            e.set_selected_text_range(n..n, window, cx);
        });
    }
    pub(super) fn clear_ex(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(state) = self.ex.take()
            && state.plan.is_some()
        {
            state.editor.update(cx, |e, cx| {
                e.clear_background_highlights(HighlightKey::BufferSearchHighlights, cx);
                e.set_scroll_position(state.scroll, window, cx);
            });
        }
    }
    pub(super) fn ex_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.ex.as_mut() {
            state.task = None;
            if state.plan.is_some() {
                self.dismiss(window, cx);
                return;
            }
        }
        self.notice.clear();
        cx.notify();
    }
    pub(super) fn ex_history(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && let Some(value) = tab.ex_history.step(&self.input.read(cx).text(cx), older)
        {
            self.set_ex_text(value, window, cx);
        }
    }
    pub(super) fn ex_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ex.as_ref().is_some_and(|s| s.plan.is_some()) {
            match key {
                "y" => self.ex_choice(Choice::Yes, window, cx),
                "n" => self.ex_choice(Choice::No, window, cx),
                "a" => self.ex_choice(Choice::All, window, cx),
                "escape" | "q" => self.dismiss(window, cx),
                _ => {}
            }
            return true;
        }
        if matches!(key, "up" | "down") {
            self.ex_history(key == "up", window, cx);
            return true;
        }
        false
    }
    fn validate_ex(&self, cx: &App) -> Result<()> {
        ensure!(
            !self.busy
                && matches!(self.form, Some(Form::Ex))
                && self.ex.as_ref().is_some_and(|state| self
                    .tabs
                    .get(self.active)
                    .is_some_and(|t| state.valid(t, cx))),
            "La cible a changé. Relancez la commande."
        );
        Ok(())
    }
    pub(super) fn submit_ex(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        self.validate_ex(cx)?;
        let state = self.ex.as_ref().unwrap();
        if state.task.is_some() || state.plan.is_some() {
            return Ok(());
        }
        ensure!(
            self.input
                .update(cx, |e, cx| e.marked_text_range(window, cx))
                .is_none(),
            "Terminez la saisie"
        );
        let text = self.input.read(cx).text(cx);
        if text.trim().is_empty() {
            self.dismiss(window, cx);
            return Ok(());
        }
        let tab = &mut self.tabs[self.active];
        let command = vim::parse_ios_ex(&text, &tab.query, &tab.editor, window, cx)?;
        tab.ex_history.record(&text);
        if let IosEx::Substitute(spec) = command {
            let snapshot = tab.buffer.read(cx).snapshot();
            self.ex.as_mut().unwrap().task = Some(cx.spawn_in(window, async move |this, cx| {
                let result = cx.background_spawn(Plan::prepare(spec, snapshot)).await;
                let _ = this.update_in(cx, |w, window, cx| {
                    let Some(state) = w.ex.as_mut() else { return };
                    state.task = None;
                    if w.input.read(cx).text(cx) != text {
                        return;
                    }
                    let outcome = w.validate_ex(cx).and_then(|_| result).and_then(|plan| {
                        if plan.confirm {
                            let state = w.ex.as_mut().unwrap();
                            state.plan = Some(plan);
                            state.preview(window, cx);
                            window.focus(&state.review_focus, cx);
                            window.dismiss_virtual_keyboard();
                            cx.notify();
                            Ok(())
                        } else {
                            w.commit_ex(plan, window, cx)
                        }
                    });
                    if let Err(e) = outcome {
                        w.message(e.to_string(), true, cx);
                    }
                });
            }));
            return Ok(());
        }
        self.dismiss(window, cx);
        window.request_virtual_keyboard();
        match command {
            IosEx::SaveClose => {
                if self.tabs[self.active].dirty {
                    self.save_document(Some(Default::default()), window, cx)
                } else {
                    self.close(self.active, window, cx)
                }
            }
            IosEx::Project => self.toggle(Panel::Files, window, cx),
            IosEx::Agent => self.toggle(Panel::Agent, window, cx),
            IosEx::Git => self.toggle(Panel::Git, window, cx),
            IosEx::Dispatch(action) => {
                let focus = self.tabs[self.active].editor.focus_handle(cx);
                window.defer(cx, move |window, cx| {
                    if focus.is_focused(window) {
                        window.dispatch_action(action, cx);
                    }
                });
            }
            IosEx::Substitute(_) => unreachable!(),
        }
        Ok(())
    }

    pub(super) fn ex_choice(
        &mut self,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.validate_ex(cx) {
            self.dismiss(window, cx);
            self.message(e.to_string(), true, cx);
            return;
        }
        let state = self.ex.as_mut().unwrap();
        let Some(mut plan) = state.plan.take() else {
            return;
        };
        let end = if matches!(choice, Choice::All) {
            plan.count
        } else {
            plan.next + 1
        };
        if !matches!(choice, Choice::No) {
            plan.accepted
                .extend(plan.edits[plan.next..end].iter().cloned());
        }
        plan.next = end;
        if end < plan.count {
            state.plan = Some(plan);
            state.preview(window, cx);
            cx.notify();
        } else {
            state.editor.update(cx, |e, cx| {
                e.clear_background_highlights(HighlightKey::BufferSearchHighlights, cx);
                e.set_scroll_position(state.scroll, window, cx);
            });
            plan.edits = std::mem::take(&mut plan.accepted);
            if let Err(e) = self.commit_ex(plan, window, cx) {
                self.dismiss(window, cx);
                self.message(e.to_string(), true, cx);
            }
        }
    }

    fn commit_ex(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        self.validate_ex(cx)?;
        let tab = &mut self.tabs[self.active];
        let editor = tab.editor.clone();
        let count = plan.edits.len();
        if count > 0 {
            editor.update(cx, |e, cx| -> Result<()> {
                ensure!(!e.read_only(cx), storage::READ_ONLY);
                ensure!(
                    e.marked_text_range(window, cx).is_none(),
                    "Terminez la saisie"
                );
                let len = e.text(cx).len();
                let (removed, added) = plan.edits.iter().fold((0, 0), |(r, a), (range, text)| {
                    (r + range.len(), a + text.len())
                });
                ensure!(
                    len - removed + added <= storage::MAX as usize,
                    "Fichier trop volumineux"
                );
                e.finalize_last_transaction(cx);
                e.transact(window, cx, |e, _, cx| {
                    e.edit(
                        plan.edits.into_iter().map(|(r, t)| {
                            (MultiBufferOffset(r.start)..MultiBufferOffset(r.end), t)
                        }),
                        cx,
                    );
                });
                e.finalize_last_transaction(cx);
                Ok(())
            })?;
        }
        tab.query.clone_from(&plan.query);
        tab.find.record_modal(&plan.query, &plan.options);
        self.dismiss(window, cx);
        window.request_virtual_keyboard();
        vim::ios_substituted(&editor, plan.query, window, cx);
        self.message(
            format!("{} résultat(s) · {count} remplacement(s)", plan.count),
            false,
            cx,
        );
        Ok(())
    }
}
