use super::semantic_smoke::{capture, open, pause, press};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

thread_local! {
    static CONFLICT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| CONFLICT.set(bounds.last().map(|b| b.center())))
}
async fn click_file(view: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) -> Result<()> {
    let point = CONFLICT.get().context("Conflict button")?;
    press(view, point.x.into(), point.y.into(), cx).await?;
    wait_for_storage(view, cx).await?;
    pause(cx, 300).await;
    Ok(())
}
const FILE: &str = "fusion.txt";
pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |w, window, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("Manual")?
            };
            w.open_project(Project::Server(remote), window, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    let status = |cx: &AsyncWindowContext| {
        view.read_with(cx, |w, _| {
            let tab = w.tabs.get(w.active);
            (
                w.notice.clone(),
                w.git_error.clone(),
                tab.map(|t| {
                    (
                        t.path.clone(),
                        t.dirty,
                        t.conflicts.as_ref().map(|r| r.cursor()),
                    )
                }),
            )
        })
        .unwrap()
    };
    let (editor, keys) = if mode == "sftp" {
        ensure!(view.read_with(cx, |w, _| !w.git_supported())?);
        open(view, FILE, |_, _, _| {}, cx).await?
    } else {
        view.update_in(cx, |w, window, cx| {
            w.reveal_git(window, cx);
            w.run_git(GitCommand::Status, cx)
        })?;
        wait_for_storage(view, cx).await?;
        pause(cx, 370).await;
        ensure!(
            view.read_with(cx, |w, _| w
                .git_report
                .as_ref()
                .is_some_and(|r| r.merge_head.is_some()
                    && r.files.iter().any(|f| f.kind == "!" && f.path == FILE)))?,
            "git {:?}",
            status(cx)
        );
        capture("merge", mode, id, "panel", cx).await?;
        click_file(view, cx).await?;
        let (editor, keys) = view.update_in(cx, |w, window, cx| -> Result<_> {
            let tab = w.tabs.get(w.active).context("open conflict")?;
            ensure!(tab.path == FILE, "wrong tab: {} {}", tab.path, w.notice);
            window.focus(&tab.editor.focus_handle(cx), cx);
            window.request_virtual_keyboard();
            Ok((
                tab.editor.clone(),
                EditorCommands::for_window(window).context("UIKit")?,
            ))
        })??;
        wait_responder(&keys, editor.entity_id(), true, cx).await?;
        (editor, keys)
    };
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let state = |cx: &AsyncWindowContext| status(cx).2.and_then(|t| t.2);
    let initial = text(cx);
    pause(cx, 350).await;
    ensure!(
        state(cx) == Some((0, 2, false)),
        "opening {:?} {:?}",
        status(cx),
        initial
    );
    capture("merge", mode, id, "review", cx).await?;
    for (key, n) in [("cmd-f8", 1), ("cmd-shift-f8", 0)] {
        picker_keystroke(view, key, cx).await?;
        pause(cx, 180).await;
        ensure!(state(cx) == Some((n, 2, false)), "{key} {:?}", status(cx));
    }
    for (x, expected) in [(36., "actuel 1"), (143., "entrant 1"), (350., "base 1")] {
        press(view, x, 110., cx).await?;
        ensure!(
            text(cx).starts_with(&format!("Été 🍎\n{expected}\nligne 1\n"))
                && state(cx) == Some((0, 1, false)),
            "choice {x} {:?} {:?}",
            status(cx),
            text(cx)
        );
        keys.send(Command::Undo)?;
        pause(cx, 160).await;
        ensure!(
            text(cx) == initial && state(cx) == Some((0, 2, false)),
            "undo {:?} {:?}",
            status(cx),
            text(cx)
        );
    }
    press(view, 246., 110., cx).await?;
    ensure!(
        text(cx).starts_with("Été 🍎\nactuel 1\nentrant 1\nligne 1\n"),
        "both {:?} {:?}",
        status(cx),
        text(cx)
    );
    press(view, 137., 110., cx).await?;
    ensure!(
        text(cx).ends_with("ligne 10\nentrant 2\nfin\n") && state(cx) == Some((0, 0, false)),
        "end {:?} {:?}",
        status(cx),
        text(cx)
    );
    if mode != "sftp" {
        view.update_in(cx, |_, window, cx| {
            window.dispatch_action(Box::new(git::StageFile), cx)
        })?;
        pause(cx, 160).await;
        ensure!(
            status(cx).0.contains("Enregistrez"),
            "dirty {:?}",
            status(cx)
        );
    }
    keys.send(Command::Save)?;
    pause(cx, 200).await;
    wait_for_storage(view, cx).await?;
    ensure!(status(cx).2.is_some_and(|t| !t.1), "save {:?}", status(cx));
    if mode == "sftp" {
        return Ok(());
    }
    if mode == "mac" {
        CONFLICT.set(None);
        view.update_in(cx, |w, window, cx| {
            w.reveal_git(window, cx);
            w.run_git(GitCommand::Status, cx)
        })?;
        wait_for_storage(view, cx).await?;
        pause(cx, 380).await;
        click_file(view, cx).await?;
    } else {
        view.update_in(cx, |_, window, cx| {
            window.dispatch_action(Box::new(git::StageFile), cx)
        })?;
        pause(cx, 200).await;
        wait_for_storage(view, cx).await?;
    }
    ensure!(
        state(cx).is_none()
            && view.read_with(cx, |w, _| w
                .git_report
                .as_ref()
                .is_some_and(|r| r.merge_head.is_some()
                    && r.files.iter().any(|f| f.staged && f.path == FILE)))?,
        "stage {:?}",
        status(cx)
    );
    capture("merge", mode, id, "ready", cx).await?;
    picker_keystroke(view, "cmd-enter", cx).await?;
    pause(cx, 220).await;
    ensure!(
        view.read_with(cx, |w, _| matches!(w.form, Some(Form::Merge(_))))?,
        "prompt {:?}",
        status(cx)
    );
    view.update_in(cx, |w, window, cx| {
        w.input
            .update(cx, |e, cx| e.set_text("Fusion depuis le Duo", window, cx));
        w.submit(window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.git_report.as_ref().is_some_and(|r| r
            .merge_head
            .is_none()
            && r.files.len() == 1
            && r.files[0].path == "partiel.txt"
            && !r.files[0].staged))?,
        "commit {:?}",
        status(cx)
    );
    Ok(())
}
