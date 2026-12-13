//! Zed launch scenarios. The paired Mac owns the adapter and the child process.
use super::*;
use editor::ToOffset;
use futures::{SinkExt, StreamExt, channel::mpsc};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc as controls,
};

pub(crate) struct Request {
    data: Vec<u8>,
    events: mpsc::Sender<Event>,
    commands: controls::Receiver<Value>,
}

async fn send(writer: &mut (impl AsyncWrite + Unpin), data: &[u8]) -> Result<()> {
    ensure!(data.len() <= 65536, "Requête LLDB trop longue");
    writer.write_u32(data.len() as u32).await?;
    writer.write_all(data).await?;
    writer.flush().await?;
    Ok(())
}

impl Request {
    pub(crate) async fn exchange(
        mut self,
        stream: impl AsyncRead + AsyncWrite + Unpin,
    ) -> Result<Reply> {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let write = async {
            send(&mut writer, &self.data).await?;
            while let Some(cmd) = self.commands.recv().await {
                send(&mut writer, &serde_json::to_vec(&cmd)?).await?;
            }
            anyhow::Ok(Reply::DebugComplete)
        };
        let read = async {
            loop {
                let size = reader
                    .read_u32()
                    .await
                    .context("Connexion LLDB interrompue")? as usize;
                ensure!((1..=1048576).contains(&size), "Réponse LLDB incorrecte");
                let mut bytes = vec![0; size];
                reader.read_exact(&mut bytes).await?;
                let event: Event = serde_json::from_slice(&bytes)?;
                let done = matches!(
                    event,
                    Event::Stopped | Event::Finished { .. } | Event::Error { .. }
                );
                self.events.send(event).await?;
                if done {
                    return anyhow::Ok(Reply::DebugComplete);
                }
            }
        };
        tokio::select! {
            result=write=>result,
            result=read=>result,
            _=tokio::time::sleep(std::time::Duration::from_secs(1810))=>anyhow::bail!("Délai LLDB dépassé")
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Variable {
    pub name: String,
    pub value: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(rename = "ref")]
    pub reference: u64,
}
#[derive(Deserialize)]
pub(super) struct Frame {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
}
#[derive(Deserialize)]
pub(super) struct Thread {
    pub id: u64,
    pub name: String,
}
#[derive(Deserialize)]
pub(super) struct Snapshot {
    pub epoch: u64,
    pub thread: u64,
    pub frame: u64,
    pub frames: Vec<Frame>,
    pub threads: Vec<Thread>,
    pub variables: Vec<Variable>,
    pub reason: String,
}
impl Snapshot {
    pub fn location(&self) -> Option<&Frame> {
        self.frames.iter().find(|f| f.id == self.frame)
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Event {
    Pending,
    Running,
    Snapshot(Snapshot),
    Children {
        #[serde(rename = "ref")]
        reference: u64,
        variables: Vec<Variable>,
    },
    Output {
        text: String,
    },
    Notice {
        text: String,
    },
    Updated,
    Finished {
        code: i32,
    },
    Stopped,
    Error {
        text: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    request: String,
    program: String,
    cwd: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default, alias = "stopOnEntry")]
    stop_on_entry: bool,
}
pub(super) struct Choice {
    pub name: String,
    pub detail: String,
    pub launch: Option<Value>,
}
fn choices(source: &str) -> Result<Vec<Choice>> {
    ensure!(source.len() <= 131072, "Configuration supérieure à 128 Kio");
    let file = serde_json_lenient::from_str::<task::DebugTaskFile>(source)
        .context("Vérifiez .zed/debug.json")?;
    ensure!(!file.0.is_empty(), "Aucun scénario dans .zed/debug.json");
    let revision = format!("{:x}", Sha256::digest(source.as_bytes()));
    let mut list = Vec::new();
    for scenario in file.0 {
        let name = scenario.label.to_string();
        let choice = match launch(scenario, &revision) {
            Ok((detail, data)) => Choice {
                name,
                detail,
                launch: Some(data),
            },
            Err(e) => Choice {
                name,
                detail: format!("{e:#}"),
                launch: None,
            },
        };
        list.push(choice);
    }
    Ok(list)
}

fn launch(scenario: task::DebugScenario, revision: &str) -> Result<(String, Value)> {
    ensure!(
        scenario.adapter.as_ref() == "LLDB",
        "Adaptateur {} indisponible sur Duo",
        scenario.adapter
    );
    ensure!(
        scenario.build.is_none() && scenario.tcp_connection.is_none(),
        "Compilation intégrée et TCP indisponibles"
    );
    let cfg: Launch =
        serde_json::from_value(scenario.config).context("Options LLDB incompatibles")?;
    ensure!(
        cfg.request == "launch" && !cfg.program.is_empty(),
        "Scénario de lancement requis"
    );
    let data = json!({
        "revision":revision,
        "program":cfg.program,
        "cwd":cfg.cwd.as_deref().unwrap_or("$ZED_WORKTREE_ROOT"),
        "args":cfg.args,
        "env":cfg.env,
        "entry":cfg.stop_on_entry
    });
    Ok((cfg.program, data))
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Tab {
    #[default]
    Locals,
    Stack,
    Threads,
    Console,
    Points,
}

#[derive(Default)]
pub(super) struct State {
    pub id: Option<uuid::Uuid>,
    pub choices: Vec<Choice>,
    pub tx: Option<controls::Sender<Value>>,
    pub ready: bool,
    pub running: bool,
    pub message: String,
    pub failed: bool,
    pub output: String,
    pub snapshot: Option<Snapshot>,
    pub epoch: u64,
    pub children: BTreeMap<u64, Vec<Variable>>,
    pub tab: Tab,
    pub points: BTreeMap<String, BTreeSet<u32>>,
}
impl State {
    fn event(&mut self, event: Event) {
        match event {
            Event::Pending => self.message = "À autoriser sur le Mac".into(),
            Event::Running => {
                self.running = true;
                self.snapshot = None;
                self.children.clear();
                self.message = "En cours sur Ce Mac".into();
            }
            Event::Snapshot(s) => {
                self.running = false;
                if self.epoch != s.epoch && self.tab == Tab::Console {
                    self.tab = Tab::Locals
                }
                self.epoch = s.epoch;
                self.message = match s.reason.as_str() {
                    "breakpoint" => "Point d’arrêt".into(),
                    "step" => "Pas à pas".into(),
                    _ => format!("Suspendu · {}", s.reason),
                };
                self.snapshot = Some(s);
                self.children.clear();
            }
            Event::Children {
                reference,
                variables,
            } => {
                if self.children.len() < 96 {
                    self.children.insert(reference, variables);
                } else {
                    self.message = "Refermez une variable".into();
                }
            }
            Event::Output { text } => {
                if self.output.len() < 2097152 {
                    self.output.push_str(&text)
                }
            }
            Event::Notice { text } => self.message = text,
            Event::Updated => self.message = "Points d’arrêt actualisés".into(),
            Event::Stopped => self.message = "Arrêté".into(),
            Event::Finished { code } => {
                self.failed = code != 0;
                self.message = format!("Terminé · code {code}");
                self.tab = Tab::Console;
            }
            Event::Error { text } => {
                self.failed = true;
                self.message = text;
            }
        }
    }
    pub fn visible_tab(&self) -> Tab {
        if self.snapshot.is_none() && self.tab != Tab::Console {
            Tab::Points
        } else {
            self.tab
        }
    }
    pub fn control(&mut self, op: &str, key: u64, cx: &mut Context<Workspace>) {
        let available = match op {
            "pause" => self.running,
            "points" | "stop" => true,
            _ => self.snapshot.is_some(),
        };
        if !available {
            return;
        }
        if op == "children" && self.children.remove(&key).is_some() {
            cx.notify();
            return;
        }
        let Some(tx) = &self.tx else { return };
        let mut cmd = json!({"epoch":self.epoch,"op":op,"id":key});
        if op == "points" {
            cmd["points"] = json!(self.points)
        }
        if tx.try_send(cmd).is_err() {
            self.message = "Commande non transmise. Réessayez.".into()
        } else if op == "stop" {
            self.message = "Arrêt demandé…".into()
        }
        cx.notify();
    }
}

impl Workspace {
    pub(super) fn debug_line(&self, cx: &App) -> Option<(String, u32)> {
        let tab = self.tabs.get(self.active)?;
        let editor = tab.editor.read(cx);
        let multi = editor.buffer().read(cx).read(cx);
        let offset = editor.selections.newest_anchor().head().to_offset(&multi).0;
        let line = tab
            .buffer
            .read(cx)
            .text_snapshot()
            .offset_to_point(offset)
            .row
            + 1;
        Some((tab.path.clone(), line))
    }
    pub(super) fn toggle_point(&mut self, path: String, line: u32, cx: &mut Context<Self>) {
        let lines = self.debug.points.entry(path.clone()).or_default();
        let added = lines.insert(line);
        if !added {
            lines.remove(&line);
        }
        if lines.is_empty() {
            self.debug.points.remove(&path);
        }
        self.debug.control("points", 0, cx);
        self.message(
            format!(
                "{} · {}:{line}",
                if added {
                    "Point ajouté"
                } else {
                    "Point retiré"
                },
                leaf(&path)
            ),
            false,
            cx,
        );
        cx.notify()
    }
    pub(super) fn open_debug(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        self.panel = Panel::Debug;
        self.menu_open = false;
        self.file_menu_open = false;
        if self.wide_layout(window) {
            self.sidebar = true
        } else {
            self.compact_panel = true
        }
        window.dismiss_virtual_keyboard();
        cx.notify();
        if self.debug.id.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            self.debug.message = "Ouvrez un projet".into();
            return;
        };
        self.debug.ready =
            matches!(&project,Project::Server(server) if storage::debug_enabled(server));
        let pin = match &project {
            Project::Server(r) => storage::pin(r, &self.settings),
            _ => None,
        };
        let id = uuid::Uuid::new_v4();
        self.debug.id = Some(id);
        self.debug.choices.clear();
        self.debug.failed = false;
        self.debug.message = "Lecture de .zed/debug.json…".into();
        let job = cx.background_spawn(async move {
            let Reply::Document(source, ..) =
                storage::perform(&project, ".zed/debug.json", &Operation::Read, pin)
                    .context("Ajoutez .zed/debug.json au projet")?
            else {
                anyhow::bail!("Impossible de lire .zed/debug.json")
            };
            choices(&source)
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                if w.debug.id != Some(id) {
                    return;
                }
                w.debug.id = None;
                match result {
                    Ok(list) => {
                        w.debug.choices = list;
                        w.debug.message = if w.debug.ready {
                            "Choisissez un scénario".into()
                        } else {
                            "Lecture seule · utilisez Ce Mac avec --debug".into()
                        };
                    }
                    Err(e) => {
                        w.debug.failed = true;
                        w.debug.message = format!("{e:#}");
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn debug_start(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.debug.id.is_some() || !self.debug.ready || self.busy || self.form.is_some() {
            return;
        }
        let Some(Project::Server(remote)) = self.project.clone() else {
            return;
        };
        let Some(mut req) = self.debug.choices.get(index).and_then(|c| c.launch.clone()) else {
            return;
        };
        if self.tabs.iter().any(|t| t.buffer.read(cx).is_dirty()) {
            self.debug.message = "Enregistrez les modifications avant le débogage.".into();
            cx.notify();
            return;
        }
        req["breakpoints"] = json!(self.debug.points);
        let (tx, commands) = controls::channel(16);
        let (events, mut rx) = mpsc::channel(16);
        let id = uuid::Uuid::new_v4();
        self.debug.tx = Some(tx);
        self.debug.id = Some(id);
        self.debug.output.clear();
        self.debug.message = "Connexion à LLDB…".into();
        self.debug.tab = Tab::Locals;
        self.debug.failed = false;
        self.debug.epoch = 0;
        let job = cx.background_spawn(async move {
            let request = Request {
                data: serde_json::to_vec(&req)?,
                events,
                commands,
            };
            let Reply::DebugComplete =
                storage::paired_request(&remote, ssh::PairedRequest::Debug(request))?
            else {
                anyhow::bail!("Profil Ce Mac non vérifié")
            };
            anyhow::Ok(())
        });
        cx.spawn(async move |view, cx| {
            while let Some(event) = rx.next().await {
                if !view
                    .update(cx, |w, cx| {
                        if w.debug.id != Some(id) {
                            return false;
                        }
                        w.debug.event(event);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let result = job.await;
            let _ = view.update(cx, |w, cx| {
                if w.debug.id != Some(id) {
                    return;
                }
                w.debug.tx = None;
                w.debug.id = None;
                w.debug.running = false;
                w.debug.snapshot = None;
                w.debug.children.clear();
                if let Err(e) = result {
                    w.debug.failed = true;
                    w.debug.message = format!("{e:#}")
                }
                cx.notify();
            });
        })
        .detach()
    }
}
