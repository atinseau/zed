use super::*;
use uuid::Uuid;

pub(super) fn listen(p: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! action {
        ($name:ident) => {
            cx.listener(|w, _: &agent_queue::$name, win, cx| {
                w.queue_action(concat!("agent::", stringify!($name)), None, win, cx)
            })
        };
    }
    p.on_action(action!(EditFirstQueuedMessage))
        .on_action(action!(RemoveFirstQueuedMessage))
        .on_action(action!(ClearMessageQueue))
        .on_action(action!(ToggleSteerFirstQueuedMessage))
        .on_action(action!(SendNextQueuedMessage))
}

fn command(
    cx: &Cx,
    key: &'static str,
    target: Option<Uuid>,
    glyph: &'static str,
    title: &'static str,
    tint: u32,
) -> gpui::Stateful<gpui::Div> {
    button(
        cx,
        SharedString::from(format!("{key}-{target:?}")),
        glyph,
        title,
        tint,
        move |w, win, cx| w.queue_action(key, target, win, cx),
    )
    .h(px(44.))
    .min_w(px(44.))
}

impl Workspace {
    pub(super) fn queue_bar(&self, thread: &agent::Thread, cx: &Cx) -> gpui::Div {
        let q = &thread.queue;
        let mut bar = row().h(px(44.)).flex_none().px_1().bg(rgb(TITLE));
        if let Some(first) = q.first() {
            let id = first.id;
            let info = if q.paused.is_some() {
                "En pause"
            } else {
                "En attente"
            };
            let summary = if q.expanded {
                format!("{info} · {}", q.entries.len())
            } else {
                format!("{info} ({}) · {}", q.entries.len(), first.text)
            };
            bar = bar.child(
                row()
                    .id("queue-disclosure")
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .h_full()
                    .text_color(rgb(if q.paused.is_some() { ORANGE } else { BLUE }))
                    .child(icon(
                        if q.expanded {
                            "chevron_up"
                        } else {
                            "chevron_down"
                        },
                        MUTED,
                    ))
                    .child(label(summary))
                    .on_click(cx.listener(move |w, _, win, cx| {
                        w.queue_action("queue-toggle", Some(id), win, cx)
                    })),
            );
        } else {
            bar = bar.child(label("À suivre").text_color(rgb(MUTED)).ml_2());
        }
        if thread.pending.is_none() && !q.expanded {
            return bar;
        }
        let add = div().child(command(
            cx,
            "queue-add",
            None,
            "plus",
            if q.first().is_none() { "Question" } else { "" },
            BLUE,
        ));
        #[cfg(target_env = "sim")]
        let add = workspace_smoke::queue_smoke::locate(add);
        bar = bar.child(add);
        if self.profile_policy(true).is_ok() {
            bar = bar.child(command(
                cx,
                "queue-edit-file",
                None,
                "pencil",
                if q.first().is_none() { "Modifier" } else { "" },
                GREEN,
            ));
        }
        bar
    }
    pub(super) fn queue_list(
        &self,
        panel: gpui::Div,
        thread: &agent::Thread,
        cx: &Cx,
    ) -> gpui::Div {
        let mut list = div()
            .id("agent-queue")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2();
        if let Some(pending) = &thread.pending {
            let id = pending.id;
            list = list.child(
                row()
                    .pl_2()
                    .mb_1()
                    .child(label(pending.prompt.clone()).text_color(rgb(MUTED)))
                    .child(
                        button(
                            cx,
                            "queue-stop",
                            "stop",
                            "Arrêter",
                            0xffb3ae,
                            move |w, _, cx| w.stop_agent(id, cx),
                        )
                        .h(px(44.)),
                    ),
            );
        }
        if let Some(reason) = &thread.queue.paused {
            list = list.child(
                div()
                    .whitespace_normal()
                    .mb_2()
                    .text_color(rgb(ORANGE))
                    .child(reason.clone()),
            );
        }
        for (i, e) in thread.queue.entries.iter().enumerate() {
            let target = Some(e.id);
            let mode = if e.edit {
                "Modification"
            } else if e.steer {
                "Après l’outil"
            } else {
                "Question"
            };
            let actions = row()
                .flex_wrap()
                .justify_between()
                .child(command(
                    cx,
                    "agent::SendNextQueuedMessage",
                    target,
                    "fast_forward",
                    "Envoyer",
                    BLUE,
                ))
                .when(!e.edit, |r| {
                    r.child(command(
                        cx,
                        "agent::ToggleSteerFirstQueuedMessage",
                        target,
                        if e.steer {
                            "bolt_filled"
                        } else {
                            "bolt_outlined"
                        },
                        "",
                        if e.steer { ORANGE } else { MUTED },
                    ))
                })
                .child(command(
                    cx,
                    "agent::EditFirstQueuedMessage",
                    target,
                    "pencil",
                    "",
                    TEXT,
                ))
                .child(command(
                    cx,
                    "agent::RemoveFirstQueuedMessage",
                    target,
                    "trash",
                    "",
                    0xffb3ae,
                ));
            list = list.child(
                div()
                    .mb_2()
                    .p_2()
                    .bg(rgb(TITLE))
                    .rounded_md()
                    .child(label(format!("{} · {mode}", i + 1)).text_color(rgb(MUTED)))
                    .child(div().mt_1().whitespace_normal().child(e.text.clone()))
                    .child(actions),
            );
        }
        list=list.child(div().text_size(px(12.)).whitespace_normal().text_color(rgb(MUTED))
            .child("Envoyer interrompt la réponse en cours. L’éclair ajoute la première question après la décision sur l’outil."))
            .child(command(cx,"agent::ClearMessageQueue",None,"list_x","Vider la file",0xffb3ae));
        panel.child(list)
    }
}
