use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
use std::time::Duration;

async fn pause(cx: &mut AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

// Points on the folded Duo in portrait. Dispatch complete GPUI touch sequences.
async fn press(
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

async fn capture(
    mode: &str,
    id: uuid::Uuid,
    name: &str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    if mode == "mac" {
        storage::atomic(
            &storage::data().join(format!("qa-signature-{name}-{id}.ok")),
            b"ready",
        )?;
        pause(cx, 1350).await;
    }
    Ok(())
}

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
    let (editor, commands) = open(view, "prix.ts", cx).await?;
    if mode != "mac" {
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                w.navigation_server().is_none(),
                "unexpected language server"
            );
            w.navigate_symbol(Method::SignatureHelp, window, cx);
            ensure!(w.notice.contains("Ce Mac"), "missing Mac explanation");
            Ok(())
        })??;
        picker_keystroke(view, "cmd-i", cx).await?;
        pause(cx, 160).await;
        ensure!(state(&editor, cx).is_none(), "unpaired signature");
        return Ok(());
    }
    commands.send(Command::SignatureHelp)?;
    ready(view, &editor, 2, 1, cx).await?;
    capture(mode, id, "ts", cx).await?;
    ensure!(
        commands.send(Command::Confirm).is_err(),
        "Return intercepted"
    );
    let original = state(&editor, cx).context("signature")?;
    press(view, 135., 218., cx).await?;
    ensure!(
        state(&editor, cx).is_some_and(|s| s.0 != original.0),
        "touch next"
    );
    press(view, 75., 218., cx).await?;
    ensure!(
        state(&editor, cx) == Some(original.clone()),
        "touch previous"
    );
    commands.send(Command::Next)?;
    ensure!(
        state(&editor, cx).is_some_and(|s| s.0 != original.0 && s.1 != original.1),
        "next overload"
    );
    commands.send(Command::Previous)?;
    ensure!(
        state(&editor, cx) == Some(original.clone()),
        "previous overload"
    );
    picker_keystroke(view, "up", cx).await?;
    ensure!(
        state(&editor, cx).is_some_and(|s| s.0 != original.0),
        "previous wrap"
    );
    picker_keystroke(view, "down", cx).await?;
    ensure!(state(&editor, cx) == Some(original), "next wrap");
    commands.send(Command::Dismiss)?;
    ensure!(state(&editor, cx).is_none(), "close signature");
    pause(cx, 100).await;
    view.update_in(cx, |w, window, cx| {
        w.command(
            view::PanelAction::File("editor::ToggleAutoSignatureHelp"),
            window,
            cx,
        )
    })?;
    ready(view, &editor, 2, 1, cx).await?;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| {
            let text = e.text(cx);
            let start = text[..text.rfind("2, 4").unwrap()].encode_utf16().count();
            e.set_selected_text_range(start..start, window, cx);
        });
    })?;
    ready(view, &editor, 2, 0, cx).await?;
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(editor::actions::ToggleAutoSignatureHelp), cx)
    })?;
    pause(cx, 100).await;
    ensure!(
        editor.read_with(cx, |e, cx| !e.auto_signature_help_enabled(cx))
            && state(&editor, cx).is_none(),
        "disable auto help"
    );
    // A reply requested before the caret moved must not reopen the popup.
    picker_keystroke(view, "cmd-i", cx).await?;
    pause(cx, 60).await;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_selected_text_range(0..0, window, cx))
    })?;
    pause(cx, 1200).await;
    ensure!(state(&editor, cx).is_none(), "stale caret");
    for path in ["calcul.py", "montant.js", "lib.rs"] {
        let (editor, commands) = open(view, path, cx).await?;
        if path == "calcul.py" {
            view.update_in(cx, |w, window, cx| {
                editor.update(cx, |e, cx| {
                    let text = e.text(cx);
                    let start = text.find("count").unwrap();
                    e.replace_text_in_range(Some(start..start + 5), "quantite", window, cx);
                    place(e, window, cx);
                });
                w.command(
                    view::PanelAction::File("editor::ShowSignatureHelp"),
                    window,
                    cx,
                );
            })?;
        } else {
            picker_keystroke(view, "cmd-i", cx).await?;
        }
        ready(view, &editor, 1, 1, cx).await.with_context(|| path)?;
        if path == "calcul.py" {
            ensure!(
                state(&editor, cx).is_some_and(|s| s.1.contains("quantite")),
                "signature from draft"
            );
            capture(mode, id, "py", cx).await?;
        }
        ensure!(
            commands.send(Command::Next).is_err(),
            "arrows intercepted for one signature"
        );
        if path == "calcul.py" {
            press(view, 351., 150., cx).await?;
        } else {
            picker_keystroke(view, "escape", cx).await?;
        }
        ensure!(state(&editor, cx).is_none(), "single signature escape");
        if path == "calcul.py" {
            view.update_in(cx, |_, window, cx| {
                editor.update(cx, |e, cx| e.undo(&Undo, window, cx))
            })?;
        }
    }
    Ok(())
}
fn place(e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let text = e.text(cx);
    let at = text[..text.rfind(", 4").unwrap()].encode_utf16().count() + 2;
    e.set_selected_text_range(at..at, window, cx);
}
async fn open(
    view: &WeakEntity<Workspace>,
    path: &str,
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

fn state(
    editor: &Entity<Editor>,
    cx: &AsyncWindowContext,
) -> Option<(usize, String, usize, Option<usize>)> {
    editor.read_with(cx, |e, _| {
        let p = e.signature_help_popover()?;
        Some((
            p.current_signature,
            p.current_label().to_owned(),
            p.signatures.len(),
            p.active_parameter(),
        ))
    })
}
async fn ready(
    view: &WeakEntity<Workspace>,
    editor: &Entity<Editor>,
    count: usize,
    parameter: usize,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    for _ in 0..400 {
        if state(editor, cx).is_some_and(|s| s.2 == count && s.3 == Some(parameter)) {
            pause(cx, 140).await;
            return Ok(());
        }
        pause(cx, 40).await;
    }
    let notice = view.read_with(cx, |w, _| w.notice.clone())?;
    anyhow::bail!(
        "signature expected {count} / {parameter} got {:?} {notice}",
        state(editor, cx)
    )
}
