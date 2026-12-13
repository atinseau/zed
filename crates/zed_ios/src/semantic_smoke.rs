use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
use std::time::Duration;

pub(super) async fn pause(cx: &mut AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

// Points on the folded Duo in portrait. Dispatch complete GPUI touch sequences.
pub(super) async fn press(
    view: &WeakEntity<Workspace>,
    x: f32,
    y: f32,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(gpui::point(px(x), px(y)), window, cx);
            let _ = tx.send(());
        });
        cx.notify();
    })?;
    rx.await?;
    pause(cx, 140).await;
    Ok(())
}

pub(super) async fn capture(
    scenario: &str,
    mode: &str,
    id: uuid::Uuid,
    name: &str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    if mode == "mac" {
        storage::atomic(
            &storage::data().join(format!("qa-{scenario}-{name}-{id}.ok")),
            b"ready",
        )?;
        pause(cx, 1350).await;
    }
    Ok(())
}

pub(super) async fn open(
    view: &WeakEntity<Workspace>,
    path: &str,
    place: fn(&mut Editor, &mut Window, &mut Context<Editor>),
    cx: &mut AsyncWindowContext,
) -> Result<(Entity<Editor>, EditorCommands)> {
    view.update_in(cx, |w, window, cx| {
        w.sidebar = false;
        w.compact_panel = false;
        w.choose(path.into(), false, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        let tab = w.tabs.get(w.active).context("file")?;
        ensure!(tab.path == path, "open {path}");
        window.focus(&tab.editor.focus_handle(cx), cx);
        tab.editor.update(cx, |e, cx| place(e, window, cx));
        window.request_virtual_keyboard();
        Ok((
            tab.editor.clone(),
            EditorCommands::for_window(window).context("UIKit")?,
        ))
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    pause(cx, 170).await;
    Ok((editor, commands))
}
