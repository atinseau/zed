use super::*;
use std::path::Path;

fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px_3()
        .py_2()
        .text_size(px(13.))
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text.into())
}

impl Workspace {
    pub(super) fn environment_panel(
        &self,
        panel: gpui::Div,
        mut header: gpui::Div,
        cx: &Cx,
    ) -> gpui::Div {
        let state = &self.environments;
        header = header.child(icon("terminal", BLUE)).child(label("Python"));
        if state.available && state.pending.is_none() {
            header = header
                .child(button(
                    cx,
                    "reload-python",
                    "refresh_title",
                    "",
                    TEXT,
                    |w, win, cx| w.open_toolchains(None, win, cx),
                ))
                .child(button(
                    cx,
                    "add-python",
                    "plus",
                    "Ajouter",
                    BLUE,
                    |w, win, cx| w.add_toolchain(win, cx),
                ));
        }
        let mut body = div()
            .id("python-environments")
            .track_scroll(&state.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(note(
                state.message.clone(),
                if state.failed { ORANGE } else { MUTED },
            ));
        if state.available && state.pending.is_none() {
            let active = self.python_environment();
            for (i, option) in std::iter::once(None)
                .chain(state.choices.iter().cloned().map(Some))
                .enumerate()
            {
                let selected = option == active;
                let (title, detail) = match &option {
                    Some(item) => {
                        let tc = item.toolchain(Path::new(""));
                        (tc.name, tc.path)
                    }
                    None => ("Par défaut".into(), "Sans environnement virtuel".into()),
                };
                let custom = option
                    .as_ref()
                    .map(|s| s.directory.clone())
                    .filter(|p| self.custom_environments().contains(p));
                let card = row()
                    .min_w_0()
                    .flex_1()
                    .id(("python-env", i))
                    .px_3()
                    .gap_2()
                    .min_h(px(64.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .when(i == state.cursor, |r| r.bg(rgb(SELECT)))
                    .child(icon(
                        if selected { "check" } else { "terminal_alt" },
                        if selected { BLUE } else { MUTED },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py_2()
                            .child(div().whitespace_normal().text_color(rgb(TEXT)).child(title))
                            .child(
                                div()
                                    .whitespace_normal()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(detail),
                            ),
                    )
                    .on_click(cx.listener(move |w, _, win, cx| {
                        if let Err(e) = w.select_environment(option.clone(), false, win, cx) {
                            w.message(format!("{e:#}"), true, cx);
                        }
                    }));
                let wrapper = row().child(card).when_some(custom, |r, path| {
                    r.child(button(
                        cx,
                        ("clear-python", i),
                        "close",
                        "Oublier",
                        TEXT,
                        move |w, win, cx| {
                            if let Err(e) = w.forget_environment(&path, win, cx) {
                                w.message(format!("{e:#}"), true, cx)
                            }
                        },
                    ))
                });
                #[cfg(target_env = "sim")]
                let wrapper = if i <= 1 {
                    workspace_smoke::task_smoke::mark(wrapper, i == 0)
                } else {
                    wrapper
                };
                body = body.child(wrapper);
            }
            for (i, path) in self
                .custom_environments()
                .iter()
                .filter(|p| !state.choices.iter().any(|s| s.directory == **p))
                .cloned()
                .enumerate()
            {
                body = body.child(
                    row()
                        .pl_3()
                        .child(label(path.clone()).text_color(rgb(MUTED)))
                        .child(button(
                            cx,
                            ("forget-python", i),
                            "close",
                            "Oublier",
                            TEXT,
                            move |w, win, cx| {
                                if let Err(e) = w.forget_environment(&path, win, cx) {
                                    w.message(format!("{e:#}"), true, cx)
                                }
                            },
                        )),
                );
            }
            if let Some(item) = &active
                && !state.choices.contains(item)
            {
                body = body.child(note(
                    format!("Choix indisponible · {}", item.directory),
                    ORANGE,
                ));
            }
            body = body.child(note(
                "Ce choix s’applique à l’analyse Python et aux tâches sur Ce Mac.",
                MUTED,
            ));
            body = body.child(
                row()
                    .pl_1()
                    .child(button(
                        cx,
                        "env-diagnostics",
                        "check",
                        "Vérifier",
                        BLUE,
                        |w, win, cx| w.navigate_symbol(Method::Diagnostics, win, cx),
                    ))
                    .child(button(
                        cx,
                        "env-tasks",
                        "play_outlined",
                        "Tâches",
                        TEXT,
                        |w, win, cx| w.open_jobs(&zed_actions::Spawn::modal(), win, cx),
                    )),
            );
        }
        panel.child(header).child(body)
    }
}
