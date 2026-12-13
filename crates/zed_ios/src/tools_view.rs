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
    let mut body = div()
        .py_1()
        .bg(rgb(LINE))
        .font_family(".ZedMono")
        .text_size(px(12.));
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
        let header = if let Some(report) = self
            .git_report
            .as_ref()
            .filter(|report| report.diff.is_some())
        {
            let title = match &report.review {
                Some(review) if review.staged => "Index",
                Some(_) => "Modifications",
                None => "Diff",
            };
            header
                .pl_1()
                .child(
                    button(cx, "git-back", "arrow_left", "Git", BLUE, |this, _, cx| {
                        if !this.busy
                            && let Some(report) = &mut this.git_report
                        {
                            report.diff = None;
                            report.review = None;
                        }
                        cx.notify();
                    })
                    .h(px(44.)),
                )
                .child(label(title))
        } else {
            header.child(icon("git_branch", BLUE)).child(label("Git"))
        };
        let header = header.child(button(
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
            let mut body = div().id("git-diff").flex_1().min_h_0().overflow_y_scroll();
            if let Some(review) = &report.review {
                let staged = review.staged;
                let dirty = !staged
                    && self
                        .tabs
                        .iter()
                        .any(|tab| tab.path == review.path && tab.dirty);
                let count = review.blocks.len();
                panel = panel.child(note(review.path.clone(), TEXT));
                if dirty {
                    panel = panel.child(note("Enregistrez avant d’indexer les blocs.", ORANGE));
                }
                for (index, block) in review.blocks.iter().enumerate() {
                    let command = GitCommand::Hunk {
                        path: review.path.clone(),
                        staged,
                        token: block.token.clone(),
                    };
                    let controls = row()
                        .px_2()
                        .min_h(px(48.))
                        .gap_1()
                        .child(label(format!("Bloc {}/{count}", index + 1)))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(GREEN))
                                .child(format!("+{}", block.added)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(0xffb3ae))
                                .child(format!("−{}", block.removed)),
                        )
                        .when(!dirty, |line| {
                            line.child(
                                button(
                                    cx,
                                    ("git-block", index),
                                    if staged {
                                        "square_minus"
                                    } else {
                                        "square_plus"
                                    },
                                    if staged { "Retirer" } else { "Indexer" },
                                    if self.busy { MUTED } else { BLUE },
                                    move |workspace, _, cx| workspace.run_git(command.clone(), cx),
                                )
                                .h(px(44.)),
                            )
                        });
                    #[cfg(target_env = "sim")]
                    let controls = if self.touch_test && !dirty && !self.busy && index == 0 {
                        workspace_smoke::locate_block(controls, staged)
                    } else {
                        controls
                    };
                    body = body.child(controls).child(changes(&block.text));
                }
            } else {
                body = body
                    .child(note(
                        "Aperçu seul · Indexation par fichier depuis la liste.",
                        MUTED,
                    ))
                    .child(changes(diff));
            }
            return panel.child(body);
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
            if let Some(change) = &thread.proposal {
                return self.agent_review_panel(
                    panel,
                    change,
                    thread.messages.back().map(|(prompt, _)| prompt),
                    cx,
                );
            } else if thread.pending.is_some() {
                panel = panel.child(note("Réponse en cours…", BLUE));
            } else {
                let owner = tab.editor.entity_id();
                list = list.child(note(tab.path.clone(), BLUE));
                if self.tabs.len() > 1 {
                    list = list.child(
                        row().px_1().child(
                            button(
                                cx,
                                "agent-attach",
                                "paperclip",
                                if thread.picking {
                                    "Terminé"
                                } else {
                                    "Joindre des fichiers"
                                },
                                BLUE,
                                move |this, _, cx| {
                                    if let Some(tab) = this
                                        .tabs
                                        .get_mut(this.active)
                                        .filter(|t| t.editor.entity_id() == owner)
                                    {
                                        tab.thread.picking = !tab.thread.picking;
                                        cx.notify();
                                    }
                                },
                            )
                            .h(px(44.)),
                        ),
                    );
                    for (index, other) in self.tabs.iter().enumerate() {
                        let target = other.editor.entity_id();
                        if target == owner {
                            continue;
                        }
                        let picked = thread.attachments.contains(&target);
                        if !thread.picking && !picked {
                            continue;
                        }
                        list = list.child(
                            row()
                                .id(("agent-file", index))
                                .px_3()
                                .min_h(px(44.))
                                .gap_2()
                                .child(icon(
                                    if picked { "check" } else { "circle" },
                                    if picked { GREEN } else { MUTED },
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .whitespace_normal()
                                        .child(other.path.clone()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_attachment(owner, target, cx)
                                })),
                        );
                    }
                }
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
            if thread.messages.is_empty() && thread.proposal.is_none() {
                let intro = "Posez une question ou demandez un changement. Relisez le diff avant de l’appliquer au brouillon.";
                let privacy = "Le serveur reçoit le fichier actif, les fichiers cochés et les derniers échanges. Les pièces jointes valent pour un seul envoi.";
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

    fn agent_review_panel(
        &self,
        mut panel: gpui::Div,
        change: &agent::Proposal,
        prompt: Option<&String>,
        cx: &Cx,
    ) -> gpui::Div {
        let mut list = div()
            .id("agent-review")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        let id = change.id;
        let (selected, total) = change.review.counts();
        let controls = row()
            .flex_none()
            .justify_around()
            .child(
                button(
                    cx,
                    "agent-reject",
                    "close",
                    "Refuser",
                    MUTED,
                    move |this, _, cx| {
                        if let Some(tab) = this.tabs.get_mut(this.active)
                            && tab.thread.proposal.as_ref().is_some_and(|p| p.id == id)
                        {
                            tab.thread.proposal = None;
                            if let Some((_, answer)) = tab.thread.messages.back_mut() {
                                *answer = "Modification refusée".to_owned();
                            }
                            cx.notify();
                        }
                    },
                )
                .h(px(44.)),
            )
            .child(
                button(
                    cx,
                    "agent-apply",
                    "check",
                    "Appliquer",
                    if selected > 0 { GREEN } else { MUTED },
                    move |this, window, cx| {
                        if let Err(error) = this.apply_proposal(id, window, cx) {
                            this.message(error.to_string(), true, cx);
                        }
                    },
                )
                .h(px(44.)),
            );
        #[cfg(target_env = "sim")]
        let controls = if self.touch_test {
            workspace_smoke::locate_agent(controls, true)
        } else {
            controls
        };
        panel = panel.child(controls);
        if total > 1 {
            let all = selected == total;
            panel = panel.child(
                row()
                    .flex_none()
                    .px_3()
                    .child(label(format!("{selected}/{total} blocs")))
                    .child(
                        button(
                            cx,
                            "agent-select",
                            "",
                            if all { "Tout retirer" } else { "Tout choisir" },
                            BLUE,
                            move |this, _, cx| this.update_review(id, |r| r.select_all(!all), cx),
                        )
                        .h(px(44.)),
                    ),
            );
        }
        if let Some(prompt) = prompt {
            list = list.child(note(prompt.clone(), MUTED));
        }
        let mut index = 0;
        for (file_index, file) in change.review.files.iter().enumerate() {
            let combined = total > 1 && file.blocks.len() == 1;
            if !combined {
                list = list.child(note(file.input.path.clone(), BLUE));
            }
            for (block_index, block) in file.blocks.iter().enumerate() {
                if total > 1 {
                    let toggle =
                        row()
                            .id(("agent-block", index))
                            .px_3()
                            .min_h(px(44.))
                            .w_full()
                            .gap_2()
                            .child(icon(
                                if block.selected { "check" } else { "circle" },
                                if block.selected { GREEN } else { MUTED },
                            ))
                            .child(div().min_w_0().flex_1().whitespace_normal().child(
                                if combined {
                                    file.input.path.clone()
                                } else {
                                    format!("Bloc {}", block_index + 1)
                                },
                            ))
                            .child(if block.selected { "Retenu" } else { "Ignoré" })
                            .text_color(rgb(if block.selected { TEXT } else { MUTED }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_review(id, |r| r.toggle(file_index, block_index), cx)
                            }));
                    let controls = row().child(toggle);
                    #[cfg(target_env = "sim")]
                    let controls = if self.touch_test && index == 0 {
                        workspace_smoke::locate_agent(controls, false)
                    } else {
                        controls
                    };
                    list = list.child(controls);
                    index += 1usize;
                }
                list = list.child(changes(&block.diff));
            }
        }
        panel.child(list)
    }
}
