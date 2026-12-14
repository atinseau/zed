use super::*;
use agent_profiles::{Catalog, EDIT, Op, Picker, READ, permits, readable};

fn control(
    cx: &Cx,
    id: impl Into<gpui::ElementId>,
    glyph: &str,
    title: &'static str,
    tint: u32,
    op: Op,
) -> gpui::Stateful<gpui::Div> {
    button(cx, id, glyph, title, tint, move |w, win, cx| {
        w.profile_op(op.clone(), win, cx)
    })
    .h(px(44.))
}
fn line(cx: &Cx, title: &'static str, glyph: &str, tint: u32, op: Op) -> gpui::Stateful<gpui::Div> {
    control(cx, title, glyph, title, tint, op)
        .w_full()
        .justify_start()
}
impl Workspace {
    pub(super) fn profile_row(&self, thread: &agent::Thread, cx: &Cx) -> gpui::Div {
        let c = self.agent_catalog();
        let profile = c.get(c.id(thread));
        let name = profile
            .map(|p| p.name.to_string())
            .unwrap_or_else(|| "Profil supprimé".into());
        let mut r = row().px_1().gap_1().child(
            row()
                .id("current-agent-profile")
                .flex_1()
                .min_w_0()
                .h(px(44.))
                .px_2()
                .rounded_md()
                .bg(rgb(TITLE))
                .child(label(name).text_color(rgb(BLUE)))
                .child(icon("chevron_down", BLUE))
                .on_click(cx.listener(|w, _, win, cx| w.profile_op(Op::Open, win, cx))),
        );
        if profile.is_some_and(readable) {
            let toggle = div().child(button(
                cx,
                "agent-read-tools",
                if thread.explore { "check" } else { "circle" },
                "Explorer",
                if thread.explore { BLUE } else { MUTED },
                |w, _, cx| w.toggle_exploration(cx),
            ));
            #[cfg(target_env = "sim")]
            let toggle = workspace_smoke::locate_explore(toggle);
            r = r.child(toggle)
        }
        #[cfg(target_env = "sim")]
        let r = workspace_smoke::profile_smoke::locate(r);
        r
    }
    pub(super) fn profiles_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        t: &agent::Thread,
        picker: &Picker,
        cx: &Cx,
    ) -> gpui::Div {
        let c = self.agent_catalog();
        let selected = c.id(t);
        let back = if matches!(picker, Picker::Select(_)) {
            Op::Close
        } else {
            Op::Open
        };
        let header = header
            .child(control(cx, "profile-back", "arrow_left", "", BLUE, back))
            .child(label("Profils de l’agent"));
        let mut list = div()
            .id("profile-list")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .px_2()
            .py_1();
        match picker {
            Picker::Select(at) => {
                list = list.track_scroll(&t.profile_scroll);
                for (i, key) in c.entries().into_iter().enumerate() {
                    let Some(p) = c.get(key) else { continue };
                    let id = key.to_owned();
                    let n = READ.iter().filter(|(k, _)| permits(p, k)).count();
                    let mode = if permits(p, EDIT) {
                        "Modifications"
                    } else {
                        "Questions"
                    };
                    let detail = match n {
                        0 => format!("{mode} · sans outils"),
                        1 => format!("{mode} · 1 outil"),
                        _ => format!("{mode} · {n} outils"),
                    };
                    let title = if key == c.default_id() {
                        format!("{} · par défaut", p.name)
                    } else {
                        p.name.to_string()
                    };
                    list = list.child(
                        row()
                            .mb_1()
                            .rounded_md()
                            .when(i == *at, |r| r.bg(rgb(SELECT)))
                            .child(
                                row()
                                    .id(("choose-profile", i))
                                    .min_h(px(60.))
                                    .px_2()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .child(icon(
                                        if key == selected { "check" } else { "circle" },
                                        if key == selected { GREEN } else { MUTED },
                                    ))
                                    .child(div().flex_1().min_w_0().child(label(title)).child(
                                        label(detail).text_size(px(12.)).text_color(rgb(MUTED)),
                                    ))
                                    .on_click(cx.listener(move |w, _, win, cx| {
                                        w.profile_op(Op::Choose(id.clone()), win, cx)
                                    })),
                            )
                            .child(control(
                                cx,
                                ("profile-edit", i),
                                "ellipsis",
                                "",
                                BLUE,
                                Op::Manage(key.into()),
                            )),
                    )
                }
                list=list.child(note("Choisir un profil pour ce fil. Chaque lecture supplémentaire demande votre accord avant le partage avec le modèle.",MUTED));
            }
            Picker::Manage { id, confirm } => {
                let Some(p) = c.get(id) else {
                    return panel
                        .child(header)
                        .child(note("Ce profil a été supprimé.", ORANGE));
                };
                list = list.child(note(p.name.to_string(), BLUE));
                if *confirm {
                    list=list.child(note(if Catalog::builtin(id){"Restaurer les outils d’origine de ce profil ?"}else{"Supprimer ce profil ? Les fils concernés devront choisir un autre profil."},ORANGE))
                        .child(line(cx,"Confirmer","check",ORANGE,Op::Remove(id.clone(),true)))
                        .child(line(cx,"Annuler","close",TEXT,Op::Manage(id.clone())));
                } else {
                    list = list.child(line(
                        cx,
                        "Utiliser dans ce fil",
                        "arrow_right",
                        BLUE,
                        Op::Choose(id.clone()),
                    ));
                    for (i, (key, title)) in READ
                        .into_iter()
                        .chain([(EDIT, "Proposer des modifications")])
                        .enumerate()
                    {
                        let on = permits(p, key);
                        list = list.child(
                            control(
                                cx,
                                ("profile-tool", i),
                                if on { "check" } else { "circle" },
                                title,
                                if on { GREEN } else { TEXT },
                                Op::Tool(id.clone(), key),
                            )
                            .w_full()
                            .justify_start(),
                        );
                    }
                    list=list.child(note("Réglages propres à ce projet et à ce modèle. Les nouvelles propositions passent par la revue.",MUTED));
                    if c.default_id() != id {
                        list = list.child(line(
                            cx,
                            "Définir par défaut",
                            "star",
                            BLUE,
                            Op::Default(id.clone()),
                        ))
                    }
                    list = list.child(line(
                        cx,
                        "Dupliquer…",
                        "copy",
                        TEXT,
                        Op::Name(id.clone(), true),
                    ));
                    if !Catalog::builtin(id) {
                        list = list.child(line(
                            cx,
                            "Renommer…",
                            "pencil",
                            TEXT,
                            Op::Name(id.clone(), false),
                        ))
                    }
                    if c.changed(id) {
                        list = list.child(line(
                            cx,
                            if Catalog::builtin(id) {
                                "Réinitialiser…"
                            } else {
                                "Supprimer…"
                            },
                            "trash",
                            ORANGE,
                            Op::Remove(id.clone(), false),
                        ))
                    }
                }
            }
        }
        panel.child(header).child(list)
    }
}
