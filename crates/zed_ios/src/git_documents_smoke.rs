use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
type View = WeakEntity<Workspace>;

thread_local! {
    static HISTORY:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static WORKING:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(in crate::ios) fn locate(control: gpui::Div, history: bool) -> gpui::Div {
    if std::env::var_os("ZED_IOS_SMOKE").is_none() {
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
