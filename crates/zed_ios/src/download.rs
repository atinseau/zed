use super::*;
use std::sync::Arc;
use storage::{DownloadFolder, RenameSource};

pub(in crate::ios) const COMMAND: &str = "project_panel::DownloadFromRemote";

pub(in crate::ios) struct Plan {
    pub source: Arc<RenameSource>,
    pub folder: DownloadFolder,
    pub project: Project,
}

impl Workspace {
    pub(super) fn begin_download(&mut self, win: &mut Window, cx: &mut Cx) {
        if self.busy || self.form.is_some() || !matches!(self.project, Some(Project::Server(_))) {
            return;
        }
        let Some(index) = self.selected_entry_index() else {
            return;
        };
        self.panel = Panel::Files;
        self.sidebar = true;
        self.compact_panel = true;
        self.select_entry(index, false, win, cx);
        self.inspect_entry(entry_rename::Intent::Download, win, cx);
    }

    pub(in crate::ios) fn choose_download(
        &mut self,
        source: Arc<RenameSource>,
        step: Option<(Arc<Plan>, Option<String>)>,
        win: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy {
            return;
        }
        let Some(project @ Project::Server(_)) = self.project.clone() else {
            return;
        };
        if let Some((from, _)) = &step
            && !matches!(&self.form,Some(Form::Download(p)) if Arc::ptr_eq(from,p))
        {
            return;
        }
        let owner = self.input.entity_id();
        self.busy = true;
        self.message("Lecture des dossiers…", false, cx);
        let work = cx.background_spawn(async move {
            match step {
                None => DownloadFolder::root(),
                Some((from, child)) => from.folder.browse(child.as_deref()),
            }
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = work.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                w.busy = false;
                w.notice.clear();
                cx.notify();
                if w.input.entity_id() != owner
                    || w.project.as_ref() != Some(&project)
                    || w.tree_selection.as_ref() != Some(&source.path)
                    || w.panel != Panel::Files
                {
                    return;
                }
                match result {
                    Ok(folder) => w.present(
                        Form::Download(Arc::new(Plan {
                            project,
                            source,
                            folder,
                        })),
                        win,
                        cx,
                    ),
                    Err(error) => w.message(format!("Dossier inaccessible · {error:#}"), true, cx),
                }
            }) {
                eprintln!("Destination fermée · {error}")
            }
        })
        .detach();
    }

    pub(in crate::ios) fn submit_download(
        &mut self,
        plan: Arc<Plan>,
        input: String,
        win: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(
            matches!(&self.form,Some(Form::Download(p)) if Arc::ptr_eq(p,&plan))
                && self.project.as_ref() == Some(&plan.project)
                && self.tree_selection.as_ref() == Some(&plan.source.path),
            "Sélection modifiée"
        );
        let Project::Server(remote) = &plan.project else {
            anyhow::bail!("Connexion SSH requise")
        };
        self.settings.require_readable()?;
        self.profiles.require_key_ready()?;
        let pin = storage::pin(remote, &self.settings);
        if plan.folder.path.is_empty() {
            ensure!(
                storage::valid(&input) && input.trim() == input && !input.starts_with('.'),
                "Choisissez un dossier ou nommez le nouveau projet"
            );
        }
        let name = leaf(&plan.source.path).to_owned();
        self.busy = true;
        self.message(format!("Téléchargement de {name}…"), false, cx);
        win.focus(&self.ending_focus, cx);
        win.dismiss_virtual_keyboard();
        let job = cx.background_spawn(async move {
            plan.folder
                .download(&plan.project, pin, plan.source.clone(), &input)
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                w.busy = false;
                match result {
                    Ok((path, count, bytes)) => {
                        w.dismiss(win, cx);
                        w.refresh_projects(cx);
                        w.message(
                            format!(
                                "Sur mon iPhone · {path} · {count} fichier{} · {bytes} o",
                                if count > 1 { "s" } else { "" }
                            ),
                            false,
                            cx,
                        );
                    }
                    Err(error) => {
                        w.message(format!("Téléchargement impossible · {error:#}"), true, cx)
                    }
                }
            }) {
                eprintln!("Téléchargement terminé · {error}")
            }
        })
        .detach();
        Ok(())
    }

    pub(super) fn download_sheet(&self, plan: &Arc<Plan>, cx: &Cx) -> gpui::Div {
        let root = plan.folder.path.is_empty();
        let source = &plan.source;
        let head = row()
            .px_2()
            .bg(rgb(TITLE))
            .h(px(48.))
            .gap_2()
            .flex_none()
            .child(icon("cloud_download", BLUE))
            .child(label("Télécharger sur l’iPhone"))
            .when(!self.busy, |r| {
                r.child(
                    button(cx, "cancel-download", "", "Annuler", BLUE, |w, win, cx| {
                        if !w.busy {
                            w.dismiss(win, cx)
                        }
                    })
                    .h(px(44.)),
                )
            });
        let mut content = div()
            .w_full()
            .max_w(px(580.))
            .flex()
            .flex_col()
            .p_3()
            .gap_2();
        content=content.child(row().gap_2()
            .child(if source.folder{icon("folder",BLUE)}else{file_icon(&source.path)})
            .child(div().min_w_0().flex_1().child(div().whitespace_normal().child(leaf(&source.path).to_owned()))
                .child(div().text_size(px(12.)).text_color(rgb(MUTED)).whitespace_normal()
                    .child(if parent(&source.path).is_empty(){plan.project.name().to_owned()}else{format!("{} / {}",plan.project.name(),parent(&source.path))}))))
            .child(div().text_size(px(13.)).text_color(rgb(MUTED)).whitespace_normal()
                .child("Version enregistrée sur le serveur · 16 Mio et 512 éléments maximum. Aucun fichier existant ne sera remplacé."));
        if !self.notice.is_empty() {
            content = content.child(
                div()
                    .p_2()
                    .bg(rgb(TITLE))
                    .rounded_md()
                    .whitespace_normal()
                    .text_size(px(14.))
                    .text_color(rgb(if self.error { 0xffb3ae } else { BLUE }))
                    .child(self.notice.clone()),
            );
        }
        let from = plan.clone();
        let nav = if root {
            row().h(px(44.)).child(label("Nouveau projet local"))
        } else {
            row()
                .gap_1()
                .child(
                    button(
                        cx,
                        "download-parent",
                        "chevron_left",
                        "",
                        BLUE,
                        move |w, win, cx| {
                            w.choose_download(
                                from.source.clone(),
                                Some((from.clone(), None)),
                                win,
                                cx,
                            )
                        },
                    )
                    .size(px(44.)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .whitespace_normal()
                                .child(leaf(&plan.folder.path).to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .whitespace_normal()
                                .child(format!(
                                    "Sur mon iPhone / {}",
                                    join("Zed", parent(&plan.folder.path))
                                )),
                        ),
                )
        };
        content = content.child(nav);
        if !self.busy {
            let confirm = div().child(
                button(
                    cx,
                    "download-here",
                    "download",
                    if root {
                        "Créer et télécharger"
                    } else {
                        "Télécharger ici"
                    },
                    BLUE,
                    |w, win, cx| w.submit_return(win, cx),
                )
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let confirm =
                workspace_smoke::agent_diagnostics_smoke::locate("download-here", confirm);
            if root {
                content = content.child(
                    form_field(cx.theme())
                        .w_full()
                        .h(px(44.))
                        .child(self.input.clone()),
                );
            }
            content = content.child(row().justify_end().child(confirm));
            if !plan.folder.folders.is_empty() {
                content = content.child(
                    div()
                        .py_2()
                        .text_size(px(13.))
                        .text_color(rgb(MUTED))
                        .child(if root {
                            "Ou choisir un projet existant"
                        } else {
                            "Sous-dossiers"
                        }),
                );
            }
            for (index, entry) in plan.folder.folders.iter().enumerate() {
                let from = plan.clone();
                let child = entry.clone();
                let control = div().child(
                    row()
                        .id(("download-folder", index))
                        .gap_2()
                        .h(px(46.))
                        .px_2()
                        .bg(rgb(TITLE))
                        .rounded_md()
                        .child(icon("folder", BLUE))
                        .child(label(entry.clone()))
                        .child(icon("chevron_right", MUTED))
                        .on_click(cx.listener(move |w, _, win, cx| {
                            w.choose_download(
                                from.source.clone(),
                                Some((from.clone(), Some(child.clone()))),
                                win,
                                cx,
                            )
                        })),
                );
                #[cfg(target_env = "sim")]
                let control = if entry == "Sources" {
                    workspace_smoke::agent_diagnostics_smoke::locate("download-sources", control)
                } else {
                    control
                };
                content = content.child(control);
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .text_size(px(14.))
            .text_color(rgb(TEXT))
            .track_focus(&self.ending_focus)
            .on_key_down(cx.listener(|w, event: &gpui::KeyDownEvent, win, cx| {
                if event.keystroke.key == "escape" && !w.busy {
                    cx.stop_propagation();
                    w.dismiss(win, cx)
                }
            }))
            .child(head)
            .child(
                div()
                    .id(("download-list", self.input.entity_id()))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().justify_center().child(content)),
            )
    }
}
