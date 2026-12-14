use super::*;

struct Write {
    path: String,
    base: String,
    text: String,
    parent: DocumentParent,
}

impl Document {
    pub(super) fn record_save(
        &mut self,
        snapshot: language::TextBufferSnapshot,
        text: String,
        remote: bool,
        cx: &mut Context<Workspace>,
    ) {
        self.base = text;
        // Only acknowledge the version sent to storage. Later edits must stay dirty.
        self.buffer.update(cx, |buffer, cx| {
            buffer.did_save(snapshot.version().clone(), None, cx)
        });
        self.dirty = self.buffer.read(cx).is_dirty();
        self.checkpoint(remote, cx);
    }
}

impl Workspace {
    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.draft_title.is_some()) {
            if !self.busy && self.form.is_none() {
                self.activate(i, window, cx);
                self.present(
                    Form::Draft(self.tabs[i].editor.clone(), AfterDraft::SaveAll),
                    window,
                    cx,
                );
            }
            return;
        }
        if self
            .tabs
            .iter()
            .any(|tab| tab.format_on_save && tab.buffer.read(cx).is_dirty())
        {
            self.format_documents(
                Method::Formatting,
                semantic::formatting::After::All,
                window,
                cx,
            );
            return;
        }
        if let Err(error) = self.start_batch(window, cx) {
            self.message(format!("{error:#}"), true, cx);
        }
    }

    pub(super) fn start_batch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.busy && !self.local_format_pending() && self.form.is_none(),
            "Terminez l’opération en cours avant d’enregistrer"
        );
        let project = self.project.clone().context("Projet fermé")?;
        let remote = matches!(project, Project::Server(_));
        let settings = if remote {
            self.settings.require_readable()?;
            self.profiles.require_key_ready()?;
            Some(self.settings.snapshot())
        } else {
            None
        };
        let mut writes = Vec::new();
        let mut versions = Vec::new();
        for tab in &self.tabs {
            ensure!(
                tab.draft_title.is_none(),
                "Donnez un nom au document Markdown"
            );
            if !tab.buffer.read(cx).is_dirty() {
                continue;
            }
            ensure!(
                tab.editor
                    .update(cx, |field, cx| field.marked_text_range(window, cx))
                    .is_none(),
                "Saisie en cours · {}",
                tab.path
            );
            let text = tab.contents(false, cx).with_context(|| tab.path.clone())?;
            storage::validate_text(text.as_bytes()).with_context(|| tab.path.clone())?;
            writes.push(Write {
                path: tab.path.clone(),
                text,
                base: tab.base.clone(),
                parent: tab.parent.clone(),
            });
            versions.push((tab.editor.entity_id(), tab.buffer.read(cx).text_snapshot()));
        }
        let count = writes.len();
        if count == 0 {
            self.message("Tout est enregistré", false, cx);
            return Ok(());
        }
        self.busy = true;
        self.message(
            format!(
                "Vérification de {count} fichier{}…",
                if count > 1 { "s" } else { "" }
            ),
            false,
            cx,
        );
        let check = cx.background_spawn(async move {
            let pin = match (&project, settings) {
                (Project::Server(server), Some(settings)) => storage::pin(server, &settings),
                _ => None,
            };
            // Detect existing conflicts before publishing the first file. Each
            // write still performs the usual conflict and directory checks.
            for item in &writes {
                let Reply::Document(actual, parent, read_only) =
                    storage::perform(&project, &item.path, &Operation::Read, pin.clone())
                        .with_context(|| item.path.clone())?
                else {
                    anyhow::bail!("Connexion non vérifiée")
                };
                ensure!(!read_only, "{} en lecture seule", item.path);
                ensure!(
                    parent == item.parent && actual == item.base,
                    "{} a changé. Aucun fichier enregistré.",
                    item.path
                );
            }
            anyhow::Ok((project, pin, writes))
        });
        cx.spawn_in(window, async move |view, cx| {
            let mut completed = 0;
            let result = async {
                let (project, pin, writes) = check.await?;
                for (write, (id, snapshot)) in writes.into_iter().zip(versions) {
                    view.update(cx, |w, cx| {
                        w.message(
                            format!(
                                "Enregistrement de {} · {}/{count}",
                                write.path,
                                completed + 1
                            ),
                            false,
                            cx,
                        )
                    })?;
                    let project = project.clone();
                    let pin = pin.clone();
                    let text = cx
                        .background_executor()
                        .spawn(async move {
                            let op = Operation::Save {
                                base: write.base,
                                text: write.text,
                                parent: write.parent,
                            };
                            let reply = storage::perform(&project, &write.path, &op, pin)
                                .with_context(|| write.path.clone())?;
                            ensure!(
                                matches!(reply, Reply::Saved),
                                "Écriture non confirmée · {}",
                                write.path
                            );
                            let Operation::Save { text, .. } = op else {
                                anyhow::bail!("Enregistrement interrompu")
                            };
                            anyhow::Ok(text)
                        })
                        .await?;
                    completed += 1;
                    view.update(cx, |w, cx| -> Result<()> {
                        let tab = w
                            .tabs
                            .iter_mut()
                            .find(|t| t.editor.entity_id() == id)
                            .context("Onglet fermé")?;
                        tab.record_save(snapshot, text, remote, cx);
                        cx.notify();
                        Ok(())
                    })??;
                }
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = view.update(cx, |w, cx| {
                w.busy = false;
                let pending = w
                    .tabs
                    .iter()
                    .filter(|tab| tab.buffer.read(cx).is_dirty())
                    .count();
                match result {
                    Err(error) => w.message(
                        format!("{completed}/{count} enregistrés · {error:#}"),
                        true,
                        cx,
                    ),
                    Ok(()) if pending > 0 => w.message(
                        format!("{completed}/{count} enregistrés · Modifications récentes dans {pending} onglet{}",if pending>1{"s"}else{""}),
                        true,
                        cx,
                    ),
                    Ok(()) => w.message(
                        format!("Tout est enregistré · {completed} fichier{}",if completed>1{"s"}else{""}),
                        false,
                        cx,
                    ),
                }
                if completed==count && !w.error && w.panel==Panel::Git && w.sidebar {
                    w.run_git(GitCommand::Status, cx);
                }
                cx.notify();
            }) {
                eprintln!("Save all: {error}");
            }
        })
        .detach();
        Ok(())
    }
}
