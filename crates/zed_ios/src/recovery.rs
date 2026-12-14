//! Private per-document checkpoints. Never replay a write to the original project.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

fn directory() -> PathBuf {
    #[cfg(target_env = "sim")]
    if let Ok(id) = std::env::var("ZED_IOS_RECOVERY_ID")
        && let Ok(id) = Uuid::parse_str(&id)
    {
        return storage::data().join(format!("qa-recovery-{id}"));
    }
    storage::data().join("Drafts")
}

pub(super) fn previous() -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(directory()) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        result => result?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path.extension().is_some_and(|ext| ext == "json")
            && path
                .file_stem()
                .and_then(|id| id.to_str())
                .is_some_and(|id| Uuid::parse_str(id).is_ok())
        {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    path: String,
    remote: bool,
    text: String,
}

enum Change {
    Write(Box<language::TextBufferSnapshot>, String, LineEndings, bool),
    Clear,
}

impl Change {
    fn apply(self, file: &Path) -> Result<()> {
        match self {
            Self::Write(snapshot, path, ending, remote) => {
                let text = snapshot.text();
                let text = match ending {
                    LineEndings::Cr => text.replace('\n', "\r"),
                    LineEndings::CrLf => text.replace('\n', "\r\n"),
                    LineEndings::Lf | LineEndings::Mixed => text,
                };
                let bytes = serde_json::to_vec(&Record {
                    version: 1,
                    path,
                    remote,
                    text,
                })?;
                fs::create_dir_all(file.parent().context("Dossier de reprise absent")?)?;
                storage::atomic(file, &bytes)?;
            }
            Self::Clear => match fs::remove_file(file) {
                Err(err) if err.kind() == ErrorKind::NotFound => (),
                result => result?,
            },
        }
        Ok(())
    }
}

#[derive(Default)]
struct Queue {
    pending: Option<Change>,
    running: bool,
}

pub(super) struct Journal {
    file: PathBuf,
    queue: Arc<Mutex<Queue>>,
}

impl Default for Journal {
    fn default() -> Self {
        Self {
            file: directory().join(format!("{}.json", Uuid::new_v4())),
            queue: Default::default(),
        }
    }
}

impl Document {
    // One writer per tab. Edits replace the pending snapshot, including when a
    // save finishes or an undo returns to the saved version during an fsync.
    pub(super) fn checkpoint(&self, remote: bool, cx: &mut Context<Workspace>) {
        #[cfg(target_env = "sim")]
        if std::env::var_os("ZED_IOS_SMOKE").is_some()
            || std::env::var_os("ZED_IOS_MARKET_CHECK").is_some()
        {
            return;
        }
        // A thread can be private. Do not write its draft to recovery.
        if self.draft_title.is_some() {
            return;
        }
        let change = if self.dirty {
            Change::Write(
                Box::new(self.buffer.read(cx).text_snapshot()),
                self.path.clone(),
                self.line_endings,
                remote,
            )
        } else {
            Change::Clear
        };
        let queue = self.journal.queue.clone();
        {
            let mut state = queue.lock().unwrap_or_else(|e| e.into_inner());
            state.pending = Some(change);
            if state.running {
                return;
            }
            state.running = true;
        }
        let file = self.journal.file.clone();
        let job = cx.background_spawn(async move {
            let mut result = Ok(());
            loop {
                let change = {
                    let mut state = queue.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(change) = state.pending.take() else {
                        state.running = false;
                        break;
                    };
                    change
                };
                result = change.apply(&file);
            }
            result
        });
        cx.spawn(async move |workspace, cx| {
            if let Err(error) = job.await {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.message(format!("Brouillon non synchronisé · {error}"), true, cx);
                });
            }
        })
        .detach();
    }
}

fn copy_record(project: &Project, index: usize, file: &Path) -> Result<()> {
    let record: Record = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(record.version == 1, "Version de brouillon inconnue");
    storage::validate(&record.path)?;
    let name = leaf(&record.path);
    ensure!(storage::valid(name), "Nom du brouillon non valide");
    let origin = if record.remote { "SSH" } else { "Local" };
    let path = format!("{origin}-{index}-{name}");
    let path = if storage::valid(&path) {
        path
    } else {
        format!("{origin}-{index}.txt")
    };
    ensure!(
        matches!(
            storage::perform(project, &path, &Operation::Copy(record.text.clone()), None)?,
            Reply::Created(_)
        ),
        "Copie non confirmée"
    );
    ensure!(
        matches!(
            storage::perform(project, &path, &Operation::Read, None)?,
            Reply::Document(text, ..) if text == record.text
        ),
        "Copie non vérifiée"
    );
    fs::remove_file(file)?;
    Ok(())
}

impl Workspace {
    pub(super) fn recover_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.previous_drafts.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.message("Copie locale des brouillons…", false, cx);
        let mut files = self.previous_drafts.clone();
        let job = cx.background_spawn(async move {
            let name = format!("Reprise-{}", &Uuid::new_v4().simple().to_string()[..10]);
            storage::new_project(&name)?;
            let project = Project::local(name.clone());
            storage::perform(&project, "", &Operation::List, None)?;
            let mut failure = None;
            let mut index = 0;
            files.retain(|file| {
                index += 1;
                if let Err(error) = copy_record(&project, index, file) {
                    failure = Some(error);
                    true
                } else {
                    false
                }
            });
            Ok::<_, anyhow::Error>((name, files, failure))
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = job.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.busy = false;
                workspace.refresh_projects(cx);
                match result {
                    Err(error) => workspace.message(format!("Reprise · {error}"), true, cx),
                    Ok((name, files, failure)) => {
                        workspace.previous_drafts = files;
                        if let Some(error) = failure {
                            workspace.message(
                                format!(
                                    "{name} · {} brouillon(s) à reprendre · {error}",
                                    workspace.previous_drafts.len()
                                ),
                                true,
                                cx,
                            );
                        } else if workspace.can_switch().is_ok()
                            && workspace.panel == Panel::Projects
                            && workspace.form.is_none()
                        {
                            workspace.open_project(Project::local(name), window, cx);
                        } else {
                            workspace.message(format!("Copies dans {name}"), false, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }
}

// Separate QA namespace and synthetic projects only. No SSH traffic or credentials.
#[cfg(target_env = "sim")]
pub(super) fn test_stage(
    id: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let id = Uuid::parse_str(id)?;
    let stage = std::env::var("ZED_IOS_RECOVERY_STAGE")?;
    let name = format!("QA-{id}");
    let path = "duo.txt".to_owned();
    if stage.starts_with("ssh-") || stage.starts_with("tree-") {
        return workspace_smoke::resume_stage(stage, id, workspace, window, cx);
    }
    if stage.starts_with("layout-") {
        return tab_session::restart(stage, id, workspace, window, cx);
    }
    match stage.as_str() {
        "local" | "discard" | "save" | "race" | "thread-save" | "thread-open" => {
            let project = Project::local(name);
            storage::perform(&project, "", &Operation::List, None)?;
            let Reply::Document(text, parent, _) =
                storage::perform(&project, &path, &Operation::Read, None)?
            else {
                anyhow::bail!("Original absent")
            };
            workspace.open_file(path, PreparedText::new(text, parent), window, cx);
            workspace.project = Some(project);
        }
        "ssh" => {
            workspace.project = Some(Project::Server(Remote::parse("qa@host.invalid")?));
            workspace.open_document(path, "ssh\n".into(), window, cx);
        }
        "recover" => {
            ensure!(workspace.previous_drafts.len() >= 2, "Brouillons manquants");
            workspace.recover_drafts(window, cx);
            return Ok(());
        }
        _ => anyhow::bail!("Étape inconnue"),
    }
    if stage == "thread-save" || stage == "thread-open" {
        workspace.panel = Panel::Agent;
        workspace.compact_panel = true;
        workspace.settings.agent_model = None;
        workspace.settings.agent_endpoint = None;
        if stage == "thread-save" {
            let scope = workspace.agent_scope()?;
            let tab = &mut workspace.tabs[0];
            tab.thread.namespace = Some(scope);
            tab.thread.record.id = id.to_string();
            tab.thread
                .record
                .push(&tab.path, "Reprise 🦀".into(), "Réponse locale".into());
            workspace.save_thread(workspace.tabs[0].editor.entity_id(), cx);
        } else {
            workspace.resume_thread(id.to_string(), cx);
            cx.spawn(async move |view, cx| {
                for _ in 0..250 {
                    let ok = view
                        .read_with(cx, |w, _| {
                            let t = &w.tabs[0].thread;
                            t.record.id == id.to_string()
                                && t.record.path == "duo.txt"
                                && t.record.context()
                                    == [("Reprise 🦀".into(), "Réponse locale".into())]
                                && t.record.revision == 1
                                && t.pending.is_none()
                                && t.attachments.is_empty()
                                && t.proposal.is_none()
                                && !w.tabs[0].dirty
                        })
                        .unwrap_or(false);
                    if ok {
                        let _ = storage::atomic(
                            &storage::data().join(format!("qa-thread-{id}.ok")),
                            b"ok",
                        );
                        return;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(20))
                        .await;
                }
            })
            .detach();
        }
        return Ok(());
    }
    let editor = workspace.tabs[0].editor.clone();
    editor.update(cx, |editor, cx| {
        for _ in 0..10 {
            editor.replace_text_in_range(None, "🦀", window, cx);
        }
        editor.replace_text_in_range(None, "\n", window, cx);
    });
    if matches!(stage.as_str(), "discard" | "save" | "race") {
        cx.spawn_in(window, async move |workspace, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                if stage == "discard" {
                    workspace.close(0, window, cx);
                    workspace.discard(window, cx);
                } else {
                    workspace.save(window, cx);
                    if stage == "race" {
                        editor.update(cx, |editor, cx| {
                            editor.replace_text_in_range(None, "later", window, cx);
                        });
                    }
                }
            });
        })
        .detach();
    }
    Ok(())
}
