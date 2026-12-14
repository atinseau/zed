use super::*;
use editor::{Anchor, MultiBufferOffset, SelectionEffects, ToOffset};
use std::ops::Range;

#[derive(Clone)]
struct Place {
    path: String,
    editor: gpui::EntityId,
    selection: Range<Anchor>,
    fallback: Range<language::Point>,
}

impl Place {
    fn capture(tab: &Document, cx: &App) -> Self {
        let editor = tab.editor.read(cx);
        let selection = editor.selections.newest_anchor();
        let multi = editor.buffer().read(cx).read(cx);
        let text = tab.buffer.read(cx).text_snapshot();
        let point = |anchor: &Anchor| text.offset_to_point(anchor.to_offset(&multi).0);
        Self {
            editor: tab.editor.entity_id(),
            path: tab.path.clone(),
            fallback: point(&selection.start)..point(&selection.end),
            selection: selection.start..selection.end,
        }
    }

    fn offsets(&self, tab: &Document, cx: &App) -> Range<MultiBufferOffset> {
        if self.editor == tab.editor.entity_id() {
            let buffer = tab.editor.read(cx).buffer().read(cx).read(cx);
            self.selection.start.to_offset(&buffer)..self.selection.end.to_offset(&buffer)
        } else {
            // A reopened buffer has a new edit history. Never resolve an anchor
            // against a different buffer, even if the path and text still match.
            let text = tab.buffer.read(cx).text_snapshot();
            let offset = |point| {
                MultiBufferOffset(text.point_to_offset(text.clip_point(point, editor::Bias::Left)))
            };
            offset(self.fallback.start)..offset(self.fallback.end)
        }
    }
}

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Place>,
    forward: VecDeque<Place>,
    pub replaying: bool,
    pub version: usize,
}

impl History {
    pub(super) fn rename_entry(&mut self, change: &entry_rename::Change<'_>) {
        for stack in [&mut self.back, &mut self.forward] {
            stack.retain(|p| !change.occupied(&p.path));
            for p in stack {
                change.rebase(&mut p.path);
            }
        }
        self.version = self.version.wrapping_add(1);
    }
    pub fn available(&self, back: bool) -> bool {
        !self.stack(back).is_empty()
    }
    fn stack(&self, back: bool) -> &VecDeque<Place> {
        if back { &self.back } else { &self.forward }
    }
    fn stack_mut(&mut self, back: bool) -> &mut VecDeque<Place> {
        if back {
            &mut self.back
        } else {
            &mut self.forward
        }
    }
    fn push(&mut self, back: bool, place: Place) {
        let stack = self.stack_mut(back);
        stack.push_front(place);
        stack.truncate(100);
        self.version = self.version.wrapping_add(1);
    }
}

pub(super) struct Move {
    target: Place,
    from: Option<Place>,
    back: bool,
    pub version: usize,
}

impl Workspace {
    pub(super) fn record_location(&mut self, cx: &App) {
        if self.history.replaying {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.draft_title.is_some() {
            return;
        }
        let place = Place::capture(tab, cx);
        self.history.forward.clear();
        if self.history.back.front().is_some_and(|last| {
            last.editor == place.editor && last.offsets(tab, cx) == place.offsets(tab, cx)
        }) {
            return;
        }
        self.history.push(true, place);
    }

    pub(super) fn navigate_history(
        &mut self,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let tab = self.tabs.get(self.active);
        let from = tab.map(|tab| Place::capture(tab, cx));
        while let (Some(tab), Some(from), Some(place)) =
            (tab, &from, self.history.stack(back).front())
        {
            if place.path != tab.path || place.offsets(tab, cx) != from.offsets(tab, cx) {
                break;
            }
            self.history.stack_mut(back).pop_front();
        }
        let Some(target) = self.history.stack(back).front().cloned() else {
            cx.notify();
            return;
        };
        let step = Move {
            target,
            back,
            from,
            version: self.history.version,
        };
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.path == step.target.path)
        {
            self.history.replaying = true;
            self.activate(index, window, cx);
            self.history.replaying = false;
            self.finish_navigation(step, window, cx);
        } else if let Some(project) = self.project.clone() {
            self.start(
                project,
                step.target.path.clone(),
                Operation::Read,
                Some(Completion::Navigate(Box::new(step))),
                window,
                cx,
            );
        }
    }

    pub(super) fn finish_navigation(
        &mut self,
        step: Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.path == step.target.path)
        else {
            return;
        };
        let range = step.target.offsets(tab, cx);
        self.history.stack_mut(step.back).pop_front();
        if let Some(place) = step.from {
            self.history.push(!step.back, place);
        }
        tab.editor.update(cx, |editor, cx| {
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                window,
                cx,
                |selections| selections.select_ranges([range]),
            );
        });
        cx.notify();
    }
}
