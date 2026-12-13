use super::*;

fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px_3()
        .py_1()
        .text_size(px(12.))
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text.into())
}

fn changes(diff: &str) -> gpui::Div {
    let mut body = div().py_1().bg(rgb(LINE)).text_size(px(12.));
    for line in diff.lines() {
        let color = match line.as_bytes().first() {
            Some(b'+') => GREEN,
            Some(b'-') => 0xffb3ae,
            Some(b'@') => BLUE,
            _ => TEXT,
        };
        body = body.child(
            div()
                .px_2()
                .text_color(rgb(color))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    body
}

impl Workspace {
    pub(super) fn git_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        let header = header
            .child(icon("git_branch", BLUE))
            .child(label("Git"))
            .child(button(
                cx,
                "git-refresh",
                "refresh_title",
                "",
                TEXT,
                |this, _, cx| this.run_git(GitCommand::Status, cx),
            ));
        let mut list = div()
            .id("git-files")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        let Some(report) = &self.git_report else {
            return panel.child(header).child(note(
                if self.git_error.is_empty() {
                    "Actualisez le dépôt Git".to_owned()
                } else {
                    self.git_error.clone()
                },
                MUTED,
            ));
        };
        if !report.initialized {
            return panel
                .child(header)
                .child(note("Ce projet n’a pas encore de dépôt Git.", MUTED))
                .child(button(
                    cx,
                    "git-init",
                    "git_branch_plus",
                    "Initialiser Git",
                    BLUE,
                    |this, _, cx| this.run_git(GitCommand::Init, cx),
                ));
        }
        let mut panel = panel.child(header);
        if let Some(diff) = &report.diff {
            return panel
                .child(button(
                    cx,
                    "git-back",
                    "arrow_left",
                    "Modifications",
                    BLUE,
                    |this, _, cx| {
                        if let Some(report) = &mut this.git_report {
                            report.diff = None;
                        }
                        cx.notify();
                    },
                ))
                .child(
                    div()
                        .id("git-diff")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(changes(diff)),
                );
        }
        list = list.child(
            row()
                .pl_3()
                .gap_1()
                .min_h(px(40.))
                .child(icon("git_branch", MUTED))
                .child(label(report.branch.clone()))
                .when(!report.history.is_empty(), |r| {
                    r.child(button(
                        cx,
                        "git-branch",
                        "git_branch_plus",
                        "Branche",
                        BLUE,
                        |this, window, cx| this.present(Form::Branch, window, cx),
                    ))
                }),
        );
        if self.tabs.iter().any(|tab| tab.dirty) {
            list = list.child(note("Git affiche les versions enregistrées.", ORANGE));
        }
        if report.files.is_empty() {
            list = list.child(note("Aucune modification", GREEN));
        }
        for staged in [true, false] {
            let count = report
                .files
                .iter()
                .filter(|file| file.staged == staged)
                .count();
            if count == 0 {
                continue;
            }
            let name = if staged { "Index" } else { "Modifications" };
            list = list.child(note(format!("{name} · {count}"), MUTED));
            for (index, file) in report
                .files
                .iter()
                .enumerate()
                .filter(|(_, file)| file.staged == staged)
            {
                let path = file.path.clone();
                let action = if staged {
                    GitCommand::Unstage(path.clone())
                } else {
                    GitCommand::Stage(path.clone())
                };
                let tint = match file.kind.as_str() {
                    "A" => GREEN,
                    "D" | "!" => 0xffb3ae,
                    _ => ORANGE,
                };
                list = list.child(
                    row()
                        .px_1()
                        .child(
                            row()
                                .id(("git-patch", index))
                                .flex_1()
                                .min_w_0()
                                .min_h(px(42.))
                                .px_2()
                                .gap_2()
                                .rounded_md()
                                .active(|style| style.bg(rgb(SELECT)))
                                .child(div().text_color(rgb(tint)).child(file.kind.clone()))
                                .child(label(file.path.clone()))
                                .on_click(cx.listener(move |workspace, _, _, cx| {
                                    workspace.run_git(
                                        GitCommand::Diff {
                                            path: path.clone(),
                                            staged,
                                        },
                                        cx,
                                    )
                                })),
                        )
                        .when(file.kind != "!", |r| {
                            r.child(button(
                                cx,
                                ("git-index", index),
                                if staged {
                                    "square_minus"
                                } else {
                                    "square_plus"
                                },
                                "",
                                BLUE,
                                move |workspace, _, cx| workspace.run_git(action.clone(), cx),
                            ))
                        }),
                );
            }
        }
        if report.files.iter().any(|file| file.staged) {
            panel = panel.child(
                row()
                    .px_2()
                    .flex_none()
                    .gap_1()
                    .child(
                        label(report.author.clone())
                            .text_color(rgb(MUTED))
                            .text_size(px(11.)),
                    )
                    .child(button(
                        cx,
                        "git-commit",
                        "git_commit",
                        "Commit…",
                        GREEN,
                        |this, window, cx| this.present(Form::Commit, window, cx),
                    )),
            );
        }
        if !report.branches.is_empty() {
            list = list
                .child(note("Branches locales", BLUE))
                .child(note(report.branches.join(" · "), TEXT));
        }
        if !report.history.is_empty() {
            list = list.child(note("Historique", BLUE));
            for message in &report.history {
                list = list.child(note(message.clone(), TEXT));
            }
        }
        panel.child(list)
    }

    pub(super) fn agent_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        let header = header
            .child(icon("zed_agent", BLUE))
            .child(label("Agent"))
            .child(button(
                cx,
                "agent-new",
                "plus",
                "Nouveau",
                BLUE,
                |this, _, cx| {
                    if let Some(tab) = this.tabs.get_mut(this.active) {
                        tab.thread = Default::default();
                    }
                    cx.notify();
                },
            ));
        let panel = panel.child(header);
        let mut list = div()
            .id("agent-thread")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        let mut panel = panel;
        if let Some(tab) = self.tabs.get(self.active) {
            let thread = &tab.thread;
            list = list.child(note(tab.path.clone(), MUTED));
            if let Some(change) = &thread.proposal {
                panel = panel.child(
                    row()
                        .flex_none()
                        .justify_around()
                        .child(button(
                            cx,
                            "agent-reject",
                            "close",
                            "Refuser",
                            MUTED,
                            |this, _, cx| {
                                if let Some(tab) = this.tabs.get_mut(this.active) {
                                    tab.thread.proposal = None;
                                    if let Some((_, answer)) = tab.thread.messages.back_mut() {
                                        *answer = "Modification refusée".to_owned();
                                    }
                                }
                                cx.notify();
                            },
                        ))
                        .child(button(
                            cx,
                            "agent-apply",
                            "check",
                            "Appliquer",
                            GREEN,
                            |this, window, cx| {
                                if let Err(error) = this.apply_proposal(window, cx) {
                                    this.message(error.to_string(), true, cx);
                                }
                            },
                        )),
                );
                list = list.child(changes(&change.diff));
            } else if thread.pending.is_some() {
                panel = panel.child(note("Réponse en cours…", BLUE));
            } else {
                panel = panel.child(
                    row()
                        .flex_none()
                        .justify_around()
                        .child(button(
                            cx,
                            "agent-ask",
                            "send",
                            "Question",
                            BLUE,
                            |this, window, cx| this.present(Form::Prompt(false), window, cx),
                        ))
                        .child(button(
                            cx,
                            "agent-edit",
                            "pencil",
                            "Modifier",
                            GREEN,
                            |this, window, cx| this.present(Form::Prompt(true), window, cx),
                        )),
                );
            }
            if !thread.error.is_empty() {
                list = list.child(note(thread.error.clone(), ORANGE));
            }
            if thread.messages.is_empty() {
                let intro = "Posez une question ou demandez un changement. Relisez le diff avant de l’appliquer au brouillon.";
                let privacy = "Le serveur reçoit le contenu du fichier actif et les derniers échanges à chaque envoi.";
                list = list.child(note(intro, TEXT)).child(note(privacy, MUTED));
            }
            for (prompt, answer) in thread.messages.iter().rev() {
                list = list
                    .child(note(prompt.clone(), BLUE))
                    .child(note(answer.clone(), TEXT));
            }
        } else {
            list = list.child(note("Ouvrez un fichier pour commencer.", MUTED));
        }
        if self.settings.endpoint() == agent::LOCAL_ENDPOINT {
            list = list.child(note(
                "Simulateur · Lancez ./agent-local.sh sur le Mac.",
                MUTED,
            ));
        }
        list = list
            .child(note("Serveur compatible OpenAI", MUTED))
            .child(
                row()
                    .pl_2()
                    .child(label(self.settings.endpoint().to_owned()))
                    .child(button(
                        cx,
                        "agent-server",
                        "settings",
                        "Serveur",
                        BLUE,
                        |this, window, cx| this.present(Form::Provider, window, cx),
                    )),
            )
            .child(
                row()
                    .pl_2()
                    .child(label(self.settings.model().to_owned()))
                    .child(button(
                        cx,
                        "agent-model",
                        "pencil",
                        "Modèle",
                        BLUE,
                        |this, window, cx| this.present(Form::Model, window, cx),
                    )),
            );
        panel.child(list)
    }
}
