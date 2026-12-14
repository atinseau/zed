//! Open the working copy from the Git panel, preserving unsaved editor buffers.
use super::*;
use std::collections::HashSet;

actions!(git, [OpenFileAtHead]);

pub(super) fn selected_file(report: &source_control::Report, history: bool) -> Option<&str> {
    if history {
        let page = report.log.as_ref()?;
        page.detail.as_ref()?.patch.as_ref()?;
        return page.query.file.as_deref();
    }
    if let Some(page) = &report.comparison {
        page.patch.as_ref()?;
        return page.query.file.as_deref();
    }
    report.diff_target.as_ref().map(|(path, _)| path.as_str())
}

pub(super) fn open_button(cx: &Cx, history: bool) -> gpui::Div {
    let control = div().flex_none().child(
        button(
            cx,
            "git-open-working",
            "",
            "Ouvrir",
            BLUE,
            move |_, window, cx| {
                if history {
                    window.dispatch_action(Box::new(OpenFileAtHead), cx);
                } else {
                    window.dispatch_action(Box::new(git::ViewFile), cx);
                }
            },
        )
        .h(px(44.)),
    );
    #[cfg(target_env = "sim")]
    let control = workspace_smoke::git_documents_smoke::locate(control, history);
    control
}

// Match FileStatus::is_modified in crates/git. A path can occur on both
// sides of the index. A modified entry followed by a deletion has no file.
fn modified_paths(project: &Project) -> Result<Vec<String>> {
    let report = storage::git(
        project,
        source_control::Request {
            command: GitCommand::Status,
            revision: String::new(),
        },
    )?;
    ensure!(
        report.initialized,
        "Initialisez Git pour ouvrir les fichiers modifiés."
    );
    let mut excluded = report
        .files
        .iter()
        .filter(|f| f.kind == "!" || (!f.staged && f.kind == "D"))
        .map(|f| f.path.as_str())
        .collect::<HashSet<_>>();
    Ok(report
        .files
        .iter()
        .filter(|f| f.kind == "M" && excluded.insert(f.path.as_str()))
        .map(|f| f.path.clone())
        .collect())
}

enum Tab {
    Existing,
    New(PreparedText),
    Skipped,
}

fn read_batch(
    project: &Project,
    pin: Option<String>,
    paths: Vec<String>,
    open: HashSet<String>,
) -> Result<Vec<(String, Tab)>> {
    let readable = |path: &str| !path.is_empty() && storage::validate(path).is_ok();
    let pending = paths
        .iter()
        .filter(|p| !open.contains(*p) && readable(p))
        .cloned()
        .collect::<Vec<_>>();
    let mut docs = match project {
        Project::Server(server) if !pending.is_empty() => {
            let count = pending.len();
            let operation = Operation::ReadTabs {
                root: server.root_id().context("Dossier SSH non vérifié")?,
                paths: pending,
            };
            let Reply::Tabs(docs) = storage::perform(project, "", &operation, pin)? else {
                anyhow::bail!("Connexion SSH non vérifiée")
            };
            ensure!(docs.len() == count, "Lecture SSH incomplète");
            docs.into_iter()
        }
        _ => Vec::new().into_iter(),
    };
    Ok(paths
        .into_iter()
        .map(|path| {
            if open.contains(&path) {
                return (path, Tab::Existing);
            }
            if !readable(&path) {
                return (path, Tab::Skipped);
            }
            let doc = match project {
                Project::Local(_) => match storage::perform(project, &path, &Operation::Read, None)
                {
                    Ok(Reply::Document(text, parent, read_only)) => Some(storage::RemoteDocument {
                        text,
                        parent,
                        read_only,
                    }),
                    _ => None,
                },
                Project::Server(_) => docs.next().flatten(),
            };
            let tab = if let Some(doc) = doc {
                prepare_document(&path, &Operation::Read);
                Tab::New(PreparedText::from_file(doc.text, doc.parent, doc.read_only))
            } else {
                Tab::Skipped
            };
            (path, tab)
        })
        .collect())
}

impl Workspace {
    pub(super) fn initialize_git(&mut self, window: &mut Window, cx: &mut Cx) {
        if self.busy || self.form.is_some() || !self.git_supported() {
            return;
        }
        self.reveal_git(window, cx);
        self.run_git(GitCommand::Init, cx);
    }

    pub(super) fn open_git_document(&mut self, history: bool, window: &mut Window, cx: &mut Cx) {
        if self.busy || self.form.is_some() || self.panel != Panel::Git {
            return;
        }
        let Some(path) = self
            .git_report
            .as_ref()
            .and_then(|r| selected_file(r, history))
        else {
            return;
        };
        // OpenFileAtHead in the desktop commit view also opens the current
        // project path. Never write a historical blob into the user's file.
        self.choose(path.to_owned(), false, window, cx);
    }

    pub(in crate::ios) fn open_modified_files(&mut self, window: &mut Window, cx: &mut Cx) {
        if self.busy || self.form.is_some() || !self.git_supported() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let pin = if let Project::Server(server) = &project {
            if let Err(e) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
            {
                return self.message(e.to_string(), true, cx);
            }
            storage::pin(server, &self.settings)
        } else {
            None
        };
        self.busy = true;
        self.message("Recherche des fichiers modifiés…", false, cx);
        cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let repo = project.clone();
                let paths = cx
                    .background_spawn(async move { modified_paths(&repo) })
                    .await?;
                let mut skipped = Vec::new();
                // Use the existing verified SSH reader, one connection per
                // batch. Yield between batches without truncating the list.
                for chunk in paths.chunks(MAX_RESTORED_TABS) {
                    let open =
                        view.read_with(cx, |w, _| w.tabs.iter().map(|t| t.path.clone()).collect())?;
                    let (repo, key, batch) = (project.clone(), pin.clone(), chunk.to_vec());
                    let loaded = cx
                        .background_spawn(async move { read_batch(&repo, key, batch, open) })
                        .await?;
                    view.update_in(cx, |w, window, cx| -> Result<()> {
                        ensure!(w.project.as_ref() == Some(&project), "Projet différent");
                        for (path, tab) in loaded {
                            if let Some(i) = w.tabs.iter().position(|t| t.path == path) {
                                w.activate(i, window, cx);
                            } else if let Tab::New(text) = tab {
                                w.open_file(path, text, window, cx);
                            } else {
                                skipped.push(path);
                            }
                        }
                        Ok(())
                    })??;
                }
                Ok::<_, anyhow::Error>((paths.len(), skipped))
            }
            .await;
            if let Err(error) = view.update(cx, |w, cx| {
                w.busy = false;
                match result {
                    Err(e) => w.message(format!("Git · {e:#}"), true, cx),
                    Ok((0, _)) => w.message("Aucun fichier suivi modifié.", false, cx),
                    Ok((n, skipped)) if !skipped.is_empty() => w.message(
                        format!(
                            "{}/{n} · Échec pour {}",
                            n - skipped.len(),
                            skipped.join(", ")
                        ),
                        true,
                        cx,
                    ),
                    Ok(_) => {
                        w.notice.clear();
                        cx.notify();
                    }
                }
            }) {
                eprintln!("Git tabs: {error:#}");
            }
        })
        .detach();
    }
}

#[cfg(target_env = "sim")]
pub(in crate::ios) fn check_read(
    project: &Project,
    pin: Option<String>,
    path: &str,
    text: &str,
) -> Result<()> {
    let mut paths = modified_paths(project)?;
    ensure!(paths == [path], "Git modified selection {paths:?}");
    paths.insert(0, "x".repeat(201));
    let tabs = read_batch(project, pin, paths, HashSet::new())?;
    ensure!(
        matches!(tabs.as_slice(),[(_,Tab::Skipped),(p,Tab::New(doc))] if p == path && doc.base==text)
    );
    eprintln!(
        "ZED_GIT_MODIFIED_READ_OK {} · UTF-8 · both sides · working copy · invalid path skipped",
        if matches!(project, Project::Server(_)) {
            "SSH"
        } else {
            "local"
        }
    );
    Ok(())
}
