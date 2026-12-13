use super::*;

impl Workspace {
    pub(super) fn snippets_view(&self, sheet: &snippets::Sheet, cx: &Cx) -> gpui::Div {
        let mut page = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(LINE))
            .text_size(px(14.))
            .text_color(rgb(TEXT));
        let header = row().h(px(46.)).px_2().bg(rgb(TITLE)).flex_none().gap_1();
        let title = div().flex_1().min_w_0().truncate().text_color(rgb(BLUE));
        if let Some(draft) = &sheet.draft {
            page = page
                .child(
                    header
                        .child(button(
                            cx,
                            "cancel-edit",
                            "",
                            "Annuler",
                            TEXT,
                            |w, window, cx| w.finish_snippets(false, window, cx),
                        ))
                        .child(title.child(format!("{}.json", draft.scope)))
                        .child(button(
                            cx,
                            "apply-edit",
                            "",
                            "Enregistrer",
                            BLUE,
                            |w, window, cx| w.finish_snippets(true, window, cx),
                        )),
                )
                .child(
                    div()
                        .min_h_0()
                        .flex_1()
                        .overflow_hidden()
                        .capture_any_mouse_down(request_keyboard)
                        .child(draft.editor.clone()),
                );
        } else {
            page = page.child(
                header
                    .child(
                        title.child(
                            sheet
                                .pack
                                .as_ref()
                                .map(|(name, _)| name.clone())
                                .unwrap_or_else(|| "Extraits de code".to_string()),
                        ),
                    )
                    .child(button(
                        cx,
                        "close-snippets",
                        "",
                        "Fermer",
                        TEXT,
                        |w, window, cx| w.close_snippets(window, cx),
                    )),
            );
            let writable = !sheet.target.read(cx).read_only(cx);
            let query = sheet.filter.read(cx).text(cx);
            let searching = !query.trim().is_empty();
            if writable {
                page = page.child(
                    row()
                        .px_3()
                        .pt_2()
                        .flex_none()
                        .child(form_field(cx.theme()).child(sheet.filter.clone())),
                );
            }
            let mut list = div()
                .id("snippet-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&sheet.scroll)
                .p_3();
            let settings = |id: &'static str, label: String, global: bool| {
                row()
                    .id(id)
                    .h(px(46.))
                    .px_3()
                    .bg(rgb(TITLE))
                    .rounded_md()
                    .mb_1()
                    .child(icon("code", BLUE))
                    .child(div().ml_2().flex_1().truncate().child(label))
                    .child(icon("arrow_right", MUTED))
                    .on_click(
                        cx.listener(move |w, _, window, cx| w.edit_snippets(global, window, cx)),
                    )
            };
            let section = |label: &'static str| {
                div()
                    .py_2()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(label)
            };
            if !searching && sheet.pack.is_none() {
                list = list
                    .child(section("Configurer sur cet iPhone"))
                    .child(settings(
                        "edit-language",
                        format!("{}.json", sheet.scope),
                        false,
                    ))
                    .child(settings(
                        "edit-global",
                        "snippets.json · Tous les langages".to_owned(),
                        true,
                    ));
                if let Some(key) = self
                    .tabs
                    .get(self.active)
                    .and_then(|tab| snippets::project_scope(&tab.path))
                {
                    let active = self.snippets.active(key);
                    list = list.child(section("Projet · session en cours")).child(
                        row()
                            .id("project-snippets")
                            .h(px(46.))
                            .px_3()
                            .rounded_md()
                            .bg(rgb(TITLE))
                            .text_color(rgb(BLUE))
                            .child(if active {
                                format!("Désactiver {key}.json")
                            } else {
                                format!("Activer {key}.json")
                            })
                            .on_click(cx.listener(|w, _, _, cx| w.toggle_project_snippets(cx))),
                    );
                }
            }
            if writable {
                list = list.child(section("Insérer à la sélection"));
                if sheet.pack.is_some()
                    && let Some(tab) = self.tabs.get(self.active)
                {
                    list = list.child(
                        div()
                            .mb_2()
                            .truncate()
                            .text_color(rgb(BLUE))
                            .child(tab.path.clone()),
                    );
                }
                let entries = sheet.choices(&self.snippets, &query);
                if entries.is_empty() {
                    let message = if searching {
                        "Aucun extrait trouvé"
                    } else {
                        "Ajoutez un extrait dans un fichier ci-dessus. Tapez son préfixe dans le code ou choisissez-le ici."
                    };
                    list = list.child(div().text_color(rgb(MUTED)).child(message));
                }
                for (i, snippet) in entries.into_iter().enumerate() {
                    let item = div()
                        .id(("insert-template", i))
                        .px_3()
                        .py_2()
                        .mb_1()
                        .rounded_md()
                        .bg(rgb(PANEL))
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    div()
                                        .text_color(rgb(BLUE))
                                        .truncate()
                                        .child(snippet.prefix.join(" · ")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(snippet.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(MUTED))
                                .child(
                                    snippet
                                        .description
                                        .as_deref()
                                        .unwrap_or(&snippet.body)
                                        .lines()
                                        .next()
                                        .unwrap_or("")
                                        .to_string(),
                                ),
                        )
                        .on_click(cx.listener(move |w, _, window, cx| {
                            w.expand_snippet(&snippet, window, cx)
                        }));
                    let container = div().child(item);
                    #[cfg(target_env = "sim")]
                    let container =
                        if searching && i == 0 && std::env::var_os("ZED_IOS_SMOKE").is_some() {
                            workspace_smoke::locate_hit(container)
                        } else {
                            container
                        };
                    list = list.child(container);
                }
            }
            page = page.child(list);
        }
        if !sheet.error.is_empty() {
            page = page.child(
                div()
                    .id("snippet-error")
                    .max_h(px(64.))
                    .overflow_y_scroll()
                    .p_2()
                    .text_color(rgb(0xffb3ae))
                    .bg(rgb(PANEL))
                    .child(sheet.error.clone()),
            );
        }
        page
    }
}
