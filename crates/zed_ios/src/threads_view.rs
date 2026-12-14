use super::*;
use crate::thread_store::PAGE;

fn command(
    cx: &Cx,
    key: &'static str,
    glyph: &'static str,
    title: &'static str,
    tint: u32,
) -> gpui::Stateful<gpui::Div> {
    button(cx, key, glyph, title, tint, move |w, window, cx| {
        w.thread_command(key, window, cx)
    })
    .h(px(44.))
}

impl Workspace {
    pub(super) fn threads_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        library: &thread_history::Library,
        cx: &Cx,
    ) -> gpui::Div {
        let header = header
            .pl_1()
            .child(command(cx, "thread-history", "arrow_left", "", BLUE))
            .child(label("Conversations"))
            .child(command(cx, "thread-filter", "magnifying_glass", "", BLUE));
        let filter = &library.filter;
        let mut tabs = row().flex_none().px_1().gap_1();
        for (archived, title) in [(false, "Récentes"), (true, "Archives")] {
            let active = filter.archived == archived;
            tabs = tabs.child(
                button(
                    cx,
                    if archived { "archived" } else { "recent" },
                    "",
                    title,
                    if active { BLUE } else { MUTED },
                    move |w, _, cx| {
                        let mut filter = w.current_filter();
                        filter.archived = archived;
                        filter.page = 0;
                        w.browse_threads(filter, cx);
                    },
                )
                .h(px(44.))
                .when(active, |b| b.bg(rgb(SELECT))),
            );
        }
        let mut panel = panel.child(header).child(tabs);
        if !filter.query.is_empty() {
            panel = panel.child(
                row()
                    .pl_3()
                    .flex_none()
                    .child(label(filter.query.clone()))
                    .child(button(
                        cx,
                        "clear-thread-query",
                        "close",
                        "",
                        MUTED,
                        |w, _, cx| {
                            let mut filter = w.current_filter();
                            filter.query.clear();
                            filter.page = 0;
                            w.browse_threads(filter, cx);
                        },
                    )),
            );
        }
        let mut list = div()
            .id("agent-history-items")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if library.loading {
            list = list.child(note("Chargement…", MUTED));
        } else if !library.error.is_empty() {
            list = list
                .child(note(library.error.clone(), ORANGE))
                .child(button(
                    cx,
                    "reload-history",
                    "refresh_title",
                    "Actualiser",
                    BLUE,
                    |w, _, cx| w.browse_threads(w.current_filter(), cx),
                ));
        } else if library.rows.is_empty() {
            list = list.child(note(
                if !filter.query.is_empty() {
                    "Aucun résultat."
                } else if filter.archived {
                    "Aucune conversation archivée."
                } else {
                    "Aucune conversation enregistrée pour ce projet, ce serveur et ce modèle."
                },
                MUTED,
            ));
        }
        for (index, entry) in library.rows.iter().take(PAGE).enumerate() {
            let id = entry.id.clone();
            let selected = self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.thread.record.id == id);
            let date = chrono::DateTime::from_timestamp_millis(entry.updated)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%d/%m · %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let line = row()
                .id(("thread-item", index))
                .px_3()
                .gap_2()
                .min_h(px(64.))
                .py_2()
                .border_b_1()
                .border_color(rgb(LINE))
                .when(selected, |r| r.bg(rgb(SELECT)))
                .active(|r| r.bg(rgb(SELECT)))
                .child(icon(
                    if entry.review {
                        "file_diff"
                    } else if filter.archived {
                        "archive"
                    } else {
                        "thread"
                    },
                    if selected { BLUE } else { MUTED },
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(entry.title.clone()))
                        .when(entry.review, |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(BLUE))
                                    .child("Revue de côté"),
                            )
                        })
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(format!(
                                    "{} {} · {date} · {}",
                                    entry.count,
                                    if entry.count == 1 {
                                        "échange"
                                    } else {
                                        "échanges"
                                    },
                                    entry.path
                                )),
                        ),
                )
                .child(icon("chevron_right", MUTED))
                .on_click(cx.listener(move |w, _, _, cx| w.resume_thread(id.clone(), cx)));
            let wrapper = div().child(line);
            #[cfg(target_env = "sim")]
            let wrapper = workspace_smoke::locate_thread(wrapper, index);
            list = list.child(wrapper);
        }
        panel = panel.child(list);
        if filter.page != 0 || library.rows.len() > PAGE {
            let page = filter.page;
            panel = panel.child(
                row()
                    .flex_none()
                    .justify_around()
                    .when(page != 0, |r| {
                        r.child(button(
                            cx,
                            "agent-prev",
                            "chevron_left",
                            "",
                            BLUE,
                            move |w, _, cx| {
                                let mut filter = w.current_filter();
                                filter.page = page - 1;
                                w.browse_threads(filter, cx);
                            },
                        ))
                    })
                    .child(format!("Page {}", page + 1))
                    .when(library.rows.len() > PAGE, |r| {
                        r.child(button(
                            cx,
                            "agent-next",
                            "chevron_right",
                            "",
                            BLUE,
                            move |w, _, cx| {
                                let mut filter = w.current_filter();
                                filter.page = page + 1;
                                w.browse_threads(filter, cx);
                            },
                        ))
                    }),
            );
        }
        panel.child(note(
            format!("Sur cet iPhone · {}", self.settings.model()),
            MUTED,
        ))
    }

    pub(super) fn thread_header(&self, header: gpui::Div, cx: &Cx) -> gpui::Div {
        let Some(tab) = self.tabs.get(self.active) else {
            return header.child(label("Agent"));
        };
        let t = &tab.thread;
        let title = if t.record.title.is_empty() {
            "Agent".to_owned()
        } else {
            t.record.title.clone()
        };
        let mut header = header
            .gap_0()
            .child(icon("zed_agent", BLUE))
            .child(label(title).ml_2());
        if t.can_read() {
            header = header.child(thread_search::control(
                cx,
                "agent::ToggleSearch",
                "magnifying_glass",
                false,
            ));
        }
        if t.proposal.is_none() && t.pending.is_none() && t.queue.first().is_none() {
            if t.writing != 0 {
                header = header.child(
                    label("Enregistrement…")
                        .text_size(px(11.))
                        .text_color(rgb(MUTED)),
                );
            } else if !t.failed {
                let history = div().child(command(cx, "thread-history", "clock", "", BLUE));
                #[cfg(target_env = "sim")]
                let history = workspace_smoke::locate_history(history);
                let new_menu =
                    div()
                        .flex_none()
                        .child(command(cx, "thread-new-menu", "plus", "", BLUE));
                #[cfg(target_env = "sim")]
                let new_menu =
                    workspace_smoke::agent_diagnostics_smoke::locate("new-menu", new_menu);
                header = header.child(history).child(new_menu).child(
                    button(
                        cx,
                        "thread-options",
                        "ellipsis",
                        "",
                        if t.menu == Some(agent::ThreadMenu::Options) {
                            BLUE
                        } else {
                            TEXT
                        },
                        |w, win, cx| w.toggle_thread_options(win, cx),
                    )
                    .h(px(44.)),
                );
            }
        }
        header
    }

    pub(super) fn thread_options(
        &self,
        panel: gpui::Div,
        thread: &agent::Thread,
        cx: &Cx,
    ) -> gpui::Div {
        if thread.menu == Some(agent::ThreadMenu::Thinking) {
            return self.thinking_panel(panel, thread, cx);
        }
        let mut list = div()
            .id("agent-options")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2();
        if thread.menu == Some(agent::ThreadMenu::New) {
            let mut list = list.child(command(cx, "thread-new", "plus", "Nouveau fil", BLUE));
            if thread.can_continue() {
                let next = div().child(command(
                    cx,
                    "thread-summary",
                    "thread",
                    "Continuer avec un résumé",
                    TEXT,
                ));
                #[cfg(target_env = "sim")]
                let next =
                    workspace_smoke::agent_diagnostics_smoke::locate("continue-thread", next);
                list = list.child(next);
            }
            return panel.child(list.child(command(cx,"thread-private","thread","Fil temporaire",TEXT))
                .child(note("Un fil temporaire reste en mémoire tant que l’onglet et le fil restent ouverts. Le serveur du modèle peut conserver les messages reçus.",MUTED)));
        }
        if !thread.record.archived {
            let item = div().child(
                button(
                    cx,
                    "thinking-open",
                    "settings",
                    "Raisonnement…",
                    BLUE,
                    |w, win, cx| w.change_thinking(agent_thinking::Change::Menu, win, cx),
                )
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let item = workspace_smoke::agent_diagnostics_smoke::locate("thinking-open", item);
            list = list.child(item);
        }
        if !thread.private {
            list = list.child(command(
                cx,
                "thread-import",
                "download",
                "Importer un fil Zed…",
                BLUE,
            ));
        }
        if !thread.record.turns.is_empty() {
            if !thread.private {
                list = list
                    .child(command(cx, "thread-name", "pencil", "Renommer", TEXT))
                    .child(command(
                        cx,
                        "thread-archive",
                        "archive",
                        if thread.record.archived {
                            "Restaurer"
                        } else {
                            "Archiver"
                        },
                        TEXT,
                    ));
            }
            if !thread.record.saved_tools.is_empty() || !thread.activity.is_empty() {
                list = list.child(
                    button(
                        cx,
                        "thread-tools",
                        "bookmark",
                        "Résultats des outils",
                        BLUE,
                        |w, win, cx| w.output_command("results", win, cx),
                    )
                    .h(px(44.)),
                );
            }
            let markdown = div().child(command(
                cx,
                "thread-markdown",
                "file_markdown",
                "Ouvrir en Markdown",
                BLUE,
            ));
            #[cfg(target_env = "sim")]
            let markdown = workspace_smoke::thread_markdown_smoke::locate(markdown);
            list = list.child(markdown);
            list = list
                .child(command(
                    cx,
                    "thread-copy",
                    "copy",
                    "Copier le fil pour Zed",
                    BLUE,
                ))
                .child(command(cx, "thread-json", "copy", "Copier en JSON", TEXT));
            if !thread.private {
                list = list.child(command(
                    cx,
                    "thread-delete",
                    "trash",
                    "Supprimer…",
                    0xffb3ae,
                ));
            }
        }
        if !thread.record.archived {
            list = list.child(
                button(
                    cx,
                    "manage-agent-profiles",
                    "settings",
                    "Profils de l’agent…",
                    BLUE,
                    |w, win, cx| w.profile_op(agent_profiles::Op::Open, win, cx),
                )
                .h(px(44.)),
            );
        }
        panel.child(list)
    }
}
