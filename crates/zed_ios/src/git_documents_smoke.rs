use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
type View = WeakEntity<Workspace>;

thread_local! {
    static HISTORY:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static WORKING:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(in crate::ios) fn locate(control: gpui::Div, history: bool) -> gpui::Div {
    if std::env::var_os("ZED_IOS_SMOKE").is_none() && !active() {
        return control;
    }
    control.on_children_prepainted(move |bounds, _, _| {
        let target = if history { &HISTORY } else { &WORKING };
        target.set(bounds.first().map(|b| b.center()));
    })
}

pub(super) async fn tap_open(view: &View, history: bool, cx: &mut Cx) -> Result<()> {
    // The status diff and the branch diff place Open on different rows.
    // Wait for this panel's prepaint even if an earlier diff set a target.
    let target = if history { &HISTORY } else { &WORKING };
    target.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    let before = view.read_with(cx, |w, cx| {
        let tab = &w.tabs[w.active];
        (tab.editor.entity_id(), tab.editor.read(cx).text(cx))
    })?;
    if std::env::var_os("ZED_IOS_DOCUMENTS_CAPTURE").is_some() {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(330))
            .await;
        eprintln!(
            "ZED_GIT_DOCUMENTS_SHOT {}",
            if history { "history" } else { "work" }
        );
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1700))
            .await;
    }
    tap_control(view, target, cx).await?;
    for _ in 0..200 {
        if view.read_with(cx, |w, cx| {
            !w.busy
                && !w.compact_panel
                && w.tabs.len() == 1
                && w.tabs[w.active].editor.entity_id() == before.0
                && w.tabs[w.active].editor.read(cx).text(cx) == before.1
        })? {
            eprintln!(
                "ZED_GIT_FILE_OK local · {} · touch · same buffer",
                if history {
                    "OpenFileAtHead"
                } else {
                    "ViewFile"
                }
            );
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Git file button failed · history {history}")
}

pub(super) async fn batch(view: &View, cx: &mut Cx) -> Result<()> {
    let name = format!("Onglets-{}", uuid::Uuid::new_v4());
    storage::new_project(&name)?;
    let dir = storage::projects().join(&name);
    let project = Project::local(name);
    let previous = view.update(cx, |w, cx| {
        w.panel = Panel::Files;
        w.sidebar = false;
        w.compact_panel = false;
        cx.notify();
        w.project.replace(project.clone())
    })?;
    let result = async {
        let run = |command, revision| {
            storage::git(&project, source_control::Request { command, revision })
        };
        let status = || run(GitCommand::Status, String::new());
        let files = (0..MAX_RESTORED_TABS + 2)
            .map(|i| format!("duo-{i:02}.txt"))
            .collect::<Vec<_>>();
        let draft = &files[0];
        let saved = "modifié 🦀\r\n";
        for name in
            files
                .iter()
                .map(String::as_str)
                .chain(["deleted.txt", "binary.txt", "clean.txt"])
        {
            std::fs::write(dir.join(name), "initial\n")?;
        }
        run(GitCommand::Init, String::new())?;
        let staged = run(GitCommand::StageAll, status()?.revision)?;
        run(GitCommand::Commit("Initial".into()), staged.revision)?;
        for name in &files {
            std::fs::write(dir.join(name), saved)?;
        }
        std::fs::write(dir.join("added.txt"), "added")?;
        run(GitCommand::StageAll, status()?.revision)?;
        std::fs::write(dir.join(&files[1]), "après indexation")?;
        std::fs::remove_file(dir.join("deleted.txt"))?;
        std::fs::write(dir.join("binary.txt"), b"a\0b")?;
        std::fs::write(dir.join("new.txt"), "new")?;
        let revision = status()?.revision;
        let (editor, _) = open_completion_file(view, draft, cx).await?;
        view.update_in(cx, |w, win, cx| w.edit("brouillon", win, cx))?;
        let (tx, rx) = futures::channel::oneshot::channel();
        view.update_in(cx, |_, window, cx| {
            window.on_next_frame(move |win, cx| {
                let sent = ["cmd-alt-g", "m"].into_iter().all(|key| {
                    gpui::Keystroke::parse(key).is_ok_and(|key| win.dispatch_keystroke(key, cx))
                });
                let _ = tx.send(sent);
            });
            cx.notify();
        })?;
        ensure!(rx.await?, "Chord not handled");
        wait_for_storage(view, cx).await?;
        let verify = |w: &Workspace, cx: &App| -> Result<()> {
            let paths = w.tabs.iter().map(|t| t.path.clone()).collect::<Vec<_>>();
            ensure!(paths == files, "Modified paths {paths:?} · {}", w.notice);
            let first = &w.tabs[0];
            ensure!(
                first.dirty
                    && first.editor == editor
                    && editor.read(cx).text(cx).contains("brouillon")
            );
            ensure!(w.tabs[1].base == "après indexation" && w.tabs[2].base == saved);
            ensure!(
                w.error && w.notice.contains("binary.txt"),
                "Skipped file · {}",
                w.notice
            );
            Ok(())
        };
        view.read_with(cx, verify)??;
        if std::env::var_os("ZED_IOS_DOCUMENTS_CAPTURE").is_some() {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(330))
                .await;
            eprintln!("ZED_GIT_DOCUMENTS_SHOT tabs");
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1700))
                .await;
        }
        dispatch_editor_action(view, git::OpenModifiedFiles, cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, verify)??;
        ensure!(
            status()?.revision == revision && std::fs::read_to_string(dir.join(draft))? == saved
        );
        view.update_in(cx, |w, win, cx| {
            for i in (1..w.tabs.len()).rev() {
                w.close(i, win, cx);
            }
            close_completion_file(w, win, cx)
        })??;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    view.update(cx, |w, cx| {
        w.project = previous;
        w.error = false;
        w.notice.clear();
        cx.notify();
    })?;
    std::fs::remove_dir_all(dir)?;
    result?;
    eprintln!(
        "ZED_GIT_DOCUMENTS_OK local · OpenModifiedFiles · cmd-alt-g m · 14 tabs · draft · CRLF · binary skipped · index unchanged"
    );
    Ok(())
}

type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static MORE: Point = const {std::cell::Cell::new(None)};
    static BATCH: Point = const {std::cell::Cell::new(None)};
    static INIT: Point = const {std::cell::Cell::new(None)};
}

pub(in crate::ios) fn active() -> bool {
    std::env::var("ZED_IOS_RECOVERY_STAGE")
        .is_ok_and(|s| s.starts_with("tree-gp-") || s.starts_with("tree-gi-"))
}

pub(in crate::ios) fn init_control(control: gpui::Div) -> gpui::Div {
    control.when(active(), |d| {
        d.on_children_prepainted(|b, _, _| INIT.set(b.first().map(|b| b.center())))
    })
}

pub(in crate::ios) fn menu_control(control: gpui::Div, more: bool) -> gpui::Div {
    control.when(active(), |d| {
        d.on_children_prepainted(move |b, _, _| {
            let point = if more { &MORE } else { &BATCH };
            point.set(b.first().map(|b| b.center()));
        })
    })
}

async fn touch(
    view: &View,
    target: &'static std::thread::LocalKey<Point>,
    cx: &mut Cx,
) -> Result<()> {
    target.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, target, cx).await?;
    semantic_smoke::pause(cx, 110).await;
    wait_for_storage(view, cx).await
}

async fn status(view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.reveal_git(win, cx);
        w.run_git(GitCommand::Status, cx);
    })?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.git_report.is_some(),
            "Status · {} · {}",
            w.git_error,
            w.notice
        );
        Ok(())
    })?
}

pub(super) async fn project(
    view: &View,
    mode: &str,
    id: uuid::Uuid,
    init: bool,
    cx: &mut Cx,
) -> Result<()> {
    use super::{semantic_smoke::pause, task_smoke::capture};
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let server = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("SFTP")?
            };
            w.open_project(Project::Server(server), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(
                (&w.project, mode),
                (Some(Project::Local(_)), "local") | (Some(Project::Server(_)), "mac" | "sftp")
            ),
            "Wrong workspace · {}",
            w.notice
        );
        for i in (0..w.tabs.len()).rev() {
            w.close(i, win, cx);
        }
        ensure!(w.tabs.is_empty(), "Clean start");
        eprintln!(
            "ZED_GIT_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        Ok(())
    })??;
    if mode == "sftp" {
        view.update_in(cx, |w, win, cx| -> Result<()> {
            ensure!(!w.git_supported());
            w.command(view::PanelAction::File("git::Init"), win, cx);
            w.command(view::PanelAction::File("git::OpenModifiedFiles"), win, cx);
            ensure!(!w.busy && w.git_report.is_none());
            w.choose("settings.rs".into(), false, win, cx);
            Ok(())
        })??;
        wait_for_storage(view, cx).await?;
        ensure!(view.read_with(cx, |w, _| {
            w.tabs.first().is_some_and(|t| t.path == "settings.rs")
        })?);
        return Ok(());
    }

    status(view, cx).await?;
    if init {
        ensure!(view.read_with(cx, |w, _| {
            w.git_report.as_ref().is_some_and(|r| !r.initialized)
        })?);
        touch(view, &INIT, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                w.git_report.as_ref().is_some_and(|r| r.initialized
                    && r.branch == "main"
                    && r.files.iter().any(|f| f.path == "settings.rs" && !f.staged)),
                "Git init · {} · {}",
                w.notice,
                w.git_error
            );
            Ok(())
        })??;
        return Ok(());
    }

    touch(view, &MORE, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.git_options)?, "Options missing");
    capture("gp", mode, id, "options", cx).await?;
    touch(view, &BATCH, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let paths = w.tabs.iter().map(|t| t.path.as_str()).collect::<Vec<_>>();
        ensure!(
            paths == ["settings.rs", "theme.txt"],
            "Modified {paths:?} · {}",
            w.notice
        );
        ensure!(
            w.tabs[0].base == "const LIMIT: usize = 42;\n"
                && w.tabs[1].base == "café 🦀\r\n"
                && !w.git_options
        );
        Ok(())
    })??;
    // Force ViewFile to read a closed path, then check OpenFileAtHead with
    // an unsaved change to that same document.
    view.update_in(cx, |w, win, cx| {
        w.close(0, win, cx);
        w.project_diff("git::DiffHead", win, cx)
    })?;
    wait_for_storage(view, cx).await?;
    touch(view, &comparison_smoke::FILE, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .and_then(|p| p.patch.as_deref())
            .is_some_and(|text| text.contains("+const LIMIT: usize = 42;")))?,
        "Wrong comparison"
    );
    capture("gp", mode, id, "diff", cx).await?;
    touch(view, &WORKING, cx).await?;
    let editor = view.update_in(cx, |w, win, cx| -> Result<_> {
        let tab = w.tabs.get(w.active).context("No active tab")?;
        ensure!(
            w.tabs.len() == 2
                && tab.path == "settings.rs"
                && !w.compact_panel
                && tab.base.contains("42;"),
            "Open file · {}",
            w.notice
        );
        let editor = tab.editor.clone();
        w.edit("// brouillon\n", win, cx);
        win.dismiss_virtual_keyboard();
        Ok(editor)
    })??;
    pause(cx, 200).await;
    let draft = editor.read_with(cx, |e, cx| e.text(cx));
    ensure!(draft.contains("brouillon"), "Draft missing");
    view.update_in(cx, |w, win, cx| w.open_git_history(true, win, cx))?;
    wait_for_storage(view, cx).await?;
    for detail in [false, true] {
        LOG_BUTTON.set(None);
        view.update(cx, |_, cx| cx.notify())?;
        for _ in 0..200 {
            if LOG_BUTTON.get().is_some_and(|(d, _)| d == detail) {
                break;
            }
            pause(cx, 15).await;
        }
        let (actual, p) = LOG_BUTTON.take().context("Missing log row")?;
        ensure!(actual == detail, "Wrong log target");
        semantic_smoke::press(view, p.x.into(), p.y.into(), cx).await?;
        wait_for_storage(view, cx).await?;
    }
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .and_then(|p| p.detail.as_ref())
            .and_then(|d| d.patch.as_deref())
            .is_some_and(|text| text.contains("+const LIMIT: usize = 20;")))?,
        "Commit preview"
    );
    capture("gp", mode, id, "history", cx).await?;
    touch(view, &HISTORY, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("Missing tab")?;
        ensure!(
            tab.editor == editor
                && tab.dirty
                && tab.editor.read(cx).text(cx) == draft
                && w.tabs.len() == 2
                && !w.compact_panel,
            "Draft lost"
        );
        win.dismiss_virtual_keyboard();
        Ok(())
    })??;
    capture("gp", mode, id, "editor", cx).await?;
    Ok(())
}
