use super::*;
use std::path::Path;
use std::sync::LazyLock;

fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px_3()
        .py_1()
        .text_size(px(13.))
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text.into())
}

fn destination(line: &str, root: &str, cwd: &str) -> Option<(String, finder::Position)> {
    static LOCATION: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(?:-->\s+)?(.+?):([0-9]+)(?::([0-9]+))?(?:[:\s]|$)").unwrap()
    });
    if root.is_empty() || cwd.is_empty() {
        return None;
    }
    let parts = LOCATION.captures(line.trim())?;
    let path = Path::new(cwd).join(&parts[1]);
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    if relative.is_empty() || storage::validate(relative).is_err() {
        return None;
    }
    let row = parts[2].parse().ok()?;
    let col = parts.get(3).map_or(Some(1), |n| n.as_str().parse().ok())?;
    if row == 0 || col == 0 {
        return None;
    }
    Some((relative.to_owned(), finder::Position::Cursor(row, col)))
}

impl Workspace {
    pub(super) fn jump_task(
        &mut self,
        path: String,
        position: finder::Position,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        if let Some(i) = self.tabs.iter().position(|tab| tab.path == path) {
            if self.active == i {
                self.record_location(cx);
            }
            self.activate(i, window, cx);
            self.jump(position, window, cx);
        } else if let Some(project) = self.project.clone() {
            self.start(
                project,
                path,
                Operation::Read,
                Some(Completion::Jump(position)),
                window,
                cx,
            );
        }
    }

    pub(super) fn task_panel(&self, panel: gpui::Div, mut header: gpui::Div, cx: &Cx) -> gpui::Div {
        let jobs = &self.jobs;
        header = header
            .child(icon("play_outlined", BLUE))
            .child(label("Tâches"));
        if jobs.id.is_some() {
            if jobs.stop.is_some() && !jobs.loading {
                header = header.child(button(
                    cx,
                    "stop-task",
                    "stop",
                    "Arrêter",
                    ORANGE,
                    |w, _, cx| {
                        if let Some(tx) = w.jobs.stop.take() {
                            let _ = tx.send(());
                        }
                        w.jobs.message = "Arrêt demandé…".into();
                        cx.notify();
                    },
                ));
            }
        } else {
            if jobs.last.is_some() && jobs.selected.is_none() {
                header = header.child(button(
                    cx,
                    "rerun-task",
                    "rerun",
                    "Relancer",
                    BLUE,
                    |w, window, cx| w.rerun_job(&zed_actions::Rerun::default(), window, cx),
                ));
            }
            header = header.child(button(
                cx,
                "reload-tasks",
                "refresh_title",
                "",
                TEXT,
                |w, window, cx| w.open_jobs(&zed_actions::Spawn::modal(), window, cx),
            ));
        }
        let mut body = div()
            .id("task-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        if let Some(choice) = &jobs.selected {
            body = body
                .child(note(choice.label.clone(), TEXT))
                .child(
                    note(choice.command.clone(), BLUE)
                        .font_family(".ZedMono")
                        .bg(rgb(LINE)),
                )
                .child(note(
                    if choice.directory == jobs.root || choice.directory == "/" {
                        "Dossier du projet".to_owned()
                    } else {
                        choice.directory.clone()
                    },
                    MUTED,
                ));
            if let Some(reason) = &choice.disabled {
                body = body.child(note(reason.clone(), ORANGE));
            } else {
                body = body.child(note(
                    "Confirmez la commande dans le terminal du Mac. La tâche utilisera les fichiers enregistrés.",
                    MUTED,
                ));
                if self.job_needs_save(choice, cx) {
                    body = body.child(note(
                        if choice.save == task::SaveStrategy::All {
                            "Tous les fichiers modifiés seront enregistrés."
                        } else {
                            "Le fichier actif sera enregistré."
                        },
                        ORANGE,
                    ));
                } else if self.tabs.iter().any(|t| t.dirty) {
                    body = body.child(note("Modifications non enregistrées", ORANGE));
                }
            }
            body = body.child(
                {
                    let controls = row();
                    #[cfg(target_env = "sim")]
                    let controls = workspace_smoke::task_smoke::mark(controls, false);
                    controls
                }
                .px_1()
                .justify_between()
                .child(button(
                    cx,
                    "cancel-task",
                    "",
                    "Annuler",
                    TEXT,
                    |w, _, cx| {
                        w.jobs.selected = None;
                        cx.notify();
                    },
                ))
                .when(choice.disabled.is_none(), |d| {
                    d.child(button(
                        cx,
                        "confirm-task",
                        "play_filled",
                        if self.job_needs_save(choice, cx) {
                            "Enregistrer et lancer"
                        } else {
                            "Exécuter"
                        },
                        GREEN,
                        |w, window, cx| w.confirm_job(window, cx),
                    ))
                }),
            );
        } else {
            for (index, choice) in jobs.choices.iter().enumerate() {
                let color = if choice.disabled.is_some() {
                    MUTED
                } else {
                    BLUE
                };
                let item = div()
                    .id(("task", index))
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .hover(|d| d.bg(rgb(SELECT)))
                    .active(|d| d.bg(rgb(SELECT)))
                    .child(
                        row()
                            .px_3()
                            .gap_2()
                            .min_h(px(30.))
                            .child(icon("play_outlined", color))
                            .child(label(choice.label.clone())),
                    )
                    .child(note(
                        choice
                            .disabled
                            .as_ref()
                            .unwrap_or(&choice.command)
                            .chars()
                            .take(240)
                            .collect::<String>(),
                        color,
                    ))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.jobs.selected = w.jobs.choices.get(index).cloned();
                        cx.notify();
                    }));
                body = body.child(item);
            }
            if let Some(last) = &jobs.last {
                body = body.child(
                    row()
                        .pl_3()
                        .min_h(px(42.))
                        .child(label(last.label.clone()))
                        .when(!jobs.text.is_empty(), |d| {
                            d.child(button(cx, "copy-log", "copy", "", TEXT, |w, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    w.jobs.text.clone(),
                                ));
                            }))
                        }),
                );
            }
            if !jobs.text.is_empty() {
                let mut output = div().bg(rgb(LINE)).py_1().font_family(".ZedMono");
                let lines = jobs.text.lines().rev().take(161).collect::<Vec<_>>();
                if lines.len() > 160 {
                    output =
                        output.child(note("160 dernières lignes · Copier pour tout lire", MUTED));
                }
                for (i, line) in lines.into_iter().take(160).rev().enumerate() {
                    let truncated = line.chars().nth(1024).is_some();
                    let mut line = line.chars().take(1024).collect::<String>();
                    if truncated {
                        line.push('…');
                    }
                    if let Some((path, pos)) = destination(&line, &jobs.root, &jobs.directory) {
                        let jump = note(line, BLUE)
                            .id(("task-location", i))
                            .min_h(px(44.))
                            .hover(|d| d.bg(rgb(SELECT)))
                            .on_click(cx.listener(move |w, _, window, cx| {
                                w.jump_task(path.clone(), pos, window, cx)
                            }));
                        let wrapper = div().child(jump);
                        #[cfg(target_env = "sim")]
                        let wrapper = workspace_smoke::task_smoke::mark(wrapper, true);
                        output = output.child(wrapper);
                    } else {
                        output = output.child(note(line, TEXT));
                    }
                }
                body = body.child(output);
            }
        }
        let tint = if jobs.failed {
            ORANGE
        } else if jobs.id.is_some() {
            BLUE
        } else {
            MUTED
        };
        panel
            .child(header)
            .child(note(jobs.message.clone(), tint).bg(rgb(TITLE)))
            .child(body)
    }
}
