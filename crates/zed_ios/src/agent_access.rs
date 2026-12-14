//! One-shot read previews for an agent request. The model cannot invoke the
//! storage layer directly. Approval sends the displayed snapshot without rereading.
use super::*;
use crate::agent_search::Search;
use crate::agent_tools::{self, Query};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::oneshot;
enum Preview {
    Text(String, &'static str),
    Matches(Search, crate::project_search::Report),
}
struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
use uuid::Uuid;

actions!(agent, [AllowOnce, RejectOnce]);

pub(super) use crate::thread_store::Access;
impl Access {
    pub fn visible(&self) -> std::borrow::Cow<'_, str> {
        match (&self.shared, self.open) {
            (Some(content), true) => {
                let mut text = format!("{}\n", self.title);
                match self.tool.as_str() {
                    "grep"
                        if let Some((heading, parts)) =
                            crate::agent_search::grep_sections(content) =>
                    {
                        text.push_str(&format!("\n{heading}"));
                        for part in parts {
                            text.push_str(&format!(
                                "\n{} · {}\n{}",
                                part.path, part.location, part.code
                            ));
                        }
                    }
                    "read_file" => {
                        for line in content.lines() {
                            text.push('\n');
                            if let Some((n, code)) = line.split_once('\t') {
                                text.push_str(n.trim());
                                text.push_str(" │ ");
                                text.push_str(code);
                            } else {
                                text.push_str(line);
                            }
                        }
                    }
                    _ => {
                        text.push('\n');
                        text.push_str(content);
                    }
                }
                text.into()
            }
            _ => self.title.as_str().into(),
        }
    }
}

pub(super) struct Permission {
    pub id: Uuid,
    pub query: Query,
    pub state: State,
    reply: oneshot::Sender<(Option<String>, Option<String>)>,
    cancel: Cancel,
    links: Vec<crate::agent_search::Link>,
}
pub(super) enum State {
    Waiting,
    Loading,
    Ready {
        content: String,
        source: &'static str,
    },
    Failed(String),
}
impl Permission {
    pub fn new(query: Query, reply: oneshot::Sender<(Option<String>, Option<String>)>) -> Self {
        Self {
            id: Uuid::new_v4(),
            query,
            state: State::Waiting,
            cancel: Cancel(Default::default()),
            links: Vec::new(),
            reply,
        }
    }
}

pub(super) fn read(
    project: &Project,
    query: &Query,
    pin: Option<String>,
    draft: Option<String>,
) -> Result<(String, &'static str)> {
    let path = query.path();
    storage::validate(path)?;
    ensure!(
        agent_tools::permitted(path) || (path.is_empty() && matches!(query, Query::List { .. })),
        "Chemin non autorisé"
    );
    match query {
        Query::Search(_) => anyhow::bail!("Recherche de projet attendue"),
        Query::List { .. } => {
            let Reply::Entries(entries) = storage::perform(project, path, &Operation::List, pin)?
            else {
                anyhow::bail!("Dossier inaccessible ou hôte non vérifié")
            };
            Ok((
                agent_tools::listing(entries.into_iter().map(|e| (e.name, e.folder)))?,
                "Dossier",
            ))
        }
        Query::Read { start, end, .. } => {
            let (text, source) = if let Some(draft) = draft {
                (draft, "Onglet ouvert")
            } else {
                let Reply::Document(text, ..) =
                    storage::perform(project, path, &Operation::Read, pin)?
                else {
                    anyhow::bail!("Document inaccessible ou hôte non vérifié")
                };
                (text, "Fichier enregistré")
            };
            Ok((agent_tools::lines(&text, *start, *end)?, source))
        }
    }
}

impl Workspace {
    pub(super) fn toggle_exploration(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active).map(|t| &mut t.thread)
            && t.pending.is_none()
            && t.proposal.is_none()
            && !t.record.archived
            && t.library.is_none()
        {
            t.explore = !t.explore;
            t.options = false;
            cx.notify();
        }
    }

    fn active_permission(&self, id: Uuid) -> Option<&Permission> {
        let p = self.tabs.get(self.active)?.thread.pending.as_ref()?;
        p.permission.as_ref().filter(|a| a.id == id)
    }

    fn check_tool_scope(&self, id: Uuid) -> Result<()> {
        ensure!(
            self.form.is_none() && !self.busy && self.panel == Panel::Agent,
            "Projet occupé"
        );
        let p = self
            .tabs
            .get(self.active)
            .and_then(|t| t.thread.pending.as_ref())
            .context("Demande expirée")?;
        ensure!(
            self.active_permission(id).is_some() && p.scope.as_ref() == Some(&self.agent_scope()?),
            "Projet ou modèle modifié"
        );
        Ok(())
    }

    pub(super) fn preview_tool(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.check_tool_scope(id).is_err() {
            return;
        }
        let Some(permission) = self.active_permission(id) else {
            return;
        };
        if !matches!(permission.state, State::Waiting | State::Failed(_)) {
            return;
        }
        let query = permission.query.clone();
        let cancel = permission.cancel.0.clone();
        let token = cancel.clone();
        let buffers = if matches!(query, Query::Search(Search::Grep(_))) {
            self.tabs
                .iter()
                .filter(|t| agent_tools::permitted(&t.path))
                .map(|t| (t.path.clone(), t.editor.read(cx).text(cx)))
                .collect()
        } else {
            Default::default()
        };
        let html = self.market.html.as_ref().map(|s| s.language.clone());
        let Some(project) = self.project.clone() else {
            return;
        };
        let draft = match &query {
            Query::Read { path, .. } => self
                .tabs
                .iter()
                .find(|t| &t.path == path)
                .map(|t| t.editor.read(cx).text(cx)),
            _ => None,
        };
        let settings = self.settings.snapshot();
        if let Some(permission) = self.tabs[self.active]
            .thread
            .pending
            .as_mut()
            .and_then(|p| p.permission.as_mut())
        {
            permission.state = State::Loading;
        }
        cx.notify();
        let task = cx.background_spawn(async move {
            let pin = match &project {
                Project::Local(_) => None,
                Project::Server(server) => storage::pin(server, &settings),
            };
            if let Query::Search(search) = query {
                let plan = search.plan(project.name(), buffers, token)?;
                let Reply::Matches(report) =
                    storage::perform(&project, "", &Operation::Search(Arc::new(plan)), pin)?
                else {
                    anyhow::bail!("Projet ou connexion non vérifié");
                };
                Ok(Preview::Matches(search, report))
            } else {
                read(&project, &query, pin, draft).map(|(s, source)| Preview::Text(s, source))
            }
        });
        cx.spawn(async move |view, cx| {
            let result = match task.await {
                Ok(Preview::Text(s, source)) => Ok((s, source, Vec::new())),
                Ok(Preview::Matches(search, report)) => {
                    let source = match &search {
                        Search::Find(_) => "Chemins",
                        Search::Grep(_) => "Code et onglets ouverts",
                    };
                    search
                        .render(report, html, cancel, cx)
                        .await
                        .map(|(s, links)| (s, source, links))
                }
                Err(error) => Err(error),
            };
            let _ = view.update(cx, |w, cx| {
                if let Some(a) = w
                    .tabs
                    .iter_mut()
                    .filter_map(|t| t.thread.pending.as_mut()?.permission.as_mut())
                    .find(|a| a.id == id)
                {
                    a.state = match result {
                        Ok((content, source, links)) => {
                            a.links = links;
                            State::Ready { content, source }
                        }
                        Err(error) => State::Failed(error.to_string()),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn decide_tool(&mut self, id: Uuid, share: bool, cx: &mut Context<Self>) {
        if self.active_permission(id).is_none() {
            return;
        }
        if share && self.check_tool_scope(id).is_err() {
            self.message(
                "Projet ou modèle indisponible. Arrêtez la demande.",
                true,
                cx,
            );
            return;
        }
        let steer = self.steer_for_tool(cx);
        let thread = &mut self.tabs[self.active].thread;
        let Some(p) = thread.pending.as_mut() else {
            return;
        };
        let Some(a) = p.permission.as_ref() else {
            return;
        };
        if share && !matches!(a.state, State::Ready { .. }) {
            return;
        }
        let Some(a) = p.permission.take() else { return };
        let tool = match &a.query {
            Query::List { .. } => "list_directory",
            Query::Read { .. } => "read_file",
            Query::Search(Search::Grep(_)) => "grep",
            Query::Search(Search::Find(_)) => "find_path",
        };
        let (decision, title) = match a.state {
            State::Ready { content, source } if share => (
                Some(content),
                format!("Partagé · {tool} · {source}\n{}", a.query.label()),
            ),
            _ => (None, format!("Refusé · {tool}\n{}", a.query.label())),
        };
        if a.reply
            .send((
                decision.clone(),
                steer.as_ref().map(|(_, text)| text.clone()),
            ))
            .is_ok()
        {
            if let Some((id, text)) = steer {
                thread.queue.remove(id);
                p.prompt.push_str("\n\n");
                p.prompt.push_str(&text);
                if let Some(entry) = &mut p.queued {
                    entry.text.clone_from(&p.prompt);
                }
            }
            if share {
                thread.links.extend(a.links);
            }
            thread.activity.push(Access {
                id: a.id,
                turn: thread.record.turns.len(),
                title,
                tool: tool.to_owned(),
                slot: thread.activity.len(),
                shared: decision,
                open: false,
            });
        }
        cx.notify();
    }
}
