use super::*;
use crate::agent_context::{Levels, Sources};
use diagnostic_context::Picker;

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
        if !session.edit && !sources.files.is_empty() {
            header = header.child(button(
                cx,
                "clear-files",
                "",
                "Tout retirer",
                TEXT,
                |w, _, cx| {
                    if let Some(s) = w.composer.as_mut() {
                        s.sources.files.clear();
                        s.sources.diagnostics = None;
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
        if !matches!(session.diagnostic_picker, Picker::Idle) {
            return list.child(self.diagnostic_choices(&session.diagnostic_picker, cx));
        }
        list = list.child(header);
        if self.has_diagnostic_context() || sources.diagnostics.is_some() {
            let mut line = row();
            if self.has_diagnostic_context() {
                line = line.child(control(cx, "@Diagnostics", BLUE, |w, win, cx| {
                    w.load_diagnostic_context(win, cx)
                }));
            }
            if let Some(snapshot) = &sources.diagnostics {
                line = line.child(label(snapshot.label())).child(control(
                    cx,
                    "Retirer",
                    TEXT,
                    |w, _, cx| {
                        if let Some(s) = w.composer.as_mut() {
                            s.sources.diagnostics = None;
                            cx.notify()
                        }
                    },
                ));
            }
            list = list.child(line);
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
                    docs.iter().map(|d| d.text.len()).sum::<usize>()
                        + sources.diagnostics.as_ref().map_or(0, |d| d.text.len()),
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
