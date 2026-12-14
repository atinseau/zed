//! Agent message editor. Keep the GPUI editor alive across size changes and
//! explicit draft saves, including selections and undo history.
use super::*;
use editor::{EditorMode, SizingBehavior};

actions!(agent, [ExpandMessageEditor]);

#[derive(PartialEq)]
struct Destination {
    owner: gpui::EntityId,
    thread: String,
    scope: Option<String>,
    private: bool,
}
pub(super) struct Draft {
    sources: crate::agent_context::Sources,
    destination: Destination,
    editor: Entity<Editor>,
}
pub(super) struct Session {
    destination: Destination,
    pub expanded: bool,
    pub edit: bool,
    pub picking: bool,
    pub branch_collapsed: bool,
    pub mentions: Option<thread_mention::Picker>,
    pub directory: Option<directory_context::Picker>,
    pub symbol: Option<symbol_context::Picker>,
    pub diagnostic_picker: diagnostic_context::Picker,
    pub sources: crate::agent_context::Sources,
    pub draft_slot: Option<usize>,
}
impl Form {
    pub(super) fn composing(&self) -> bool {
        matches!(self, Self::Prompt(_) | Self::Follow(_))
    }
}
impl Workspace {
    fn destination(&self) -> Option<Destination> {
        let tab = self.tabs.get(self.active)?;
        Some(Destination {
            owner: tab.editor.entity_id(),
            thread: tab.thread.record.id.clone(),
            scope: self.agent_scope().ok(),
            private: tab.thread.private,
        })
    }

    pub(super) fn begin_composer(
        &mut self,
        form: &Form,
        initial: Option<String>,
        hint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        let slot = if initial.is_none() {
            match form {
                Form::Prompt(edit) => Some(usize::from(*edit)),
                Form::Follow(c) if c.message.is_none() => Some(usize::from(c.edit)),
                _ => None,
            }
        } else {
            None
        };
        let edit = matches!(form, Form::Prompt(true)) || matches!(form,Form::Follow(c) if c.edit);
        let sources = self.composer_sources(form);
        self.composer = self.destination().map(|destination| Session {
            sources,
            edit,
            picking: false,
            branch_collapsed: false,
            diagnostic_picker: Default::default(),
            mentions: None,
            directory: None,
            symbol: None,
            destination,
            expanded: false,
            draft_slot: slot,
        });
        if let Some(i) = slot
            && let Some(tab) = self.tabs.get_mut(self.active)
            && let Some(draft) = tab.thread.drafts[i].take()
            && self
                .composer
                .as_ref()
                .is_some_and(|s| s.destination == draft.destination)
        {
            if let Some(s) = self.composer.as_mut() {
                s.sources = draft.sources;
            }
            draft.editor.update(cx, |e, cx| {
                e.set_mode(compact_mode());
                e.set_placeholder_text(hint, window, cx);
                cx.notify();
            });
            return draft.editor;
        }
        cx.new(|cx| {
            let mut field = Editor::auto_height(2, 4, window, cx);
            field.set_soft_wrap();
            field.set_show_indent_guides(false, cx);
            field.set_show_wrap_guides(false, cx);
            field.set_show_gutter(false, cx);
            field.set_autoindent(false);
            field.set_use_autoclose(false);
            field.set_placeholder_text(hint, window, cx);
            if let Some(text) = initial {
                field.set_text(text, window, cx);
            }
            field
        })
    }

    pub(super) fn check_composer(&mut self, cx: &mut Context<Self>) -> bool {
        if self.picking_context() {
            return false;
        }
        if self
            .composer
            .as_ref()
            .is_some_and(|s| Some(&s.destination) == self.destination().as_ref())
        {
            return true;
        }
        self.message(
            "Fichier, fil ou serveur modifié. Vérifiez la destination.",
            true,
            cx,
        );
        false
    }

    pub(super) fn keep_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.check_composer(cx) {
            return;
        }
        let Some(slot) = self.composer.as_ref().and_then(|s| s.draft_slot) else {
            return;
        };
        if let Err(e) = crate::thread_store::validate_prompt(&self.input.read(cx).text(cx)) {
            self.message(e.to_string(), true, cx);
            return;
        }
        let Some(session) = self.composer.take() else {
            return;
        };
        self.tabs[self.active].thread.drafts[slot] = Some(Draft {
            destination: session.destination,
            sources: session.sources,
            editor: self.input.clone(),
        });
        self.dismiss(window, cx);
        self.message("Brouillon conservé dans ce fil", false, cx);
    }

    pub(super) fn expand_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.composer.as_mut() else {
            return;
        };
        session.expanded = !session.expanded;
        let mode = if session.expanded {
            EditorMode::Full {
                scale_ui_elements_with_buffer_font_size: false,
                show_active_line_background: false,
                sizing_behavior: SizingBehavior::ExcludeOverscrollMargin,
            }
        } else {
            compact_mode()
        };
        self.input.update(cx, |editor, cx| {
            editor.set_mode(mode);
            cx.notify();
        });
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
}

fn compact_mode() -> EditorMode {
    EditorMode::AutoHeight {
        min_lines: 2,
        max_lines: Some(4),
    }
}

pub(super) fn bind(cx: &mut App) {
    let context = Some("DuoComposer > Editor");
    cx.bind_keys([
        KeyBinding::new("shift-alt-escape", ExpandMessageEditor, context),
        KeyBinding::new("cmd-shift-v", zed_actions::agent::PasteRaw, context),
        KeyBinding::new("enter", zed_actions::agent::Chat, context),
        KeyBinding::new("shift-enter", editor::actions::Newline, context),
    ]);
}
