use super::*;
use crate::{
    agent_context::ThreadAttachment,
    thread_store::{Filter, Summary, Transcript},
};
use uuid::Uuid;

pub(super) struct Picker {
    scope: String,
    token: Uuid,
    pub field: Entity<Editor>,
    pub filter: Filter,
    pub page: Page,
    pub error: Option<String>,
}

pub(super) enum Page {
    Loading,
    List(Vec<Summary>),
    Source(Transcript),
    Summarizing {
        _cancel: tokio::sync::oneshot::Sender<()>,
    },
    Preview(ThreadAttachment),
    Failed,
}

pub(super) enum Action {
    Search,
    Archive,
    Previous,
    Next,
    Open(String),
    Return,
    Close,
    Generate,
    Attach,
}

enum Loaded {
    Results(Vec<Summary>),
    Source(Transcript),
    Preview(ThreadAttachment),
}

impl Workspace {
    pub(super) fn mentions(&self) -> Option<&Picker> {
        self.composer
            .as_ref()
            .filter(|s| s.picking)?
            .mentions
            .as_ref()
    }

    pub(super) fn show_mentions(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if !self.picking_context() {
            return;
        }
        let scope = match self.agent_scope() {
            Ok(scope) => scope,
            Err(error) => return self.message(error.to_string(), true, cx),
        };
        let field = cx.new(|cx| {
            let mut field = Editor::single_line(win, cx);
            field.set_placeholder_text("Titre, fichier ou texte", win, cx);
            field
        });
        if let Some(session) = self.composer.as_mut() {
            session.mentions = Some(Picker {
                scope,
                token: Uuid::new_v4(),
                field,
                filter: Filter::default(),
                page: Page::Loading,
                error: None,
            });
        }
        self.mention_action(Action::Search, win, cx);
    }

    pub(super) fn mention_action(
        &mut self,
        action: Action,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.change_mention(action, win, cx)
            && let Some(picker) = self.composer.as_mut().and_then(|s| s.mentions.as_mut())
        {
            picker.error = Some(error.to_string());
        }
        cx.notify();
    }

    fn change_mention(
        &mut self,
        action: Action,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(picker) = self.mentions() else {
            return Ok(());
        };
        win.focus(&self.agent_focus, cx);
        win.dismiss_virtual_keyboard();
        if matches!(action, Action::Close) {
            if let Some(session) = self.composer.as_mut() {
                session.mentions = None;
            }
            return Ok(());
        }
        let scope = self.agent_scope()?;
        ensure!(
            scope == picker.scope,
            "Destination modifiée · refermez le sélecteur"
        );
        let current = &self
            .tabs
            .get(self.active)
            .context("Fichier fermé")?
            .thread
            .record
            .id;
        if matches!(action, Action::Attach) {
            let Page::Preview(summary) = &picker.page else {
                return Ok(());
            };
            let session = self.composer.as_ref().context("Message fermé")?;
            let mut sources = session.sources.clone();
            sources.threads.push(summary.clone());
            self.resolve_sources(self.active, session.edit, &sources, cx)?;
            if let Some(session) = self.composer.as_mut() {
                session.sources = sources;
                session.mentions = None;
            }
            return Ok(());
        }
        let session = self.composer.as_mut().context("Message fermé")?;
        let picker = session.mentions.as_mut().context("Sélecteur fermé")?;
        let token = Uuid::new_v4();
        let job = match action {
            Action::Generate => {
                let url = agent::endpoint(self.settings.endpoint())?;
                let model = self.settings.model().to_owned();
                let streaming = !self.settings.agent_buffered;
                ensure!(
                    matches!(&picker.page,Page::Source(t) if &t.id!=current && t.scope==scope),
                    "Fil indisponible"
                );
                let (cancel, stop) = tokio::sync::oneshot::channel();
                let Page::Source(source) =
                    std::mem::replace(&mut picker.page, Page::Summarizing { _cancel: cancel })
                else {
                    anyhow::bail!("Fil indisponible")
                };
                cx.background_spawn(async move {
                    agent::summarize(source, url, model, streaming, stop).map(Loaded::Preview)
                })
            }
            Action::Open(id) => {
                ensure!(
                    &id != current && !session.sources.threads.iter().any(|t| t.id == id),
                    "Fil déjà inclus"
                );
                ensure!(
                    matches!(&picker.page,Page::List(rows) if rows.iter().any(|row|row.id==id)),
                    "Fil indisponible"
                );
                picker.page = Page::Loading;
                self.history_queue.run(scope.clone(), cx, move |db| {
                    db.transcript(&id).map(Loaded::Source)
                })
            }
            Action::Close | Action::Attach => return Ok(()),
            _ => {
                let filter = &mut picker.filter;
                match action {
                    Action::Archive | Action::Search => {
                        let query = picker.field.read(cx).text(cx);
                        ensure!(query.len() <= 256, "Recherche limitée à 256 octets");
                        filter.query = query;
                        filter.page = 0;
                        if matches!(action, Action::Archive) {
                            filter.archived = !filter.archived;
                        }
                    }
                    Action::Previous => filter.page = filter.page.saturating_sub(1),
                    Action::Next => filter.page += 1,
                    _ => {}
                }
                let filter = filter.clone();
                picker.page = Page::Loading;
                self.history_queue.run(scope.clone(), cx, move |db| {
                    db.list(&filter).map(Loaded::Results)
                })
            }
        };
        picker.token = token;
        picker.error = None;
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                if !w.mentions().is_some_and(|p| p.token == token) {
                    return;
                }
                let result = result.and_then(|data| {
                    ensure!(w.agent_scope()? == scope, "Destination modifiée");
                    Ok(data)
                });
                if let Some(picker) = w.composer.as_mut().and_then(|s| s.mentions.as_mut()) {
                    picker.page = match result {
                        Ok(Loaded::Results(rows)) => Page::List(rows),
                        Ok(Loaded::Source(source)) => Page::Source(source),
                        Ok(Loaded::Preview(summary)) => Page::Preview(summary),
                        Err(error) => {
                            picker.error = Some(error.to_string());
                            Page::Failed
                        }
                    };
                    cx.notify()
                }
            }) {
                eprintln!("Thread mention dismissed: {error}");
            }
        })
        .detach();
        Ok(())
    }
}
