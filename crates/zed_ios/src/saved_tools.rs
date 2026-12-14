//! Explicit local retention of a single approved result. Resolve the card
//! again on tap, then let the thread queue commit one revision atomically.
use super::*;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Keep,
    RequestRemoval,
    Cancel,
    Remove,
}

pub(super) struct Actions {
    view: gpui::WeakEntity<Workspace>,
    field: gpui::EntityId,
    revision: i64,
    pub(super) saved: std::collections::HashSet<Uuid>,
    editable: bool,
    can_keep: bool,
    confirm: Option<Uuid>,
}

impl Actions {
    pub(super) fn new(t: &agent::Thread, o: &Output, cx: &Cx) -> Self {
        Self {
            view: cx.entity().downgrade(),
            field: o.field.entity_id(),
            revision: t.record.revision,
            saved: t.record.saved_tools.iter().map(|a| a.id).collect(),
            editable: !t.private
                && !t.failed
                && t.pending.is_none()
                && t.writing == 0
                && t.record.revision > 0,
            can_keep: !t.record.archived,
            confirm: o.confirm_removal,
        }
    }
    pub(super) fn controls(&self, id: Uuid) -> Option<gpui::Div> {
        if !self.editable {
            return None;
        }
        let mut bar = row()
            .pl_2()
            .flex_wrap()
            .border_b_1()
            .border_color(rgb(LINE));
        if self.saved.contains(&id) {
            if self.confirm == Some(id) {
                bar = bar
                    .child(self.button(id, Action::Cancel, "Annuler", "close", TEXT))
                    .child(self.button(id, Action::Remove, "Retirer la copie", "trash", 0xffb3ae));
            } else {
                bar = bar.child(self.button(
                    id,
                    Action::RequestRemoval,
                    "Conservé sur l’iPhone",
                    "unpin",
                    GREEN,
                ));
            }
        } else if self.can_keep {
            bar = bar.child(self.button(id, Action::Keep, "Conserver sur l’iPhone", "pin", BLUE));
        } else {
            return None;
        }
        Some(bar)
    }

    fn button(
        &self,
        id: Uuid,
        action: Action,
        title: &'static str,
        glyph: &'static str,
        tint: u32,
    ) -> gpui::Div {
        let view = self.view.clone();
        let field = self.field;
        let revision = self.revision;
        let b = div().flex_none().child(
            row()
                .id(SharedString::from(format!("tool-{glyph}-{id}")))
                .h(px(44.))
                .min_w(px(44.))
                .px_2()
                .gap_1()
                .rounded_md()
                .hover(|s| s.bg(rgb(SELECT)))
                .text_size(px(12.))
                .text_color(rgb(tint))
                .child(icon(glyph, tint))
                .child(title)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |w, cx| {
                        if w.panel != Panel::Agent || w.form.is_some() || w.busy {
                            return;
                        }
                        let Some(t) = w.tabs.get_mut(w.active).map(|t| &mut t.thread) else {
                            return;
                        };
                        if !t.can_read()
                            || t.private
                            || t.pending.is_some()
                            || t.failed
                            || t.writing > 0
                            || revision != t.record.revision
                        {
                            return;
                        }
                        let Some(output) =
                            t.output.as_mut().filter(|o| o.field.entity_id() == field)
                        else {
                            return;
                        };
                        if !output.roles.contains(&Role::Tool {
                            id,
                            expanded: Some(true),
                        }) {
                            return;
                        }
                        let saved = t.record.saved_tools.iter().any(|a| a.id == id);
                        let edit = match action {
                            Action::RequestRemoval if saved => {
                                output.confirm_removal = Some(id);
                                cx.notify();
                                return;
                            }
                            Action::Cancel => {
                                output.confirm_removal = None;
                                cx.notify();
                                return;
                            }
                            Action::Remove if saved && output.confirm_removal == Some(id) => {
                                thread_history::Edit::ForgetTool(id)
                            }
                            Action::Keep if !saved && !t.record.archived => {
                                thread_history::Edit::KeepTool(id)
                            }
                            _ => return,
                        };
                        output.confirm_removal = None;
                        output.save_error = None;
                        let owner = t.record.id.clone();
                        if let Err(e) = w.change_thread(&owner, edit, cx) {
                            if let Some(o) = w.tabs[w.active].thread.output.as_mut() {
                                o.save_error = Some(e.to_string());
                                cx.notify();
                            }
                        }
                    });
                }),
        );
        #[cfg(target_env = "sim")]
        let b = workspace_smoke::saved_tool_smoke::locate(id, glyph, b);
        b
    }
}
