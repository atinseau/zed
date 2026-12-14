//! Zed project tasks. Only the paired Mac can run an approved invocation.
use super::*;
use editor::ToOffset;
use futures::{SinkExt, StreamExt, channel::mpsc};
use serde::Deserialize;
use std::{path::Path, time::Duration};
use task::{TaskContext, TaskTemplates, VariableName as Var};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::oneshot,
};

pub(crate) struct Request {
    data: Vec<u8>,
    events: mpsc::Sender<Event>,
    stop: oneshot::Receiver<()>,
}

#[derive(Deserialize)]
struct Catalog {
    source: String,
    root: String,
    revision: String,
    shell: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Event {
    Catalog { catalog: Catalog },
    Status { status: String },
    Output { text: String },
    Exit { exit: i32 },
    Cancelled { cancelled: bool },
    Error { error: String },
}

impl Request {
    pub(crate) async fn exchange(
        mut self,
        stream: impl AsyncRead + AsyncWrite + Unpin,
    ) -> Result<Reply> {
        ensure!(self.data.len() <= 65536, "Tâche trop volumineuse");
        let catalog = self.data == b"\"catalog\"";
        let (mut reader, mut writer) = tokio::io::split(stream);
        tokio::time::timeout(Duration::from_secs(10), async {
            writer.write_u32(self.data.len() as u32).await?;
            writer.write_all(&self.data).await?;
            writer.flush().await
        })
        .await??;
        let receive = async {
            let mut left = 8 * 1024 * 1024usize;
            loop {
                let size = reader
                    .read_u32()
                    .await
                    .context("Connexion interrompue. Vérifiez la tâche sur le Mac.")?
                    as usize;
                ensure!(
                    size > 0 && size <= 1024 * 1024 && size <= left,
                    "Sortie trop longue"
                );
                left -= size;
                let mut bytes = vec![0; size];
                reader.read_exact(&mut bytes).await?;
                let event: Event = serde_json::from_slice(&bytes)?;
                ensure!(
                    !catalog || matches!(event, Event::Catalog { .. } | Event::Error { .. }),
                    "Catalogue de tâches invalide"
                );
                let done = !matches!(event, Event::Status { .. } | Event::Output { .. });
                self.events.send(event).await?;
                if done {
                    return anyhow::Ok(Reply::TaskComplete);
                }
            }
        };
        // Keep the frame reader alive across cancellation, including partial reads.
        tokio::pin!(receive);
        tokio::select! {
            result=&mut receive=>result,
            _=&mut self.stop=>{
                writer.write_all(b"x").await?;
                writer.flush().await?;
                tokio::time::timeout(Duration::from_secs(5),receive).await.context("Arrêt à vérifier sur le Mac")?
            },
            _=tokio::time::sleep(Duration::from_secs(710))=>anyhow::bail!("Délai dépassé. Vérifiez la tâche sur le Mac.")
        }
    }
}

#[derive(Clone)]
pub(super) struct Choice {
    pub label: String,
    pub command: String,
    pub directory: String,
    pub request: Vec<u8>,
    pub disabled: Option<String>,
    pub tags: Vec<String>,
    pub template: String,
    pub save: task::SaveStrategy,
}

#[derive(Default)]
pub(super) struct Jobs {
    pub id: Option<uuid::Uuid>,
    pub stop: Option<oneshot::Sender<()>>,
    pub loading: bool,
    pub choices: Vec<Choice>,
    pub selected: Option<Choice>,
    pub last: Option<Choice>,
    pub text: String,
    pub message: String,
    pub failed: bool,
    pub root: String,
    pub directory: String,
}

fn context(tab: Option<&Document>, root: &Path, cx: &App) -> TaskContext {
    let mut context = TaskContext {
        cwd: Some(root.into()),
        ..Default::default()
    };
    let vars = &mut context.task_variables;
    vars.insert(Var::WorktreeRoot, root.display().to_string());
    if let Some(tab) = tab.filter(|t| t.draft_title.is_none()) {
        let path = root.join(&tab.path);
        vars.insert(Var::File, path.display().to_string());
        vars.insert(Var::RelativeFile, tab.path.clone());
        let relative = parent(&tab.path);
        vars.insert(
            Var::RelativeDir,
            if relative.is_empty() { "." } else { relative }.to_owned(),
        );
        vars.insert(
            Var::Dirname,
            root.join(parent(&tab.path)).display().to_string(),
        );
        vars.insert(Var::Filename, leaf(&tab.path).to_owned());
        if let Some(stem) = path.file_stem() {
            vars.insert(Var::Stem, stem.to_string_lossy().into_owned());
        }
        let editor = tab.editor.read(cx);
        let multi = editor.buffer().read(cx).read(cx);
        let selection = editor.selections.newest_anchor();
        let text = tab.buffer.read(cx).text_snapshot();
        let point = text.offset_to_point(selection.start.to_offset(&multi).0);
        let snap = tab.buffer.read(cx).snapshot();
        if let Some(item) = snap.symbols_containing(point, None).last() {
            let name = item
                .name_ranges
                .last()
                .cloned()
                .unwrap_or(0..item.text.len());
            vars.insert(Var::Symbol, item.text[name].to_string());
        }
        vars.insert(Var::Row, (point.row + 1).to_string());
        vars.insert(Var::Column, (point.column + 1).to_string());
        let range = selection.start.to_offset(&multi).0..selection.end.to_offset(&multi).0;
        if !range.is_empty() && range.len() <= 8192 {
            let selected: String = text.text_for_range(range).collect();
            if !selected.trim().is_empty() {
                vars.insert(Var::SelectedText, selected);
            }
        }
        if let Some(lang) = tab.buffer.read(cx).language() {
            vars.insert(Var::Language, lang.name().to_string());
        }
    }
    context
}

fn choices(
    catalog: &Catalog,
    ctx: &TaskContext,
    toolchain: Option<&toolchains::Selection>,
) -> Result<Vec<Choice>> {
    let tasks: TaskTemplates =
        serde_json_lenient::from_str(&catalog.source).context("Vérifiez .zed/tasks.json")?;
    ensure!(tasks.0.len() <= 128, "Maximum de 128 tâches");
    let mut items = Vec::new();
    let mut budget = 2 * 1024 * 1024usize;
    for template in tasks.0 {
        let mut choice = Choice {
            label: template.label.clone(),
            template: template.label.clone(),
            tags: template.tags.clone(),
            save: template.save,
            command: template.command.clone(),
            directory: catalog.root.clone(),
            request: vec![],
            disabled: None,
        };
        if let Some(task) = template.resolve_task("duo", ctx) {
            let task = task.resolved;
            choice.label = task.full_label;
            choice.command = task.command_label;
            let shell = match task.shell {
                task::Shell::System => task::Shell::Program(catalog.shell.clone()),
                s => s,
            };
            let (program, args) = task::ShellBuilder::new(&shell, false)
                .non_interactive()
                .build_no_quote(task.command, &task.args);
            if let Some(cwd) = task.cwd {
                choice.directory = Path::new(&catalog.root).join(cwd).display().to_string();
            }
            let mut invocation = serde_json::json!({
                "program":program,"args":args,"cwd":choice.directory,"env":task.env,"revision":catalog.revision
            });
            if let Some(selected) = toolchain {
                invocation["toolchain"] = serde_json::to_value(selected)?;
            }
            choice.request = serde_json::to_vec(&invocation)?;
            ensure!(choice.request.len() <= budget, "Tâches trop volumineuses");
            budget -= choice.request.len();
            if choice.request.len() > 65536 {
                choice.disabled = Some("Tâche trop volumineuse".into());
            }
        } else {
            choice.disabled = Some("Contexte ou variable manquante".into());
        }
        if catalog.revision.is_empty() {
            choice.disabled = Some("Exécution via Ce Mac avec --tasks".into());
        }
        items.push(choice);
    }
    Ok(items)
}

impl Workspace {
    pub(super) fn show_jobs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Panel::Tasks;
        self.file_menu_open = false;
        self.menu_open = false;
        if self.wide_layout(window) {
            self.sidebar = true;
        } else {
            self.compact_panel = true;
            self.focus(window, cx);
        }
        window.dismiss_virtual_keyboard();
        cx.notify();
    }

    pub(super) fn open_jobs(
        &mut self,
        action: &zed_actions::Spawn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        self.show_jobs(window, cx);
        if self.jobs.id.is_some() {
            return;
        }
        self.jobs.selected = None;
        self.jobs.choices.clear();
        let Some(project) = self.project.clone() else {
            self.jobs.message = "Ouvrez un projet".into();
            return;
        };
        let selector = action.clone();
        let active = self
            .tabs
            .get(self.active)
            .map(|t| (t.editor.entity_id(), t.path.clone()));
        let id = uuid::Uuid::new_v4();
        self.jobs.id = Some(id);
        self.jobs.failed = false;
        self.jobs.loading = true;
        self.jobs.message = "Lecture de .zed/tasks.json…".into();
        let (tx, mut rx) = mpsc::channel(2);
        let (stop, token) = oneshot::channel();
        // Keep the catalogue request scoped to this project, even without a task runner.
        self.jobs.stop = Some(stop);
        let pin = match &project {
            Project::Server(r) => storage::pin(r, &self.settings),
            _ => None,
        };
        let job = cx.background_spawn(async move {
            if let Project::Server(ref server) = project
                && server.is_paired()
                && storage::tasks_enabled(server)
            {
                let request = Request {
                    data: serde_json::to_vec("catalog")?,
                    events: tx,
                    stop: token,
                };
                let Reply::TaskComplete =
                    storage::paired_request(server, ssh::PairedRequest::Tasks(request))?
                else {
                    anyhow::bail!("Vérifiez le jumelage");
                };
                match rx.next().await {
                    Some(Event::Catalog { catalog }) => return Ok(catalog),
                    Some(Event::Error { error }) => anyhow::bail!(error),
                    _ => anyhow::bail!("Catalogue indisponible"),
                }
            }
            let Reply::Document(source, ..) =
                storage::perform(&project, ".zed/tasks.json", &Operation::Read, pin)
                    .context("Impossible de lire .zed/tasks.json")?
            else {
                anyhow::bail!("Ouvrez un projet avec .zed/tasks.json");
            };
            ensure!(
                source.len() <= 131072,
                "Le fichier de tâches dépasse 128 Kio"
            );
            anyhow::Ok(Catalog {
                source,
                root: "/".to_owned(),
                shell: "/bin/sh".into(),
                revision: String::new(),
            })
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                if w.jobs.id != Some(id) {
                    return;
                }
                w.jobs.stop = None;
                w.jobs.id = None;
                w.jobs.loading = false;
                let parsed = result.and_then(|catalog| {
                    ensure!(
                        active
                            == w.tabs
                                .get(w.active)
                                .map(|t| (t.editor.entity_id(), t.path.clone())),
                        "Fichier actif modifié. Actualisez les tâches."
                    );
                    let root = Path::new(&catalog.root);
                    let mut ctx = context(w.tabs.get(w.active), root, cx);
                    let selected = w.python_environment();
                    if let Some(item) = &selected {
                        ctx.task_variables.insert(
                            Var::Custom("PYTHON_ACTIVE_ZED_TOOLCHAIN".into()),
                            item.toolchain(root).path.to_string(),
                        );
                    }
                    let list = choices(&catalog, &ctx, selected.as_ref())?;
                    if !catalog.revision.is_empty() {
                        w.jobs.root = catalog.root;
                    }
                    Ok(list)
                });
                match parsed {
                    Err(e) => {
                        w.jobs.failed = true;
                        w.jobs.message = format!("{e:#}");
                    }
                    Ok(list) => {
                        w.jobs.message = if list.is_empty() {
                            "Aucune tâche dans .zed/tasks.json".into()
                        } else {
                            w.python_environment().map_or_else(
                                || "Projet · .zed/tasks.json".into(),
                                |s| format!("Python {} · {}", s.version, s.directory),
                            )
                        };
                        w.jobs.selected = list
                            .iter()
                            .find(|t| match &selector {
                                zed_actions::Spawn::ByName { task_name, .. } => {
                                    t.template == *task_name || t.label == *task_name
                                }
                                zed_actions::Spawn::ByTag { task_tag, .. } => {
                                    t.tags.contains(task_tag)
                                }
                                _ => false,
                            })
                            .cloned();
                        w.jobs.choices = list;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn rerun_job(
        &mut self,
        action: &zed_actions::Rerun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        self.show_jobs(window, cx);
        if self.jobs.id.is_some() {
            return;
        }
        let Some(last) = self.jobs.last.clone() else {
            self.jobs.message = "Aucune tâche précédente".into();
            return;
        };
        if action.task_id.is_some() || action.allow_concurrent_runs == Some(true) {
            self.jobs.message =
                "Relance disponible pour la dernière tâche, sans concurrence.".into();
            return;
        }
        if action.reevaluate_context {
            self.open_jobs(
                &zed_actions::Spawn::ByName {
                    task_name: last.template,
                    reveal_target: None,
                },
                window,
                cx,
            );
        } else {
            self.jobs.selected = Some(last);
            self.jobs.message = "Relancer avec le contexte précédent".into();
        }
    }

    pub(super) fn job_needs_save(&self, choice: &Choice, cx: &App) -> bool {
        self.tabs.iter().enumerate().any(|(i, t)| {
            t.buffer.read(cx).is_dirty()
                && (choice.save == task::SaveStrategy::All
                    || (choice.save == task::SaveStrategy::Current && self.active == i))
        })
    }

    pub(super) fn confirm_job(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() || self.jobs.id.is_some() {
            return;
        }
        let Some(choice) = self.jobs.selected.as_ref().filter(|c| c.disabled.is_none()) else {
            return;
        };
        if !self.job_needs_save(choice, cx) {
            return self.run_job(cx);
        }
        if self
            .tabs
            .iter()
            .any(|t| t.path == ".zed/tasks.json" && t.buffer.read(cx).is_dirty())
        {
            self.jobs.message = "Enregistrez .zed/tasks.json puis actualisez les tâches.".into();
            cx.notify();
            return;
        }
        let all = choice.save == task::SaveStrategy::All;
        let editor = self.tabs.get(self.active).map(|t| t.editor.entity_id());
        if all {
            self.save_all(window, cx);
        } else {
            self.save(window, cx);
        }
        if !self.busy {
            return;
        }
        let id = uuid::Uuid::new_v4();
        self.jobs.id = Some(id);
        self.jobs.message = "Enregistrement avant exécution…".into();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let done = view.update(cx, |w, cx| {
                    if w.jobs.id != Some(id) {
                        return true;
                    }
                    if w.busy {
                        return false;
                    }
                    w.jobs.id = None;
                    if w.error
                        || w.form.is_some()
                        || w.panel != Panel::Tasks
                        || editor != w.tabs.get(w.active).map(|t| t.editor.entity_id())
                        || w.jobs
                            .selected
                            .as_ref()
                            .is_none_or(|c| w.job_needs_save(c, cx))
                    {
                        w.jobs.message =
                            "Tâche non lancée. Vérifiez l’enregistrement et le fichier actif."
                                .into();
                    } else {
                        w.run_job(cx);
                    }
                    cx.notify();
                    true
                });
                if done.ok() != Some(false) {
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn run_job(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() || self.jobs.id.is_some() {
            return;
        }
        let Some(choice) = self.jobs.selected.clone().filter(|c| c.disabled.is_none()) else {
            return;
        };
        let Some(Project::Server(remote)) = self.project.clone() else {
            return;
        };
        if !storage::tasks_enabled(&remote) {
            self.jobs.message = "Relancez mac-ssh.sh --tasks".into();
            cx.notify();
            return;
        }
        if self.job_needs_save(&choice, cx)
            || self
                .tabs
                .iter()
                .any(|t| t.path == ".zed/tasks.json" && t.buffer.read(cx).is_dirty())
        {
            self.jobs.message =
                "Enregistrez les fichiers concernés puis actualisez les tâches.".into();
            cx.notify();
            return;
        }
        let id = uuid::Uuid::new_v4();
        self.jobs.id = Some(id);
        self.jobs.failed = false;
        self.jobs.message = "Connexion au Mac…".into();
        self.jobs.text.clear();
        self.jobs.directory = choice.directory.clone();
        self.jobs.selected = None;
        self.jobs.choices.clear();
        self.jobs.last = Some(choice.clone());
        let (tx, mut rx) = mpsc::channel(16);
        let (stop, token) = oneshot::channel();
        self.jobs.stop = Some(stop);
        let job = cx.background_spawn(async move {
            let request = Request {
                data: choice.request,
                events: tx,
                stop: token,
            };
            let Reply::TaskComplete =
                storage::paired_request(&remote, ssh::PairedRequest::Tasks(request))?
            else {
                anyhow::bail!("Connexion non vérifiée");
            };
            anyhow::Ok(())
        });
        cx.spawn(async move |view, cx| {
            while let Some(event) = rx.next().await {
                if view
                    .update(cx, |w, cx| {
                        if w.jobs.id != Some(id) {
                            return false;
                        }
                        match event {
                            Event::Output { text } => w.jobs.text.push_str(&text),
                            Event::Status { status } => {
                                w.jobs.message = if status == "approval" {
                                    "À autoriser sur le Mac".into()
                                } else {
                                    "En cours sur Ce Mac".into()
                                }
                            }
                            Event::Error { error } => {
                                w.jobs.failed = true;
                                w.jobs.message = error;
                            }
                            Event::Cancelled { cancelled: true } => {
                                w.jobs.message = "Tâche arrêtée".into()
                            }
                            Event::Exit { exit } => {
                                w.jobs.failed = exit != 0;
                                w.jobs.message = if exit == 0 {
                                    "Terminée · code 0".into()
                                } else {
                                    format!("Échec · code {exit}")
                                };
                            }
                            _ => {
                                w.jobs.failed = true;
                                w.jobs.message = "Réponse inattendue".into();
                            }
                        }
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
            }
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                if w.jobs.id != Some(id) {
                    return;
                }
                if let Err(e) = result {
                    w.jobs.failed = true;
                    w.jobs.message = format!("{e:#}");
                }
                w.jobs.stop = None;
                w.jobs.id = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
