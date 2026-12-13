//! A document on a paired host has an editor and a singleton buffer, but
//! no local Project or LspStore. Reuse Zed's display map and selection rules.
use super::*;
use gpui::EntityInputHandler;
use language::Buffer;
use std::rc::Rc;

pub trait PairedHintProvider {
    fn hints(
        &self,
        buffer: &Entity<Buffer>,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<Vec<InlayHint>>;
}

pub(crate) struct PairedHints {
    provider: Rc<dyn PairedHintProvider>,
    task: Option<Task<()>>,
    pub(super) hints: HashMap<InlayId, InlayHint>,
    next_id: usize,
}

impl Editor {
    pub fn set_paired_hint_provider(&mut self, provider: Rc<dyn PairedHintProvider>) {
        assert!(self.project.is_none());
        if let Some(cache) = &mut self.inlay_hints {
            cache.toggle(false);
        }
        self.paired_hints = Some(PairedHints {
            provider,
            task: None,
            hints: HashMap::default(),
            next_id: 0,
        });
    }

    pub fn invalidate_paired_hints(&mut self, cx: &mut Context<Self>) {
        if let Some(paired) = self.paired_hints.as_mut() {
            paired.task.take();
            paired.hints.clear();
            self.clear_inlay_hints(cx);
            cx.notify();
        }
    }

    pub fn refresh_paired_hints(
        &mut self,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_paired_hints(cx);
        if !self.inlay_hints_enabled() || !self.lsp_data_enabled() {
            return;
        }
        let Some(paired) = self.paired_hints.as_mut() else {
            return;
        };
        let Some(buffer) = self.buffer.read(cx).as_singleton() else {
            return;
        };
        let version = buffer.read(cx).version();
        let task = paired.provider.hints(&buffer, manual, window, cx);
        paired.task = Some(cx.spawn(async move |editor, cx| {
            let hints = task.await;
            editor
                .update(cx, |editor, cx| {
                    if !editor.inlay_hints_enabled()
                        || buffer.read(cx).version() != version
                        || editor.buffer.read(cx).as_singleton().as_ref() != Some(&buffer)
                    {
                        return;
                    }
                    let Some(paired) = editor.paired_hints.as_mut() else {
                        return;
                    };
                    let snapshot = buffer.read(cx).snapshot();
                    let multi = editor.buffer.read(cx).snapshot(cx);
                    let mut entries = hints
                        .into_iter()
                        .map(|hint| {
                            let offset = hint.position.to_offset(&snapshot);
                            let id = InlayId::Hint(paired.next_id);
                            paired.next_id += 1;
                            (LanguageServerId(1), id, hint, offset)
                        })
                        .collect::<Vec<_>>();
                    entries.sort_by_key(|(_, _, _, offset)| *offset);
                    normalize_hint_biases(&mut entries, vec![], &snapshot, &multi);
                    let anchors = multi.text_anchors_to_visible_anchors(
                        entries.iter().map(|(_, _, hint, _)| hint.position),
                    );
                    let mut visible = Vec::new();
                    for (position, (_, id, hint, _)) in anchors.into_iter().zip(entries) {
                        let Some(position) = position else { continue };
                        visible.push(Inlay::hint(id, position, &hint));
                        if let Some(cache) = &mut editor.inlay_hints {
                            cache.added_hints.insert(id, hint.kind);
                        }
                        paired.hints.insert(id, hint);
                    }
                    editor.splice_inlays(&[], visible, cx);
                })
                .ok();
        }));
    }

    #[cfg(target_env = "sim")]
    pub fn paired_hint_labels(&self, cx: &App) -> Vec<String> {
        Self::visible_inlay_hints(self.display_map.read(cx))
            .map(|hint| hint.text().to_string())
            .collect()
    }

    pub fn has_editable_paired_hint(&self) -> bool {
        self.paired_hints
            .as_ref()
            .is_some_and(|p| p.hints.values().any(|h| h.text_edits.is_some()))
    }

    pub(super) fn apply_paired_hints(
        &mut self,
        targets: impl Iterator<Item = HintTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.marked_text_range(window, cx).is_some() || !self.can_accept_inlay_hint(cx) {
            return false;
        }
        let display = self.display_snapshot(cx);
        let Some(paired) = &self.paired_hints else {
            return false;
        };
        let Some(buffer) = self.buffer.read(cx).as_singleton() else {
            return false;
        };
        let snapshot = buffer.read(cx).snapshot();
        let mut edits = Vec::new();
        let mut seen = HashSet::default();
        for target in targets {
            if !seen.insert(target.hint_id) {
                continue;
            }
            if target.buffer_id != snapshot.remote_id()
                || !display.is_inlay_visible(target.hint_id, target.position)
            {
                return false;
            }
            let Some(changes) = paired
                .hints
                .get(&target.hint_id)
                .and_then(|hint| hint.text_edits.as_ref())
            else {
                continue;
            };
            if &changes.buffer_version != snapshot.version() {
                return false;
            }
            edits.extend(changes.edits.iter().map(|(range, text)| {
                (
                    range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot),
                    text.clone(),
                )
            }));
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        edits.dedup();
        if edits.is_empty()
            || edits
                .windows(2)
                .any(|p| p[0].0.end > p[1].0.start || p[0].0.start == p[1].0.start)
        {
            return false;
        }
        self.invalidate_paired_hints(cx);
        self.finalize_last_transaction(cx);
        self.transact(window, cx, |_, _, cx| {
            buffer.update(cx, |buffer, cx| buffer.edit(edits, None, cx));
        });
        self.finalize_last_transaction(cx);
        true
    }
}
