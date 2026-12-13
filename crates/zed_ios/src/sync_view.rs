use super::*;
impl Workspace {
    pub(in crate::ios) fn open_remotes(
        &mut self,
        mode: SyncMode,
        create: bool,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || !self.git_supported() || self.form.is_some() {
            return;
        }
        self.reveal_git(window, cx);
        if !create {
            self.run_git(GitCommand::Remotes(mode), cx);
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        self.busy = true;
        let job = cx.background_spawn(async move {
            storage::git(
                &project,
                source_control::Request {
                    command: GitCommand::Remotes(mode),
                    revision: String::new(),
                },
            )
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |w, window, cx| {
                w.busy = false;
                match result {
                    Ok(report) => {
                        w.git_report = Some(report);
                        w.present(Form::RemoteName, window, cx);
                    }
                    Err(error) => w.message(error.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn sync_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        sync: &source_control::sync::Panel,
        report: &source_control::Report,
        cx: &Cx,
    ) -> gpui::Div {
        let mode = sync.mode;
        let header = header
            .pl_1()
            .child(
                button(cx, "back-git", "arrow_left", "", BLUE, |w, _, cx| {
                    if !w.busy
                        && let Some(r) = &mut w.git_report
                    {
                        r.sync = None;
                        cx.notify()
                    }
                })
                .h(px(44.)),
            )
            .child(label("Distants Git"))
            .child(
                button(
                    cx,
                    "sync-refresh",
                    "refresh_title",
                    "",
                    MUTED,
                    move |w, _, cx| w.run_git(GitCommand::Remotes(mode), cx),
                )
                .h(px(44.)),
            )
            .child(
                button(cx, "add-remote", "plus", "", BLUE, |w, window, cx| {
                    w.present(Form::RemoteName, window, cx)
                })
                .h(px(44.)),
            );
        let mut list = div().id("remotes").flex_1().min_h_0().overflow_y_scroll();
        if !sync.notice.is_empty() {
            list = list.child(note(sync.notice.clone(), GREEN));
        }
        if sync.remotes.is_empty() {
            list = list.child(note("Ajoutez une URL HTTPS avec le bouton +.", MUTED));
        }
        for (i, d) in sync.remotes.iter().enumerate() {
            let counts = match (d.ahead, d.behind) {
                (Some(a), Some(b)) => format!("↑ {a}   ↓ {b}"),
                _ => "Suivi inconnu".to_owned(),
            };
            let mut item = div().border_b_1().border_color(rgb(LINE)).py_2().child(
                row()
                    .px_3()
                    .gap_1()
                    .child(icon("server", BLUE))
                    .child(label(d.name.clone()))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(counts),
                    ),
            );
            if let Some(url) = &d.url {
                item = item.child(note(url.clone(), MUTED)).child(note(
                    format!("{} → {}/{}", report.branch, d.name, d.target),
                    TEXT,
                ));
                let mut actions = row().px_1();
                for (j, (action, title)) in [
                    (SyncMode::Fetch, "Récupérer"),
                    (SyncMode::Pull, "Intégrer"),
                    (SyncMode::Push, "Publier"),
                ]
                .into_iter()
                .enumerate()
                {
                    if (mode != SyncMode::All && mode != action)
                        || (action != SyncMode::Fetch && sync.head.is_none())
                    {
                        continue;
                    }
                    let form = Form::GitTransfer(action, d.clone(), report.revision.clone());
                    let control = button(
                        cx,
                        ("git-network", i * 3 + j),
                        "",
                        title,
                        if action == SyncMode::Push {
                            ORANGE
                        } else {
                            BLUE
                        },
                        move |w, window, cx| w.present(form.clone(), window, cx),
                    )
                    .h(px(44.));
                    let wrapper = div().child(control);
                    #[cfg(target_env = "sim")]
                    let wrapper = workspace_smoke::locate_sync(wrapper, i, j);
                    actions = actions.child(wrapper);
                }
                item = item.child(actions);
            } else {
                item=item.child(note("Adresse masquée · utilisez une URL HTTPS commune à la lecture et à l’écriture, sans identifiants.",ORANGE));
            }
            list = list.child(item);
        }
        panel.child(header).child(list)
    }
}
