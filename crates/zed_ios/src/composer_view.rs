use super::*;
use theme::ActiveTheme;
use zed_actions::agent::{Chat, PasteRaw};

impl Workspace {
    pub(super) fn composer_view(&self, form: &Form, short: bool, cx: &Cx) -> gpui::Div {
        let session = self.composer.as_ref();
        let expanded = session.is_some_and(|s| s.expanded);
        let full = expanded || short;
        let follow = matches!(form, Form::Follow(_));
        let send = match form {
            Form::Follow(c) if c.message.is_some() => "Valider",
            Form::Follow(_) => "Ajouter",
            _ => "Envoyer",
        };
        let limit = crate::thread_store::MAX_PROMPT;
        let size = self.input.read(cx).buffer().read(cx).len(cx).0;
        let mut toolbar = row()
            .flex_none()
            .child(button(
                cx,
                "expand-message",
                if expanded { "minimize" } else { "maximize" },
                "",
                BLUE,
                |w, win, cx| w.expand_composer(win, cx),
            ))
            .when(session.is_some_and(|s| s.draft_slot.is_some()), |row| {
                row.child(button(
                    cx,
                    "keep-message",
                    "",
                    "Brouillon",
                    TEXT,
                    |w, win, cx| w.keep_draft(win, cx),
                ))
            });
        if follow {
            toolbar = toolbar.child(button(
                cx,
                "send-now",
                "fast_forward",
                "Maintenant",
                BLUE,
                |w, win, cx| w.send_immediately(win, cx),
            ));
        }
        #[cfg(target_env = "sim")]
        let toolbar = workspace_smoke::queue_smoke::toolbar(toolbar);
        let mut input = form_field(cx.theme()).min_h_0().child(self.input.clone());
        if !expanded {
            input = input.flex_none().w_full();
        }
        let draft = if size <= limit {
            self.input.read(cx).text(cx)
        } else {
            String::new()
        };
        let mention = draft.trim_end().ends_with("@diagnostics") && self.has_diagnostic_context();
        let thread = draft.trim_end().ends_with("@thread");
        let symbol =
            draft.trim_end().ends_with("@symbol") || draft.trim_end().ends_with("@symbole");
        let directory =
            draft.trim_end().ends_with("@directory") || draft.trim_end().ends_with("@dossier");
        let diff = draft.trim_end().ends_with("@diff")
            && self.git_supported()
            && session.is_some_and(|s| !s.edit && s.sources.branch.is_none());
        let details = if size > limit {
            format!("Trop long · {size} / {limit} octets")
        } else {
            let summary = session.map_or_else(String::new, |s| s.sources.summary());
            format!(
                "{summary} · {} · {}",
                self.settings.model(),
                self.settings.endpoint()
            )
        };
        let mut body = div()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .px_2()
            .pt_1()
            .key_context("DuoComposer")
            .capture_action(
                cx.listener(|w, _: &composer::ExpandMessageEditor, win, cx| {
                    cx.stop_propagation();
                    w.expand_composer(win, cx);
                }),
            )
            .capture_action(cx.listener(|w, _: &agent_queue::SendImmediately, win, cx| {
                cx.stop_propagation();
                w.send_immediately(win, cx);
            }))
            .capture_action(cx.listener(|w, _: &editor::actions::Newline, win, cx| {
                cx.stop_propagation();
                // A message may switch from an indented snippet back to prose.
                w.input.update(cx, |e, cx| e.insert("\n", win, cx));
            }))
            .capture_action(cx.listener(|w, _: &Chat, win, cx| {
                cx.stop_propagation();
                w.submit(win, cx);
            }))
            .capture_action(cx.listener(|w, _: &PasteRaw, win, cx| {
                cx.stop_propagation();
                w.input.update(cx, |editor, cx| {
                    editor.paste(&editor::actions::Paste, win, cx)
                });
            }));
        if full {
            body = body.flex_1().min_h_0()
        } else {
            body = body.flex_none()
        }
        body.child(
            row()
                .flex_none()
                .child(button(
                    cx,
                    "pick-context",
                    "paperclip",
                    if symbol {
                        "@Symbole"
                    } else if directory {
                        "@Dossier"
                    } else if diff {
                        "@Diff"
                    } else if thread {
                        "@Fil"
                    } else if mention {
                        "@Diagnostics"
                    } else {
                        "Contexte"
                    },
                    BLUE,
                    move |w, win, cx| {
                        w.open_context(false, win, cx);
                        if symbol {
                            w.show_symbol_context(win, cx);
                        } else if directory {
                            w.load_directory(false, win, cx);
                        } else if diff {
                            w.load_branch_context(true, win, cx);
                        } else if thread {
                            w.show_mentions(win, cx);
                        } else if mention {
                            w.load_diagnostic_context(win, cx);
                        }
                    },
                ))
                .child(
                    div()
                        .id("composer-context")
                        .flex_1()
                        .min_w_0()
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .pb_1()
                        .text_size(px(11.))
                        .text_color(rgb(if size > limit { 0xff9990 } else { MUTED }))
                        .child(details),
                ),
        )
        .child(input)
        .child(toolbar.child(div().flex_1()).child(button(
            cx,
            "ok",
            "send",
            send,
            BLUE,
            |w, win, cx| w.submit(win, cx),
        )))
    }
}
