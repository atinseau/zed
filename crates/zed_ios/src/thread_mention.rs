use super::*;
use crate::{
    agent_context::ThreadAttachment,
    thread_store::{Filter, Summary, Transcript},
};
use uuid::Uuid;

#[derive(Clone, PartialEq, serde::Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace=agent)]
#[serde(deny_unknown_fields)]
pub(super) struct NewNativeAgentThreadFromSummary {
    pub from_session_id: String,
}

struct Continuation {
    owner: gpui::EntityId,
    original: String,
    revision: i64,
    source: String,
}
impl Picker {
    pub(super) fn continuing(&self) -> bool {
        self.continuation.is_some()
    }
}

impl agent::Thread {
    pub(super) fn can_continue(&self) -> bool {
        !self.private && self.record.revision > 0 && !self.record.turns.is_empty()
    }
    pub(super) fn can_replace(&self) -> Result<()> {
        ensure!(
            !self.private
                && !self.failed
                && self.writing == 0
                && self.pending.is_none()
                && self.queue.first().is_none()
                && self.library.is_none()
                && self.proposal.is_none()
                && !self.picking
                && !self.deferred(),
            "Terminez la conversation ou la revue en cours"
        );
        ensure!(
            self.drafts.iter().all(Option::is_none)
                && self.retry.is_none()
                && self.attachments.is_empty(),
            "Terminez le brouillon ou la demande en attente avant de changer de fil"
        );
        Ok(())
    }
}

pub(super) struct Picker {
    continuation: Option<Continuation>,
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

    pub(super) fn continuing_thread(&self) -> bool {
        self.mentions().is_some_and(Picker::continuing)
    }

    pub(super) fn continue_thread(
        &mut self,
        source: String,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let result = (|| -> Result<_> {
            let tab = self.tabs.get(self.active).context("Ouvrez un fichier")?;
            tab.thread.can_replace()?;
            ensure!(Uuid::parse_str(&source).is_ok(), "Fil introuvable");
            let scope = self.agent_scope()?;
            ensure!(
                tab.thread.namespace.as_ref().is_none_or(|s| s == &scope),
                "Destination modifiée"
            );
            if tab.thread.record.id == source {
                ensure!(
                    tab.thread.can_continue(),
                    "Enregistrez le fil avant de continuer"
                )
            }
            Ok(Continuation {
                owner: tab.editor.entity_id(),
                original: tab.thread.record.id.clone(),
                revision: tab.thread.record.revision,
                source,
            })
        })();
        let continuation = match result {
            Ok(data) => data,
            Err(error) => return self.message(error.to_string(), true, cx),
        };
        let thread = &mut self.tabs[self.active].thread;
        thread.menu = None;
        thread.profiles = None;
        self.file_menu_open = false;
        self.menu_open = false;
        self.show_review(win, cx);
        self.present_with_text(Form::Prompt(false), Some(String::new()), win, cx);
        if let Some(session) = self.composer.as_mut() {
            session.picking = true;
        }
        self.open_mentions(Some(continuation), win, cx)
    }

    fn validate_continuation(&self, next: &Continuation) -> Result<()> {
        let tab = self.tabs.get(self.active).context("Fichier fermé")?;
        ensure!(
            !self.busy
                && tab.editor.entity_id() == next.owner
                && tab.thread.record.id == next.original
                && tab.thread.record.revision == next.revision,
            "Fil modifié · recommencez"
        );
        tab.thread.can_replace()
    }

    fn start_from_summary(
        &mut self,
        summary: ThreadAttachment,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss(win, cx);
        let thread = &mut self.tabs[self.active].thread;
        let profile = thread.record.profile.clone();
        let thinking = thread.record.thinking;
        *thread = Default::default();
        thread.record.profile = profile;
        thread.record.thinking = thinking;
        self.show_review(win, cx);
        self.present(Form::Prompt(false), win, cx);
        if let Some(session) = self.composer.as_mut() {
            session.sources.files.clear();
            session.sources.threads.push(summary);
        }
        self.input.update(cx, |field, cx| {
            field.set_placeholder_text("Poursuivre la discussion…", win, cx)
        });
    }

    pub(super) fn show_mentions(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        self.open_mentions(None, win, cx)
    }

    fn open_mentions(
        &mut self,
        continuation: Option<Continuation>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let action = continuation
            .as_ref()
            .map_or(Action::Search, |data| Action::Open(data.source.clone()));
        if let Some(session) = self.composer.as_mut() {
            session.mentions = Some(Picker {
                continuation,
                scope,
                token: Uuid::new_v4(),
                field,
                filter: Filter::default(),
                page: Page::Loading,
                error: None,
            });
        }
        self.mention_action(action, win, cx);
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
        if let Some(next) = &picker.continuation {
            if matches!(action, Action::Close | Action::Return) {
                self.open_context(false, win, cx);
                return Ok(());
            }
            self.validate_continuation(next)?;
            ensure!(
                matches!(action, Action::Generate | Action::Attach | Action::Open(_)),
                "Commande indisponible"
            );
        }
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
            if let Some(next) = &picker.continuation {
                ensure!(
                    summary.id == next.source && summary.scope == scope,
                    "Fil modifié"
                );
                self.start_from_summary(summary.clone(), win, cx);
                return Ok(());
            }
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
                    matches!(&picker.page,Page::Source(t) if t.scope==scope && picker.continuation.as_ref().map_or(&t.id!=current,|next|t.id==next.source)),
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
                let revision = if let Some(next) = &picker.continuation {
                    ensure!(next.source == id, "Fil indisponible");
                    (next.source == next.original).then_some(next.revision)
                } else {
                    ensure!(
                        &id != current && !session.sources.threads.iter().any(|t| t.id == id),
                        "Fil déjà inclus"
                    );
                    ensure!(
                        matches!(&picker.page,Page::List(rows) if rows.iter().any(|row|row.id==id)),
                        "Fil indisponible"
                    );
                    None
                };
                picker.page = Page::Loading;
                self.history_queue.run(scope.clone(), cx, move |db| {
                    let transcript = db.transcript(&id)?;
                    ensure!(
                        revision.is_none_or(|revision| transcript.revision == revision),
                        "Fil modifié · rechargez la conversation"
                    );
                    Ok(Loaded::Source(transcript))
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
