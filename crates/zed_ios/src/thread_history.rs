use super::*;
use crate::thread_store::{Filter, Store, Summary};
use futures::channel::oneshot;
use uuid::Uuid;

actions!(
    agent,
    [
        NewThread,
        ToggleNewThreadMenu,
        RenameSelectedThread,
        ArchiveSelectedThread,
        RemoveSelectedThread,
        OpenActiveThreadAsMarkdown,
        CopyThreadToClipboard,
        LoadThreadFromClipboard,
        ToggleOptionsMenu,
        CycleModeSelector
    ]
);
actions!(agents_sidebar, [ToggleThreadHistory]);

#[derive(Default)]
pub(super) struct Queue {
    tail: Option<oneshot::Receiver<()>>,
}

pub(super) fn database() -> std::path::PathBuf {
    #[cfg(target_env = "sim")]
    if let Ok(value) = std::env::var("ZED_IOS_RECOVERY_ID")
        && let Ok(id) = Uuid::parse_str(&value)
    {
        return storage::data().join(format!("qa-threads-{id}.sqlite"));
    }
    #[cfg(target_env = "sim")]
    if std::env::var_os("ZED_IOS_SMOKE").is_some() {
        return storage::data().join("qa-threads.sqlite");
    }
    storage::data().join("Agent.sqlite")
}
impl Queue {
    pub(super) fn run<T: Send + 'static>(
        &mut self,
        scope: String,
        cx: &mut Context<Workspace>,
        operation: impl FnOnce(Store) -> Result<T> + Send + 'static,
    ) -> gpui::Task<Result<T>> {
        let previous = self.tail.take();
        let (done, next) = oneshot::channel();
        self.tail = Some(next);
        cx.background_spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let result = Store::open(&database(), scope).and_then(operation);
            drop(done);
            result
        })
    }
}

pub(super) struct Library {
    token: Uuid,
    pub filter: Filter,
    pub rows: Vec<Summary>,
    pub loading: bool,
    pub error: String,
}

pub(super) enum Edit {
    Rename(String),
    Archive,
    KeepTool(Uuid),
    ForgetTool(Uuid),
    Remove,
}

impl Workspace {
    pub(super) fn agent_scope(&self) -> Result<String> {
        self.project
            .as_ref()
            .context("Ouvrez un projet")?
            .agent_scope(&self.settings)
    }

    pub(super) fn save_thread(&mut self, owner: gpui::EntityId, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.editor.entity_id() == owner) else {
            return;
        };
        let thread = &mut tab.thread;
        if thread.private || thread.record.turns.is_empty() {
            if thread.private {
                self.advance_queue(owner, cx);
            }
            return;
        }
        let Some(scope) = thread.namespace.clone() else {
            return;
        };
        // Only a review explicitly set aside by its owner is durable.
        if !thread.record.review.is_empty()
            && let Some(p) = thread.proposal.as_ref()
        {
            match p.review.checkpoint() {
                Ok(data) => thread.record.review = data,
                Err(error) => {
                    thread.failed = true;
                    self.message(format!("Revue non enregistrée · {error}"), true, cx);
                    return;
                }
            }
        }
        // An applied or rejected proposal can follow its summary before the
        // first write completes. Queue both in order, even if the tab closes.
        let mut record = thread.record.clone();
        let id = record.id.clone();
        record.revision += thread.writing as i64;
        thread.writing += 1;
        let job = self
            .history_queue
            .run(scope, cx, move |db| db.save(&record));
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                if let Some(tab) = w.tabs.iter_mut().find(|t| t.thread.record.id == id) {
                    let thread = &mut tab.thread;
                    thread.writing -= 1;
                    thread.failed = result.is_err();
                    if result.is_ok() {
                        thread.record.revision += 1;
                        w.advance_queue(owner, cx);
                    } else {
                        thread.queue.pause("Conversation non enregistrée");
                    }
                    cx.notify();
                }
                if result.is_err() {
                    w.message(
                        "Conversation non enregistrée. Réessayez depuis Agent.",
                        true,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(super) fn current_filter(&self) -> Filter {
        self.tabs
            .get(self.active)
            .and_then(|t| t.thread.library.as_ref())
            .map(|s| s.filter.clone())
            .unwrap_or_default()
    }

    pub(super) fn browse_threads(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.read_history(filter, None, cx);
    }

    pub(super) fn resume_thread(&mut self, id: String, cx: &mut Context<Self>) {
        self.read_history(self.current_filter(), Some(id), cx);
    }

    fn read_history(&mut self, filter: Filter, id: Option<String>, cx: &mut Context<Self>) {
        let scope = match self.agent_scope() {
            Ok(scope) => scope,
            Err(e) => return self.message(e.to_string(), true, cx),
        };
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.thread.queue.first().is_some() {
            return self.message(
                "Terminez ou videz la file avant de changer de conversation.",
                true,
                cx,
            );
        }
        if tab.thread.pending.is_some()
            || tab.thread.proposal.is_some()
            || tab.thread.writing != 0
            || tab.thread.failed
        {
            return self.message(
                "Terminez la conversation en cours ou réessayez l’enregistrement.",
                true,
                cx,
            );
        }
        let token = Uuid::new_v4();
        tab.thread.menu = None;
        tab.thread.library = Some(Library {
            token,
            filter: filter.clone(),
            rows: vec![],
            loading: true,
            error: String::new(),
        });
        let job = self.history_queue.run(scope.clone(), cx, move |db| {
            if let Some(id) = id {
                Ok((vec![], Some(db.get(&id)?)))
            } else {
                Ok((db.list(&filter)?, None))
            }
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                let Some(index) = w
                    .tabs
                    .iter()
                    .position(|t| t.thread.library.as_ref().is_some_and(|s| s.token == token))
                else {
                    return;
                };
                let outcome = result.and_then(|(rows, record)| {
                    ensure!(w.agent_scope()? == scope, "Contexte modifié");
                    if let Some(ref r) = record
                        && let Some((_, tab)) = w
                            .tabs
                            .iter()
                            .enumerate()
                            .find(|(i, t)| *i != index && t.thread.record.id == r.id)
                    {
                        anyhow::bail!("Déjà ouverte dans {}", tab.path);
                    }
                    Ok((rows, record))
                });
                let thread = &mut w.tabs[index].thread;
                let Some(library) = thread.library.as_mut() else {
                    return;
                };
                library.loading = false;
                match outcome {
                    Ok((_, Some(record))) => {
                        *thread = agent::Thread {
                            record,
                            namespace: Some(scope),
                            ..Default::default()
                        }
                    }
                    Ok((rows, None)) => library.rows = rows,
                    Err(error) => library.error = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn change_thread(
        &mut self,
        id: &str,
        edit: Edit,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let scope = self.agent_scope()?;
        let tab = self
            .tabs
            .get_mut(self.active)
            .context("Ouvrez un fichier")?;
        let thread = &mut tab.thread;
        ensure!(
            thread.namespace.as_ref() == Some(&scope)
                && thread.record.id == id
                && thread.record.revision > 0
                && thread.library.is_none()
                && thread.writing == 0
                && !thread.failed
                && thread.pending.is_none()
                && thread.proposal.is_none(),
            "Conversation indisponible"
        );
        let mut record = thread.record.clone();
        let remove = matches!(edit, Edit::Remove);
        let tool_edit = matches!(edit, Edit::KeepTool(_) | Edit::ForgetTool(_));
        let mut forgotten = None;
        match edit {
            Edit::Rename(name) => record.title = name,
            Edit::Archive => record.archived = !record.archived,
            Edit::KeepTool(id) => {
                ensure!(!thread.private, "Conversation temporaire");
                let access = thread
                    .activity
                    .iter()
                    .find(|a| a.id == id)
                    .context("Résultat périmé")?;
                record.keep_tool(access)?;
            }
            Edit::ForgetTool(id) => {
                record.forget_tool(id)?;
                forgotten = Some(id);
            }
            Edit::Remove => {}
        }
        thread.menu = None;
        thread.writing += 1;
        let key = record.id.clone();
        let job = self.history_queue.run(scope, cx, move |db| {
            if remove {
                db.remove(&record)?;
                return Ok(None);
            }
            db.save(&record)?;
            record.revision += 1;
            Ok(Some(record))
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                if let Some(tab) = w.tabs.iter_mut().find(|t| t.thread.record.id == key) {
                    tab.thread.writing -= 1;
                    match result {
                        Ok(Some(record)) => {
                            tab.thread.record = record;
                            if let Some(id) = forgotten
                                && !tab.thread.activity.iter().any(|a| a.id == id)
                                && let Some(output) = tab.thread.output.as_mut()
                            {
                                output.drop_saved_tool(id, cx);
                            }
                        }
                        Ok(None) => tab.thread = Default::default(),
                        Err(error) => {
                            if tool_edit && let Some(o) = tab.thread.output.as_mut() {
                                o.save_error = Some(error.to_string());
                            } else {
                                tab.thread.error = error.to_string();
                            }
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    pub(super) fn thread_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() {
            return;
        }
        if command == "thread-new-menu" {
            return self.toggle_thread_menu(agent::ThreadMenu::New, window, cx);
        }
        if command == "thread-summary" {
            let Some(id) = self
                .tabs
                .get(self.active)
                .map(|tab| tab.thread.record.id.clone())
            else {
                return;
            };
            return self.continue_thread(id, window, cx);
        }
        if command == "thread-import" {
            return self.import_clipboard(window, cx);
        }
        if command == "thread-options" {
            return self.toggle_thread_options(window, cx);
        }
        if command == "thread-markdown" {
            return self.open_thread_markdown(window, cx);
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            self.message("Ouvrez un fichier pour utiliser l’agent.", true, cx);
            return;
        };
        self.panel = Panel::Agent;
        self.sidebar = true;
        self.compact_panel = true;
        self.menu_open = false;
        self.file_menu_open = false;
        let thread = &mut tab.thread;
        if thread.writing > 0 || thread.pending.is_some() || thread.proposal.is_some() {
            return self.message("Terminez la demande en cours.", true, cx);
        }
        if thread.queue.first().is_some()
            && matches!(
                command,
                "thread-new"
                    | "thread-private"
                    | "thread-archive"
                    | "thread-delete"
                    | "thread-filter"
                    | "thread-history"
            )
        {
            thread.menu = None;
            thread.queue.expanded = true;
            return self.message(
                "Terminez ou videz la file avant de changer de conversation.",
                true,
                cx,
            );
        }
        if thread.failed && !matches!(command, "thread-copy" | "thread-json") {
            return self.message("Réessayez l’enregistrement dans Agent.", true, cx);
        }
        thread.output = None;
        thread.menu = None;
        thread.confirm_forget = false;
        let record = &thread.record;
        let id = record.id.clone();
        let title = record.title.clone();
        match command {
            "thread-new" | "thread-private" => {
                if !self.busy {
                    self.notice.clear();
                    self.error = false;
                }
                *thread = agent::Thread {
                    private: command == "thread-private",
                    ..Default::default()
                }
            }
            "thread-history" => {
                if thread.library.take().is_none() {
                    self.browse_threads(Filter::default(), cx)
                }
            }
            "thread-filter" => {
                let filter = self.current_filter();
                if self.tabs[self.active].thread.library.is_none() {
                    self.browse_threads(filter.clone(), cx);
                }
                self.present(Form::ThreadFilter(filter.query), window, cx);
                return;
            }
            _ if record.turns.is_empty() || thread.library.is_some() => {
                return self.message("Sélectionnez une conversation.", true, cx);
            }
            "thread-copy" => {
                self.copy_shared_thread(cx);
            }
            "thread-json" => match record.export_json() {
                Ok(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.message("Conversation copiée en JSON", false, cx);
                }
                Err(error) => self.message(error.to_string(), true, cx),
            },
            _ if thread.private => return self.message("Conversation temporaire", true, cx),
            "thread-name" => return self.present(Form::ThreadName(id, title), window, cx),
            "thread-delete" => return self.present(Form::ThreadDelete(id, title), window, cx),
            "thread-archive" => {
                if let Err(error) = self.change_thread(&id, Edit::Archive, cx) {
                    self.message(error.to_string(), true, cx)
                }
            }
            _ => return,
        }
        self.focus(window, cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
    }
}
