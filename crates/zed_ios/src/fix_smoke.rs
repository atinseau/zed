use super::semantic_smoke::{capture, open, pause, press};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

fn place(e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let text = e.text(cx);
    let at = text[..text
        .rfind(if text.contains("amunt") {
            "amunt"
        } else if text.contains("import os") {
            "os"
        } else {
            "sum"
        })
        .unwrap()]
        .encode_utf16()
        .count()
        + 1;
    e.set_selected_text_range(at..at, window, cx);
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
    let (editor, commands) = open(view, "prix.ts", place, cx).await?;
    if mode != "mac" {
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                w.navigation_server().is_none(),
                "unexpected language server"
            );
            w.navigate_symbol(Method::CodeAction, window, cx);
            ensure!(w.notice.contains("Ce Mac"), "missing Mac explanation");
            Ok(())
        })??;
        picker_keystroke(view, "cmd-.", cx).await?;
        pause(cx, 160).await;
        ensure!(
            !editor.read_with(cx, |e, _| e.has_visible_code_actions_menu()),
            "unpaired menu"
        );
        return Ok(());
    }
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let original = text(cx);
    let corrected = original.replace("amunt", "amount");
    commands.send(Command::CodeActions)?;
    editor_menu(
        view,
        &editor,
        "TS",
        Editor::has_visible_code_actions_menu,
        cx,
    )
    .await?;
    capture("fix", mode, id, "menu", cx).await?;
    commands.send(Command::Dismiss)?;
    pause(cx, 150).await;
    ensure!(
        text(cx) == original && !editor.read_with(cx, |e, _| e.has_visible_code_actions_menu()),
        "dismiss"
    );
    picker_keystroke(view, "cmd-.", cx).await?;
    let pt = editor_menu(
        view,
        &editor,
        "GPUI",
        Editor::has_visible_code_actions_menu,
        cx,
    )
    .await?;
    press(view, pt.x.into(), pt.y.into(), cx).await?;
    ensure!(
        text(cx) == corrected,
        "touch correction {:?} {:?}",
        text(cx),
        view.read_with(cx, |w, _| w.notice.clone())?
    );
    capture("fix", mode, id, "result", cx).await?;
    commands.send(Command::Undo)?;
    pause(cx, 130).await;
    ensure!(text(cx) == original, "undo");
    commands.send(Command::Redo)?;
    pause(cx, 130).await;
    ensure!(text(cx) == corrected, "redo");
    commands.send(Command::Undo)?;
    pause(cx, 130).await;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| place(e, window, cx))
    })?;
    pause(cx, 100).await;
    commands.send(Command::CodeActions)?;
    editor_menu(
        view,
        &editor,
        "stale",
        Editor::has_visible_code_actions_menu,
        cx,
    )
    .await?;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_selected_text_range(0..0, window, cx))
    })?;
    pause(cx, 170).await;
    ensure!(
        !editor.read_with(cx, |e, _| e.has_visible_code_actions_menu()) && text(cx) == original,
        "stale action"
    );
    for (path, expected) in [
        ("calcul.py", "# pyright: ignore[reportUnusedImport]"),
        ("lib.rs", "sum: i32"),
    ] {
        let (e, commands) = open(view, path, place, cx).await?;
        view.update_in(cx, |w, window, cx| {
            w.command(
                view::PanelAction::File(Method::CodeAction.command()),
                window,
                cx,
            )
        })?;
        editor_menu(view, &e, path, Editor::has_visible_code_actions_menu, cx).await?;
        if path == "calcul.py" {
            commands.send(Command::Next)?;
            commands.send(Command::Previous)?;
            commands.send(Command::Confirm)?;
        } else {
            picker_keystroke(view, "enter", cx).await?;
        }
        pause(cx, 180).await;
        ensure!(
            e.read_with(cx, |e, cx| e.text(cx).contains(expected)),
            "{path} confirm {:?}",
            e.read_with(cx, |e, cx| e.text(cx))
        );
        commands.send(Command::Undo)?;
        pause(cx, 150).await;
    }
    Ok(())
}
