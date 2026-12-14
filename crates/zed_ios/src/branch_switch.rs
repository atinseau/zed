use super::*;
use source_control::branches::{Item, Query, Scope};

pub(super) enum Intent {
    Open,
    Copy,
    Rename(Option<String>),
}

impl Workspace {
    pub(super) fn branch_action(
        &mut self,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.git_supported() || self.form.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let filter = match &intent {
            Intent::Rename(Some(name)) => name.clone(),
            _ => String::new(),
        };
        if matches!(intent, Intent::Open) {
            self.reveal_git(window, cx);
            self.run_git(GitCommand::Branches(Query::default()), cx);
            return;
        }
        let query = Query {
            filter,
            scope: Scope::Local,
            compare: false,
            page: 0,
        };
        self.busy = true;
        let job = cx.background_spawn(async move {
            storage::git(
                &project,
                source_control::Request {
                    command: GitCommand::Branches(query),
                    revision: String::new(),
                },
            )
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |w, window, cx| {
                w.busy = false;
                let report = match result {
                    Ok(report) => report,
                    Err(error) => return w.message(format!("{error:#}"), true, cx),
                };
                let name = match &intent {
                    Intent::Rename(Some(n)) => n,
                    _ => &report.branch,
                };
                let Some(item) = report
                    .picker
                    .as_ref()
                    .and_then(|p| p.entries.iter().find(|e| &e.name == name && !e.remote))
                else {
                    return w.message("Branche locale introuvable", true, cx);
                };
                if matches!(intent, Intent::Copy) {
                    w.copy_branch(name.clone(), cx);
                } else {
                    let form = Form::RenameBranch(item.name.clone(), item.tip.clone());
                    w.reveal_git(window, cx);
                    w.git_report = Some(report);
                    w.present(form, window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn copy_branch(&mut self, name: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(name));
        self.message("Nom de branche copié", false, cx);
    }

    pub(super) fn switch_branch(
        &mut self,
        name: String,
        tip: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let (Some(project), Some(report)) = (self.project.clone(), self.git_report.as_ref()) else {
            return;
        };
        if report.branch == name
            || !report.picker.as_ref().is_some_and(|p| {
                p.entries
                    .iter()
                    .any(|b: &Item| !b.remote && b.name == name && b.tip == tip)
            })
        {
            return;
        }
        let revision = report.revision.clone();
        let dirty = self
            .tabs
            .iter()
            .filter(|tab| tab.dirty || tab.buffer.read(cx).is_dirty())
            .map(|tab| tab.path.clone())
            .collect();
        let command = GitCommand::Switch { name, tip, dirty };
        self.update_worktree(project, command, revision, window, cx);
    }

    pub(super) fn update_worktree(
        &mut self,
        project: Project,
        command: GitCommand,
        revision: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .tabs
            .iter()
            .map(|tab| tab.path.clone())
            .collect::<Vec<_>>();
        let directory = self.directory.clone();
        let settings = self.settings.snapshot();
        self.busy = true;
        let stash = matches!(command,GitCommand::Stash{..});
        self.message(
            if stash {
                "Stash Git…"
            } else if matches!(command, GitCommand::Transfer(_)) {
                "Intégration des commits…"
            } else {
                "Changement de branche…"
            },
            false,
            cx,
        );
        let job = cx.background_spawn(async move {
            let report = storage::git(&project, source_control::Request { command, revision })?;
            let pin = match &project {
                Project::Server(remote) => storage::pin(remote, &settings),
                _ => None,
            };
            let mut updates = Vec::new();
            for path in open {
                if !report.switched_paths.contains(&path) {
                    continue;
                }
                let content = match storage::perform(&project, &path, &Operation::Read, pin.clone())
                {
                    Ok(Reply::Document(text, parent, ro)) => {
                        Some(PreparedText::from_file(text, parent, ro))
                    }
                    _ => None,
                };
                updates.push((path, content));
            }
            let listing = list_directory(&project, &directory, pin.clone())
                .map(|entries| (directory, entries))
                .or_else(|_| {
                    list_directory(&project, "", pin).map(|entries| (String::new(), entries))
                });
            Ok::<_, anyhow::Error>((report, updates, listing))
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |w, window, cx| {
                w.busy = false;
                let (report, updates, listing) = match result {
                    Err(e) => return w.message(format!("{e:#}"), true, cx),
                    Ok(value) => value,
                };
                let mut notice = report
                    .sync
                    .as_ref()
                    .map(|p| p.notice.clone())
                    .unwrap_or_else(|| format!("Branche active · {}", report.branch));
                if let Some(page)=&report.stashes {
                    notice=page.notice.clone();
                    w.stash=Default::default();
                }
                let mut issue = false;
                w.invalidate_language_items();
                w.invalidate_blame(cx);
                w.project_find = Default::default();
                w.rename_history.clear();
                w.entry_history = Default::default();
                w.history = Default::default();
                w.finder = Default::default();
                for tab in &w.tabs {
                    if let Some(server) = semantic::server_name(&tab.path) {
                        diagnostics::invalidate(w, server, cx)
                    }
                }
                let active = w.tabs.get(w.active).map(|tab| tab.path.clone());
                let other = w
                    .split
                    .as_ref()
                    .and_then(|s| s.other_index(w))
                    .map(|i| w.tabs[i].path.clone());
                for (path, text) in updates {
                    let Some(i) = w.tabs.iter().position(|tab| tab.path == path) else {
                        continue;
                    };
                    // Keyboard input may arrive while the Mac is checking out files.
                    let old = &w.tabs[i];
                    if old.dirty || old.buffer.read(cx).is_dirty() {
                        notice.push_str(&format!(" · Brouillon conservé, vérifiez {path}"));
                        issue = true;
                        continue;
                    }
                    let id = old.editor.entity_id();
                    if let Some(text) = text {
                        let range = old.editor.update(cx, |e, cx| {
                            e.selected_text_range(false, window, cx).map(|r| r.range)
                        });
                        let len = text.normalized.to_string().encode_utf16().count();
                        let mut doc = w.create_document(path, text, None, window, cx);
                        if let Some(range) = range {
                            doc.editor.update(cx, |e, cx| {
                                e.set_selected_text_range(
                                    range.start.min(len)..range.end.min(len),
                                    window,
                                    cx,
                                )
                            });
                        }
                        std::mem::swap(&mut doc.thread, &mut w.tabs[i].thread);
                        doc.pinned = w.tabs[i].pinned;
                        w.tabs[i] = doc;
                    } else {
                        notice.push_str(&format!(" · Onglet fermé, fichier indisponible : {path}"));
                        w.tabs.remove(i);
                    }
                    for tab in &mut w.tabs {
                        tab.thread.attachments.retain(|a| *a != id)
                    }
                }
                w.active = w
                    .tabs
                    .iter()
                    .position(|tab| Some(&tab.path) == active.as_ref())
                    .unwrap_or_else(|| w.active.min(w.tabs.len().saturating_sub(1)));
                w.reconnect_panes(active.as_deref(), other.as_deref(), window, cx);
                match listing {
                    Ok((dir, entries)) => {
                        w.directory = dir;
                        w.entries = entries;
                    }
                    Err(_) => {
                        w.entries.clear();
                        issue = true;
                        notice.push_str(" · Actualisez les fichiers");
                    }
                }
                w.git_report = Some(report);
                w.git_error.clear();
                if stash && w.panel==Panel::Git && w.form.is_none() {
                    window.focus(&w.git_focus,cx);
                    window.dismiss_virtual_keyboard();
                } else {
                    w.focus(window, cx);
                }
                w.remember(cx);
                w.message(notice, issue, cx);
            });
        })
        .detach();
    }
}
