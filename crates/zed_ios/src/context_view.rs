use super::*;
use crate::agent_context::{Levels, Sources};
use diagnostic_context::Picker;
use theme::ActiveTheme;
use thread_mention::{Action as MentionAction, Page as MentionPage};

impl Sources {
    pub(super) fn summary(&self) -> String {
        let mut label = if let Some(source) = self.files.first() {
            let mut name = source.path.clone();
            if let Some(sel) = &source.selection {
                name.push_str(&format!(" · {}", sel.spans[0].lines()));
                if sel.spans.len() > 1 {
                    name.push_str(&format!(" + {} extraits", sel.spans.len() - 1))
                }
            }
            if self.files.len() > 1 {
                name.push_str(&format!(" + {} fichier(s)", self.files.len() - 1))
            }
            name
        } else {
            "Sans fichier".to_owned()
        };
        if let Some(snapshot) = &self.diagnostics {
            label = format!("{} · {label}", snapshot.label());
        }
        if let Some(patch) = &self.branch {
            label = if self.files.is_empty() && self.diagnostics.is_none() {
                patch.label()
            } else {
                format!("{} · {label}", patch.label())
            };
        }
        match self.directories.as_slice() {
            [] => {}
            [folder] => label = format!("{} · {label}", folder.label()),
            folders => label = format!("{} dossiers · {label}", folders.len()),
        }
        match self.symbols.as_slice() {
            [] => {}
            [symbol]
                if self.files.is_empty()
                    && self.diagnostics.is_none()
                    && self.directories.is_empty()
                    && self.branch.is_none() =>
            {
                label = symbol.label()
            }
            [symbol] => label = format!("{} · {label}", symbol.label()),
            symbols => label = format!("{} symboles · {label}", symbols.len()),
        }
        match self.threads.as_slice() {
            [] => {}
            [thread] => label = format!("Fil · {} · {label}", thread.title),
            threads => label = format!("{} fils · {label}", threads.len()),
        }
        label.push_str(if self.history {
            " · Historique inclus"
        } else {
            " · Sans historique"
        });
        label
    }
}

fn caption(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(color))
        .pb_2()
        .child(text.into())
}

impl Workspace {
    pub(super) fn context_view(&self, cx: &Cx) -> impl IntoElement {
        let session = self.composer.as_ref().unwrap();
        let sources = &session.sources;
        let mut header = row()
            .child(button(
                cx,
                "history",
                if sources.history { "check" } else { "" },
                if sources.history {
                    "Historique inclus"
                } else {
                    "Sans historique"
                },
                BLUE,
                |w, _, cx| {
                    if let Some(s) = w.composer.as_mut() {
                        s.sources.history = !s.sources.history;
                        cx.notify()
                    }
                },
            ))
            .child(div().flex_1());
        if !session.edit
            && (!sources.files.is_empty()
                || !sources.directories.is_empty()
                || !sources.symbols.is_empty()
                || sources.threads.len()
                    + usize::from(sources.diagnostics.is_some())
                    + usize::from(sources.branch.is_some())
                    > 1)
        {
            header = header.child(button(
                cx,
                "clear-files",
                "",
                "Tout retirer",
                TEXT,
                |w, _, cx| {
                    if let Some(s) = w.composer.as_mut() {
                        s.sources.files.clear();
                        s.sources.threads.clear();
                        s.sources.directories.clear();
                        s.sources.symbols.clear();
                        s.sources.diagnostics = None;
                        s.sources.branch = None;
                        cx.notify()
                    }
                },
            ));
        }
        #[cfg(target_env = "sim")]
        let header = workspace_smoke::context_smoke::locate(header);
        let mut list = div()
            .id("context-picker")
            .track_focus(&self.agent_focus)
            .key_context("DuoAgent")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .bg(rgb(PANEL));
        if let Some(picker) = &session.symbol {
            return self.symbol_context_view(picker, session.edit, cx);
        }
        if let Some(picker) = &session.directory {
            return self.directory_view(picker, cx);
        }
        if let Some(picker) = &session.mentions {
            let step = match picker.page {
                MentionPage::List(_) => 0,
                MentionPage::Source(_) => 1,
                MentionPage::Preview(_) => 2,
                _ => 3,
            };
            return div()
                .id(("thread-mention", step as usize))
                .track_focus(&self.agent_focus)
                .key_context("DuoAgent")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_3()
                .bg(rgb(PANEL))
                .child(self.mention_page(picker, cx));
        }
        if !matches!(session.diagnostic_picker, Picker::Idle) {
            return list.child(self.diagnostic_choices(&session.diagnostic_picker, cx));
        }
        list = list.child(header);
        let mut actions = row().child(control(cx, "@Fil", BLUE, |w, win, cx| {
            w.show_mentions(win, cx)
        }));
        if self.has_diagnostic_context() {
            actions = actions.child(control(cx, "@Diagnostics", BLUE, |w, win, cx| {
                w.load_diagnostic_context(win, cx)
            }));
        }
        if self.git_supported() && !session.edit && sources.branch.is_none() {
            actions = actions
                .flex_wrap()
                .child(control(cx, "@Diff", BLUE, |w, win, cx| {
                    w.load_branch_context(true, win, cx)
                }));
        }
        list = list.child(
            actions
                .flex_wrap()
                .child(control(cx, "@Dossier", BLUE, |w, win, cx| {
                    w.load_directory(false, win, cx)
                }))
                .child(control(cx, "@Symbole", BLUE, |w, win, cx| {
                    w.show_symbol_context(win, cx)
                })),
        );
        for (index, symbol) in sources.symbols.iter().enumerate() {
            let remove = div().child(button(
                cx,
                ("remove-symbol", index),
                "close",
                "",
                TEXT,
                move |w, _, cx| {
                    if let Some(session) = &mut w.composer
                        && index < session.sources.symbols.len()
                    {
                        session.sources.symbols.remove(index);
                        cx.notify();
                    }
                },
            ));
            #[cfg(target_env = "sim")]
            let remove = workspace_smoke::agent_diagnostics_smoke::locate("remove-symbol", remove);
            list = list.child(
                row()
                    .gap_1()
                    .child(label(symbol.label()).text_color(rgb(BLUE)))
                    .child(remove),
            );
        }
        for (index, folder) in sources.directories.iter().enumerate() {
            let path = folder.path.clone();
            let remove = div().child(button(
                cx,
                ("remove-directory", index),
                "close",
                "",
                TEXT,
                move |w, _, cx| {
                    if let Some(session) = &mut w.composer {
                        session.sources.directories.retain(|d| d.path != path);
                        cx.notify();
                    }
                },
            ));
            #[cfg(target_env = "sim")]
            let remove =
                workspace_smoke::agent_diagnostics_smoke::locate("remove-directory", remove);
            list = list.child(
                row()
                    .gap_1()
                    .child(icon("folder", BLUE))
                    .child(label(folder.label()))
                    .child(remove),
            );
        }
        if let Some(patch) = &sources.branch {
            list = list
                .child(
                    row()
                        .child(icon("git_branch", BLUE))
                        .gap_1()
                        .child(label(patch.label()))
                        .child(control(cx, "Retirer le diff", TEXT, |w, _, cx| {
                            if let Some(session) = w.composer.as_mut() {
                                session.sources.branch = None;
                                cx.notify();
                            }
                        })),
                )
                .child(caption(
                    "Fichiers suivis uniquement · hors brouillons",
                    MUTED,
                ))
                .child(
                    row()
                        .child(control(
                            cx,
                            if session.branch_collapsed {
                                "Afficher le diff"
                            } else {
                                "Replier le diff"
                            },
                            BLUE,
                            |w, _, cx| {
                                if let Some(session) = &mut w.composer {
                                    session.branch_collapsed = !session.branch_collapsed;
                                    cx.notify();
                                }
                            },
                        ))
                        .child(
                            label(format!("{} octets", patch.text.len()))
                                .text_size(px(12.))
                                .text_color(rgb(MUTED)),
                        ),
                )
                .when(!session.branch_collapsed, |list| {
                    list.child(tools_view::changes(&patch.text))
                });
        }
        if let Some(snapshot) = &sources.diagnostics {
            list = list.child(row().child(label(snapshot.label())).child(control(
                cx,
                "Retirer",
                TEXT,
                |w, _, cx| {
                    if let Some(session) = w.composer.as_mut() {
                        session.sources.diagnostics = None;
                        cx.notify()
                    }
                },
            )));
        }
        for (index, thread) in sources.threads.iter().enumerate() {
            let remove = div().flex_none().child(button(
                cx,
                ("thread-remove", index),
                "close",
                "Retirer",
                TEXT,
                move |w, _, cx| {
                    if let Some(session) = w.composer.as_mut()
                        && index < session.sources.threads.len()
                    {
                        session.sources.threads.remove(index);
                        cx.notify()
                    }
                },
            ));
            #[cfg(target_env = "sim")]
            let remove = workspace_smoke::agent_diagnostics_smoke::locate("remove-mention", remove);
            list = list.child(
                row()
                    .child(label(format!("Fil · {}", thread.title)))
                    .child(remove),
            );
        }
        list = list.child(caption(
            if session.edit {
                "Pour modifier le code, joignez les fichiers entiers."
            } else {
                "« Sélection » joint la ligne du curseur si aucun texte n’est sélectionné."
            },
            MUTED,
        ));
        if self
            .profile_policy(session.edit)
            .is_ok_and(|(_, a)| a.enabled())
        {
            list = list.child(caption(
                "Les outils du profil peuvent demander à lire d’autres fichiers.",
                MUTED,
            ));
        }
        for source in &sources.files {
            if self
                .tabs
                .iter()
                .any(|t| t.editor.entity_id().as_u64() == source.editor && t.path == source.path)
            {
                continue;
            }
            let id = source.editor;
            list = list.child(
                row()
                    .child(label(format!("{} · indisponible", source.path)))
                    .child(button(
                        cx,
                        ("missing", id as usize),
                        "close",
                        "Retirer",
                        BLUE,
                        move |w, _, cx| w.choose_source(id, None, cx),
                    )),
            );
        }
        for (i, t) in self.tabs.iter().enumerate() {
            let id = t.editor.entity_id().as_u64();
            let source = sources
                .files
                .iter()
                .find(|f| f.editor == id && f.path == t.path);
            let sel = source.and_then(|s| s.selection.as_ref());
            let full = source.is_some() && sel.is_none();
            let mut item =
                row().child(label(t.path.clone()).text_color(rgb(if source.is_some() {
                    BLUE
                } else {
                    TEXT
                })));
            if session.edit && self.active == i {
                item = item.child(caption("Requis", MUTED).pt_2());
            } else {
                item = item.child(button(
                    cx,
                    ("full", i),
                    if full { "check" } else { "" },
                    "Entier",
                    if full { BLUE } else { MUTED },
                    move |w, _, cx| w.choose_source(id, (!full).then_some(false), cx),
                ));
                if !session.edit {
                    item = item.child(button(
                        cx,
                        ("selection", i),
                        "",
                        if sel.is_some() {
                            "Actualiser"
                        } else {
                            "Sélection"
                        },
                        BLUE,
                        move |w, _, cx| w.choose_source(id, Some(true), cx),
                    ));
                    if sel.is_some() {
                        item = item.child(button(
                            cx,
                            ("detach", i),
                            "close",
                            "",
                            TEXT,
                            move |w, _, cx| w.choose_source(id, None, cx),
                        ))
                    }
                }
            }
            list = list.child(item.border_t_1().border_color(rgb(LINE)));
            if let Some(sel) = sel {
                let text = t.editor.read(cx).text(cx);
                match sel.resolve(&text) {
                    Ok(parts) => {
                        for (span, part) in parts {
                            list = list.child(
                                caption(format!("{}   {}", span.lines(), part), TEXT)
                                    .pl_2()
                                    .border_l_2()
                                    .border_color(rgb(BLUE)),
                            );
                        }
                    }
                    Err(_) => continue,
                }
            }
        }
        let size = match self.resolve_sources(self.active, session.edit, sources, cx) {
            Ok((docs, _)) => caption(
                format!(
                    "{} octets sur 32 Kio · {}",
                    docs.iter().map(|d| d.text.len()).sum::<usize>() + sources.extra_bytes(),
                    self.settings.model()
                ),
                MUTED,
            ),
            Err(e) => caption(e.to_string(), 0xff9990),
        };
        list = list
            .child(size.pt_2())
            .child(caption(self.settings.endpoint().to_owned(), MUTED));
        if let Some(snapshot) = &sources.diagnostics {
            list = list.child(caption(snapshot.text.clone(), TEXT));
        }
        for symbol in &sources.symbols {
            list = list.child(symbol_preview(symbol));
        }
        for directory in &sources.directories {
            if directory.files.is_some() {
                list = list.child(directory_preview(directory));
            }
        }
        for thread in &sources.threads {
            list = list.child(caption(thread.text.clone(), TEXT));
        }
        list
    }
}

fn control(
    cx: &Cx,
    title: &'static str,
    tint: u32,
    action: impl Fn(&mut Workspace, &mut Window, &mut Cx) + 'static,
) -> gpui::Div {
    let element = div()
        .flex_none()
        .child(button(cx, title, "", title, tint, action));
    #[cfg(target_env = "sim")]
    let element = workspace_smoke::agent_diagnostics_smoke::locate(title, element);
    element
}

impl Workspace {
    fn diagnostic_choices(&self, picker: &Picker, cx: &Cx) -> gpui::Div {
        let mut header = row()
            .child(control(cx, "Retour", TEXT, |w, _, cx| {
                if matches!(
                    w.composer.as_ref().map(|s| &s.diagnostic_picker),
                    Some(Picker::Choices {
                        preview: Some(_),
                        ..
                    })
                ) {
                    w.change_diagnostic_level(None, cx);
                } else if let Some(s) = w.composer.as_mut() {
                    s.diagnostic_picker = Picker::Idle;
                    cx.notify()
                }
            }))
            .child(div().flex_1());
        if !matches!(picker, Picker::Loading(_)) {
            header = header.child(control(cx, "Actualiser", BLUE, |w, win, cx| {
                w.load_diagnostic_context(win, cx)
            }));
        }
        if matches!(
            picker,
            Picker::Choices {
                preview: Some(_),
                ..
            }
        ) {
            header = header.child(control(cx, "Joindre", BLUE, |w, _, cx| {
                w.attach_diagnostics(cx)
            }));
        }
        let mut body = div().child(header);
        match picker {
            Picker::Idle => body,
            Picker::Loading(_) => body.child(caption("Analyse des diagnostics…", MUTED)),
            Picker::Error(e) => body.child(caption(e.clone(), 0xff9990)),
            Picker::Choices {
                set,
                preview,
                error,
            } => {
                if let Some(e) = error {
                    body = body.child(caption(e.clone(), 0xff9990));
                }
                if let Some(snapshot) = preview {
                    return body
                        .child(caption(
                            format!(
                                "{} · {} octets · {}",
                                snapshot.label(),
                                snapshot.text.len(),
                                self.settings.model()
                            ),
                            BLUE,
                        ))
                        .child(caption(self.settings.endpoint().to_owned(), MUTED))
                        .child(caption(snapshot.text.clone(), TEXT));
                }
                let (errors, warnings) = set.counts();
                body = body.child(caption(
                    if self.paired_diagnostics() {
                        "Diagnostics du projet · Ce Mac et onglets ouverts"
                    } else {
                        "Diagnostics des onglets HTML et TOML actifs"
                    },
                    TEXT,
                ));
                if set.partial {
                    body=body.child(caption("Analyse partielle · vérifiez les outils disponibles et la version du compagnon.",0xffc478));
                }
                if errors + warnings == 0 {
                    return body.child(caption("Aucun diagnostic à joindre.", MUTED));
                }
                body = body.child(caption(
                    "Choisissez les extraits à vérifier avant de les joindre au message.",
                    MUTED,
                ));
                for (title, count, level, tint) in [
                    ("Erreurs", errors, Levels::Errors, 0xff9990),
                    ("Avertissements", warnings, Levels::Warnings, 0xffc478),
                    (
                        "Les deux",
                        if errors > 0 && warnings > 0 {
                            errors + warnings
                        } else {
                            0
                        },
                        Levels::Both,
                        BLUE,
                    ),
                ] {
                    if count > 0 {
                        body = body.child(
                            row()
                                .border_t_1()
                                .border_color(rgb(LINE))
                                .child(control(cx, title, tint, move |w, _, cx| {
                                    w.change_diagnostic_level(Some(level), cx)
                                }))
                                .child(div().flex_1())
                                .child(count.to_string()),
                        );
                    }
                }
                body
            }
        }
    }
}

impl Workspace {
    fn mention_page(&self, picker: &thread_mention::Picker, cx: &Cx) -> gpui::Div {
        let listing = matches!(picker.page, MentionPage::List(_));
        let mut bar = if picker.continuing() {
            row()
                .child(label("Nouveau fil").text_color(rgb(MUTED)))
                .min_h(px(40.))
        } else {
            row()
                .child(control(
                    cx,
                    if matches!(picker.page, MentionPage::Summarizing { .. }) {
                        "Arrêter"
                    } else {
                        "Retour"
                    },
                    TEXT,
                    move |w, win, cx| {
                        w.mention_action(
                            if listing {
                                MentionAction::Close
                            } else {
                                MentionAction::Return
                            },
                            win,
                            cx,
                        )
                    },
                ))
                .child(div().flex_1())
        };
        bar = match &picker.page {
            MentionPage::List(_) => bar.child(control(
                cx,
                if picker.filter.archived {
                    "Fils actifs"
                } else {
                    "Archives"
                },
                BLUE,
                |w, win, cx| w.mention_action(MentionAction::Archive, win, cx),
            )),
            MentionPage::Source(_) => bar.child(control(cx, "Résumer", BLUE, |w, win, cx| {
                w.mention_action(MentionAction::Generate, win, cx)
            })),
            MentionPage::Preview(_) => bar.child(control(
                cx,
                if picker.continuing() {
                    "Créer le fil"
                } else {
                    "Joindre"
                },
                BLUE,
                |w, win, cx| w.mention_action(MentionAction::Attach, win, cx),
            )),
            _ => bar,
        };
        let mut body = div().child(bar);
        if let Some(error) = &picker.error {
            body = body.child(caption(error.clone(), 0xff9990));
        }
        match &picker.page {
            MentionPage::Loading => body.child(caption("Lecture du fil…", MUTED)),
            MentionPage::Failed => body,
            MentionPage::Summarizing { .. } => body.child(caption("Génération du résumé…", MUTED)),
            MentionPage::List(rows) => {
                body = body
                    .child(
                        row()
                            .child(form_field(cx.theme()).child(picker.field.clone()))
                            .child(control(cx, "Chercher", BLUE, |w, win, cx| {
                                w.mention_action(MentionAction::Search, win, cx)
                            })),
                    )
                    .child(
                        caption(
                            if picker.filter.archived {
                                "Archives du projet"
                            } else {
                                "Fils récents du projet"
                            },
                            MUTED,
                        )
                        .pt_2(),
                    );
                let current = self.tabs.get(self.active).map(|t| &t.thread.record.id);
                let mut count = 0;
                for (index, entry) in rows.iter().take(crate::thread_store::PAGE).enumerate() {
                    if Some(&entry.id) == current
                        || self
                            .composer
                            .as_ref()
                            .is_some_and(|s| s.sources.threads.iter().any(|t| t.id == entry.id))
                    {
                        continue;
                    }
                    let id = entry.id.clone();
                    let line = div().child(
                        div()
                            .id(("mention-choice", index))
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .py_2()
                            .child(row().child(label(entry.title.clone()).text_color(rgb(BLUE))))
                            .child(
                                row().child(
                                    label(format!("{} · {} échange(s)", entry.path, entry.count))
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED)),
                                ),
                            )
                            .on_click(cx.listener(move |w, _, win, cx| {
                                w.mention_action(MentionAction::Open(id.clone()), win, cx)
                            })),
                    );
                    #[cfg(target_env = "sim")]
                    let line = if count == 0 {
                        workspace_smoke::agent_diagnostics_smoke::locate("first-mention", line)
                    } else {
                        line
                    };
                    body = body.child(line);
                    count += 1;
                }
                if count == 0 {
                    body = body.child(caption("Aucun fil disponible sur cette page.", MUTED));
                }
                let mut pages = row();
                if picker.filter.page > 0 {
                    pages = pages.child(control(cx, "Précédent", BLUE, |w, win, cx| {
                        w.mention_action(MentionAction::Previous, win, cx)
                    }))
                }
                if rows.len() > crate::thread_store::PAGE {
                    pages = pages.child(control(cx, "Suivant", BLUE, |w, win, cx| {
                        w.mention_action(MentionAction::Next, win, cx)
                    }))
                }
                body.child(pages)
            }
            MentionPage::Source(source) => {
                body=body.child(caption(source.title.clone(),TEXT))
                    .child(caption("« Résumer » envoie les échanges ci-dessous au modèle. Vous pourrez relire le résumé avant de le joindre.",MUTED))
                    .child(caption(format!("{} · {}",self.settings.model(),self.settings.endpoint()),BLUE));
                for (prompt, answer) in &source.turns {
                    body = body
                        .child(caption("Vous", BLUE))
                        .child(caption(prompt.clone(), TEXT))
                        .child(caption("Agent", BLUE))
                        .child(caption(answer.clone(), TEXT));
                }
                body
            }
            MentionPage::Preview(summary) => body
                .when(picker.continuing(),|body|body.child(caption("Le fil actuel restera dans l’historique. Le nouveau message contiendra uniquement ce résumé et votre question.",MUTED)))
                .child(caption(
                    format!("Résumé · {} octets · lecture seule", summary.text.len()),
                    BLUE,
                ))
                .child(caption(summary.text.clone(), TEXT)),
        }
    }
}

impl crate::agent_context::DirectoryAttachment {
    fn label(&self) -> String {
        match &self.files {
            Some(files) if files.len() == 1 => format!("{} · 1 fichier", self.relative()),
            Some(files) => format!("{} · {} fichiers", self.relative(), files.len()),
            None => format!("{} · chemin seul", self.relative()),
        }
    }
}

fn directory_preview(folder: &crate::agent_context::DirectoryAttachment) -> gpui::Div {
    let mut list = div().pt_2().child(caption(
        format!("{} · {} octets", folder.label(), folder.bytes()),
        BLUE,
    ));
    if folder.skipped > 0 {
        list = list.child(caption(
            format!(
                "{} entrée(s) illisible(s) ou binaire(s) exclue(s)",
                folder.skipped
            ),
            0xffc475,
        ));
    }
    for file in folder.files.iter().flatten() {
        list = list.child(caption(file.path.clone(), MUTED).pt_2()).child(
            caption(file.text.clone(), TEXT)
                .pl_2()
                .border_l_2()
                .border_color(rgb(BLUE)),
        );
    }
    list
}

impl Workspace {
    fn directory_view(
        &self,
        picker: &directory_context::Picker,
        cx: &Cx,
    ) -> gpui::Stateful<gpui::Div> {
        use directory_context::PAGE;
        let mut list = div()
            .id((
                "agent-directories",
                picker.page + usize::from(picker.preview.is_some()) * 10000,
            ))
            .track_focus(&self.agent_focus)
            .key_context("DuoAgent")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .bg(rgb(PANEL))
            .child(
                row()
                    .child(control(cx, "Retour", TEXT, |w, win, cx| {
                        win.focus(&w.agent_focus, cx);
                        win.dismiss_virtual_keyboard();
                        w.close_directory(cx)
                    }))
                    .child(div().flex_1())
                    .child(control(cx, "Actualiser", BLUE, |w, win, cx| {
                        w.load_directory(false, win, cx)
                    })),
            );
        if picker.loading.is_some() {
            return list.child(caption("Lecture du projet…", MUTED));
        }
        let parent = picker
            .path
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent)
            .to_owned();
        let path = if picker.path.is_empty() {
            "Racine du projet".to_owned()
        } else {
            format!("{}/", picker.path)
        };
        let mut heading = row();
        if !picker.path.is_empty() {
            heading = heading.child(button(
                cx,
                "parent-directory",
                "arrow_up",
                "",
                BLUE,
                move |w, win, cx| {
                    w.visit_directory(parent.clone(), win, cx);
                },
            ));
        }
        list = list.child(
            heading
                .child(icon("folder", BLUE))
                .gap_2()
                .child(caption(path, TEXT).pt_2().min_w_0()),
        );
        if !picker.error.is_empty() {
            list = list.child(caption(picker.error.clone(), 0xff9990));
        }
        if let Some(preview) = &picker.preview {
            return list
                .child(
                    row()
                        .flex_wrap()
                        .child(control(cx, "Joindre la copie", BLUE, |w, _, cx| {
                            w.attach_directory(true, cx)
                        }))
                        .child(control(cx, "Annuler la copie", TEXT, |w, _, cx| {
                            w.update_directory(
                                |picker| {
                                    picker.preview = None;
                                    picker.error.clear();
                                },
                                cx,
                            )
                        })),
                )
                .child(caption(
                    "Seuls les textes ci-dessous seront joints au message. La copie reste figée.",
                    MUTED,
                ))
                .child(directory_preview(preview));
        }
        if !picker.searching {
            list = list.child(row().flex_wrap()
                .child(control(cx, "Chemin seul", BLUE, |w, _, cx| w.attach_directory(false, cx)))
                .child(control(cx, "Voir le contenu", BLUE, |w, win, cx| w.load_directory(true, win, cx))))
                .child(caption("La copie inclut les brouillons et les sous-dossiers. Les fichiers masqués, protégés ou ignorés sont exclus.", MUTED));
        }
        list = list.child(
            row()
                .child(form_field(cx.theme()).child(picker.field.clone()))
                .child(control(cx, "Chercher", BLUE, |w, win, cx| {
                    w.filter_directories(win, cx)
                })),
        );
        if picker.searching {
            let origin = picker.path.clone();
            list = list.child(
                row()
                    .child(label(if picker.children.is_empty() {
                        "Aucun résultat"
                    } else {
                        "Dans tout le projet"
                    }))
                    .child(control(cx, "Effacer", BLUE, move |w, win, cx| {
                        w.visit_directory(origin.clone(), win, cx)
                    })),
            );
        }
        if picker.partial {
            list = list.child(caption(
                "Liste partielle · certaines entrées sont indisponibles",
                0xffc475,
            ));
        }
        for (index, (name, count)) in picker
            .children
            .iter()
            .enumerate()
            .skip(picker.page * PAGE)
            .take(PAGE)
        {
            let path = name.clone();
            let item = div().child(
                row()
                    .id(("context-directory", index))
                    .h(px(45.))
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .active(|style| style.bg(rgb(SELECT)))
                    .child(icon("folder", BLUE))
                    .child(label(if picker.searching {
                        name.clone()
                    } else {
                        name.rsplit('/').next().unwrap_or(name).to_owned()
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(count.to_string()),
                    )
                    .child(icon("chevron_right", MUTED))
                    .on_click(
                        cx.listener(move |w, _, win, cx| w.visit_directory(path.clone(), win, cx)),
                    ),
            );
            #[cfg(target_env = "sim")]
            let item = if index % PAGE == 0 {
                workspace_smoke::agent_diagnostics_smoke::locate("first-directory", item)
            } else {
                item
            };
            list = list.child(item);
        }
        let mut paging = row();
        if picker.page > 0 {
            paging = paging.child(control(cx, "Précédents", BLUE, |w, _, cx| {
                w.update_directory(|picker| picker.page = picker.page.saturating_sub(1), cx)
            }));
        }
        if (picker.page + 1) * PAGE < picker.children.len() {
            paging = paging.child(control(cx, "Suivants", BLUE, |w, _, cx| {
                w.update_directory(|picker| picker.page += 1, cx)
            }));
        }
        list.child(paging)
    }
}

impl crate::agent_context::SymbolAttachment {
    fn label(&self) -> String {
        let lines = if self.first == self.last {
            format!("L{}", self.first)
        } else {
            format!("L{}–{}", self.first, self.last)
        };
        format!("{} · {} · {lines}", self.name, self.path)
    }
}

fn symbol_preview(symbol: &crate::agent_context::SymbolAttachment) -> gpui::Div {
    div().pt_2().child(caption(symbol.label(), BLUE)).child(
        caption(symbol.text.clone(), TEXT)
            .pl_2()
            .border_l_2()
            .border_color(rgb(BLUE)),
    )
}

impl Workspace {
    fn symbol_context_view(
        &self,
        picker: &symbol_context::Picker,
        edit: bool,
        cx: &Cx,
    ) -> gpui::Stateful<gpui::Div> {
        use symbol_context::PAGE;
        let page = picker.selected / PAGE;
        let mut list = div()
            .id((
                "agent-symbols",
                if picker.preview.is_some() {
                    0
                } else {
                    page + 1
                },
            ))
            .track_focus(&self.agent_focus)
            .key_context("DuoAgent")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .bg(rgb(PANEL))
            .child(
                row()
                    .child(control(cx, "Retour", TEXT, |w, win, cx| {
                        w.symbol_context_key("escape", win, cx)
                    }))
                    .child(div().flex_1())
                    .child(control(cx, "Actualiser", BLUE, |w, win, cx| {
                        w.show_symbol_context(win, cx)
                    })),
            );
        if !picker.error.is_empty() {
            list = list.child(caption(picker.error.clone(), 0xff9990));
        }
        if let Some(symbol) = &picker.preview {
            let mut buttons = row().flex_wrap();
            if !edit {
                buttons = buttons.child(control(cx, "Extrait seul", BLUE, |w, _, cx| {
                    w.attach_symbol(true, cx)
                }));
            }
            return list.child(buttons.child(control(cx, "Ajouter au contexte", BLUE, |w, _, cx| w.attach_symbol(false, cx))))
                .child(caption(if edit {
                    "Cette copie en lecture seule laisse les fichiers à modifier inchangés."
                } else {
                    "Extrait seul retire les autres pièces et désactive l’historique pour ce message."
                }, MUTED))
                .child(symbol_preview(symbol));
        }
        list = list.child(form_field(cx.theme()).child(picker.field.clone()));
        if picker.loading {
            return list.child(caption("Recherche des symboles…", MUTED).pt_2());
        }
        let Some(index) = &picker.index else {
            return list;
        };
        if index.partial {
            list = list.child(caption("Analyse partielle du projet", 0xffc475));
        }
        if picker.rows.is_empty() {
            return list.child(caption("Aucun symbole trouvé", MUTED).pt_2());
        }
        let revision = picker.revision;
        for (row_index, &id) in picker.rows.iter().enumerate().skip(page * PAGE).take(PAGE) {
            let Some((item, path)) = index.outline.items.get(id).zip(index.path(id)) else {
                continue;
            };
            let item = div().child(
                row()
                    .id(("agent-symbol", id))
                    .h(px(50.))
                    .gap_2()
                    .px_2()
                    .when(row_index == picker.selected, |item| item.bg(rgb(SELECT)))
                    .active(|style| style.bg(rgb(SELECT)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(item.text.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(format!("{path} · L{}", index.line(id))),
                            ),
                    )
                    .child(icon("chevron_right", MUTED))
                    .on_click(cx.listener(move |w, _, win, cx| {
                        w.preview_symbol(row_index, revision, win, cx)
                    })),
            );
            #[cfg(target_env = "sim")]
            let item = if row_index == picker.selected {
                workspace_smoke::agent_diagnostics_smoke::locate("selected-symbol", item)
            } else {
                item
            };
            list = list.child(item);
        }
        if picker.rows.len() > PAGE {
            list = list.child(
                row()
                    .child(control(cx, "Précédents", BLUE, |w, win, cx| {
                        w.symbol_context_key("pageup", win, cx)
                    }))
                    .child(div().flex_1().text_center().child(format!(
                        "{} / {}",
                        page + 1,
                        picker.rows.len().div_ceil(PAGE)
                    )))
                    .child(control(cx, "Suivants", BLUE, |w, win, cx| {
                        w.symbol_context_key("pagedown", win, cx)
                    })),
            );
        }
        list
    }
}
