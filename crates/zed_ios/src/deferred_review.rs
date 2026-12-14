use super::*;
use crate::agent_review::Checkpoint;

enum Target {
    Open(gpui::EntityId),
    Closed(PreparedText),
}

impl Thread {
    pub(in crate::ios) fn deferred(&self) -> bool {
        !self.record.review.is_empty() && self.proposal.is_none()
    }
}

impl Workspace {
    pub(in crate::ios) fn defer_review(&mut self, id: uuid::Uuid, cx: &mut Context<Self>) {
        let result = (|| -> Result<()> {
            let scope = self.agent_scope()?;
            let tab = self.tabs.get_mut(self.active).context("Fichier fermé")?;
            let t = &mut tab.thread;
            ensure!(
                !t.private
                    && !t.record.archived
                    && t.namespace.as_ref() == Some(&scope)
                    && t.pending.is_none()
                    && !t.record.turns.is_empty(),
                "Fil non disponible"
            );
            let change = t
                .proposal
                .as_ref()
                .filter(|p| p.id == id)
                .context("Revue expirée")?;
            let data = change.review.checkpoint()?;
            t.record.review = data;
            t.proposal = None;
            t.rejected = None;
            t.review_menu = false;
            t.confirm_forget = false;
            t.options = false;
            t.explore = false;
            t.attachments.clear();
            let owner = tab.editor.entity_id();
            self.save_thread(owner, cx);
            cx.notify();
            Ok(())
        })();
        if let Err(e) = result {
            self.message(e.to_string(), true, cx);
        }
    }

    pub(in crate::ios) fn forget_review(
        &mut self,
        id: &str,
        confirm: bool,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let t = &mut tab.thread;
        if t.record.id != id
            || !t.deferred()
            || t.record.archived
            || t.writing != 0
            || t.library.is_some()
            || t.failed
            || t.options
            || t.confirm_forget != confirm
        {
            return;
        }
        t.confirm_forget = !confirm;
        if confirm {
            t.record.review.clear();
            if let Some((_, answer)) = t.record.turns.last_mut() {
                answer.push_str(" · Revue supprimée");
            }
            let owner = tab.editor.entity_id();
            self.save_thread(owner, cx);
        }
        cx.notify();
    }

    fn review_owner(&self, id: &str) -> Result<(gpui::EntityId, i64, String)> {
        let tab = self.tabs.get(self.active).context("Fichier fermé")?;
        let t = &tab.thread;
        ensure!(
            self.form.is_none()
                && !self.local_format_pending()
                && t.record.id == id
                && t.deferred()
                && !t.record.archived
                && t.writing == 0
                && !t.failed
                && !t.private
                && t.pending.is_none()
                && t.library.is_none()
                && t.profiles.is_none(),
            "Revue indisponible"
        );
        let scope = self.agent_scope()?;
        ensure!(t.namespace.as_ref() == Some(&scope), "Le contexte a changé");
        self.profile_policy(true)?;
        Ok((tab.editor.entity_id(), t.record.revision, scope))
    }

    pub(in crate::ios) fn resume_review(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if let Err(e) = self.load_review(id, window, cx) {
            self.message(e.to_string(), true, cx);
        }
    }

    fn load_review(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let owner = self.review_owner(&id)?;
        let checkpoint = Checkpoint::parse(&self.tabs[self.active].thread.record.review)?;
        let mut sources = Vec::new();
        for path in checkpoint.paths() {
            storage::validate(path)?;
            let open = if let Some(tab) = self.tabs.iter().find(|t| t.path == path) {
                let text = tab.editor.read(cx).text(cx);
                ensure!(text.len() <= MAX_BYTES * 2, "{path} a changé");
                Some((tab.editor.entity_id(), text))
            } else {
                None
            };
            sources.push((path.to_owned(), open));
        }
        let project = self.project.clone().context("Projet fermé")?;
        let pin = match &project {
            Project::Server(server) => {
                Some(storage::pin(server, &self.settings).context("Clé SSH absente")?)
            }
            _ => None,
        };
        self.busy = true;
        self.tabs[self.active].thread.confirm_forget = false;
        self.message("Vérification des fichiers…", false, cx);
        let job = cx.background_spawn(async move {
            let mut drafts = Vec::new();
            let mut targets = Vec::new();
            let mut bytes = 0;
            for (path, open) in sources {
                let (text, target) = match open {
                    Some((entity, text)) => (text, Target::Open(entity)),
                    None => {
                        let Reply::Document(text, parent, ro) =
                            storage::perform(&project, &path, &Operation::Read, pin.clone())
                                .with_context(|| format!("Ouverture impossible · {path}"))?
                        else {
                            anyhow::bail!("Fichier texte indisponible · {path}")
                        };
                        ensure!(!ro, "{path} en lecture seule");
                        let file = PreparedText::from_file(text, parent, ro);
                        (file.normalized.to_string(), Target::Closed(file))
                    }
                };
                bytes += text.len();
                ensure!(bytes <= MAX_BYTES * 3, "Revue périmée · {path}");
                drafts.push(text);
                targets.push(target);
            }
            Ok::<_, anyhow::Error>((checkpoint.restore(drafts)?, targets))
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |w, win, cx| {
                w.busy = false;
                let outcome = (|| -> Result<()> {
                    let (review, targets) = result?;
                    ensure!(
                        w.review_owner(&id)? == owner,
                        "Le fil ou le projet a changé"
                    );
                    // Verify every open editor again after SSH I/O. Only now
                    // may the missing documents be opened, still unedited.
                    for (file, target) in review.files.iter().zip(&targets) {
                        let path = &file.input.path;
                        let tab = w.tabs.iter().find(|t| &t.path == path);
                        match target {
                            Target::Open(entity) => {
                                let tab = tab
                                    .filter(|t| t.editor.entity_id() == *entity)
                                    .context("Onglet remplacé")?;
                                tab.editor.update(cx, |e, cx| {
                                    ensure!(
                                        !e.read_only(cx)
                                            && e.marked_text_range(win, cx).is_none()
                                            && e.text(cx) == file.input.text,
                                        "Brouillon modifié ou protégé · {path}"
                                    );
                                    anyhow::Ok(())
                                })?;
                            }
                            Target::Closed(_) => ensure!(tab.is_none(), "Fichier rouvert · {path}"),
                        }
                    }
                    let mut entities = Vec::new();
                    for (file, target) in review.files.iter().zip(targets) {
                        match target {
                            Target::Open(entity) => entities.push(entity),
                            Target::Closed(prepared) => {
                                let path = file.input.path.clone();
                                w.forget_closed(&path);
                                w.skipped.retain(|p| p != &path);
                                let tab = w.create_document(path, prepared, None, win, cx);
                                entities.push(tab.editor.entity_id());
                                w.tabs.push(tab);
                            }
                        }
                    }
                    let t = &mut w.tabs[w.active].thread;
                    t.proposal = Some(Proposal {
                        id: uuid::Uuid::new_v4(),
                        review,
                        targets: entities,
                    });
                    t.review_menu = false;
                    t.options = false;
                    t.explore = false;
                    t.attachments.clear();
                    w.notice.clear();
                    w.remember(cx);
                    w.show_review(win, cx);
                    Ok(())
                })();
                if let Err(e) = outcome {
                    w.message(format!("{e:#}"), true, cx);
                }
            });
        })
        .detach();
        Ok(())
    }
}
