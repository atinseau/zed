use super::semantic_smoke::{capture, open, pause};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

fn place(e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    e.set_selected_text_range(0..0, window, cx);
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
    let (editor, commands) = open(view, "modes.txt", place, cx).await?;
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let original = text(cx);
    let status = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| vim::ios_mode(e, cx));
    if mode != "local" {
        let expected = if mode == "mac" {
            modal::EditingMode::Vim
        } else {
            modal::EditingMode::Helix
        };
        ensure!(
            status(cx) == Some("NORMAL")
                && view.read_with(cx, |w, _| w.settings.editing_mode == expected)?,
            "restart {:?}",
            status(cx)
        );
        view.update_in(cx, |w, window, cx| w.toggle_modal(expected, window, cx))?;
        pause(cx, 160).await;
    }
    ensure!(status(cx).is_none(), "unexpected modal startup");
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(vim::ToggleVimMode), cx)
    })?;
    pause(cx, 290).await;
    ensure!(
        status(cx) == Some("NORMAL"),
        "Vim startup {:?} {:?}",
        status(cx),
        view.read_with(cx, |w, _| (w.settings.editing_mode, w.notice.clone()))?
    );
    send(&commands, "dd", cx).await?;
    ensure!(text(cx) == original, "bulk input became a command");
    send(&commands, "d", cx).await?;
    ensure!(
        status(cx) == Some("…"),
        "pending delete {:?} {:?}",
        status(cx),
        text(cx)
    );
    send(&commands, "w", cx).await?;
    ensure!(
        text(cx) == original.trim_start_matches("alpha "),
        "delete word {:?} {:?}",
        status(cx),
        text(cx)
    );
    send(&commands, "u", cx).await?;
    ensure!(text(cx) == original, "undo {:?}", text(cx));
    for key in ["2", "d", "w"] {
        send(&commands, key, cx).await?;
    }
    ensure!(
        text(cx) == original.trim_start_matches("alpha bravo "),
        "count {:?}",
        text(cx)
    );
    send(&commands, "u", cx).await?;
    ensure!(text(cx) == original, "count undo");
    super::semantic_smoke::press(view, 342., 66., cx).await?;
    ensure!(
        status(cx) == Some("INSERT"),
        "touch insert {:?}",
        status(cx)
    );
    super::semantic_smoke::press(view, 342., 66., cx).await?;
    ensure!(
        status(cx) == Some("NORMAL"),
        "touch escape {:?}",
        status(cx)
    );
    picker_keystroke(view, "i", cx).await?;
    pause(cx, 145).await;
    ensure!(status(cx) == Some("INSERT"), "Vim insert {:?}", status(cx));
    send(&commands, "🍎 ", cx).await?;
    ensure!(text(cx).starts_with("🍎 alpha"), "insert {:?}", text(cx));
    commands.send(Command::Dismiss)?;
    pause(cx, 160).await;
    ensure!(status(cx) == Some("NORMAL"), "escape {:?}", status(cx));
    send(&commands, "u", cx).await?;
    ensure!(text(cx) == original, "undo insertion {:?}", text(cx));
    send(&commands, "v", cx).await?;
    send(&commands, "w", cx).await?;
    ensure!(status(cx) == Some("VISUAL"), "visual {:?}", status(cx));
    capture("modal", mode, id, "vim", cx).await?;
    commands.send(Command::Dismiss)?;
    pause(cx, 160).await;
    let active = |cx: &AsyncWindowContext| {
        view.read_with(cx, |w, _| (w.active, w.tabs[w.active].path.clone()))
            .unwrap()
    };
    let index = active(cx).0;
    let (other, other_keys) = open(view, "autre.txt", place, cx).await?;
    ensure!(
        other.read_with(cx, |e, cx| vim::ios_mode(e, cx)) == Some("NORMAL"),
        "new tab"
    );
    for key in ["g", "T"] {
        send(&other_keys, key, cx).await?;
    }
    ensure!(active(cx).1 == "modes.txt", "gT {:?}", active(cx));
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    for key in ["g", "t"] {
        send(&commands, key, cx).await?;
    }
    ensure!(active(cx).1 == "autre.txt", "gt {:?}", active(cx));
    wait_responder(&other_keys, other.entity_id(), true, cx).await?;
    for key in [(index + 1).to_string().as_str(), "g", "t"] {
        send(&other_keys, key, cx).await?;
    }
    ensure!(active(cx).1 == "modes.txt", "count gt {:?}", active(cx));
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    view.update_in(cx, |w, window, cx| {
        editor.update(cx, |e, cx| place(e, window, cx));
        w.command(
            view::PanelAction::File("workspace::ToggleHelixMode"),
            window,
            cx,
        )
    })?;
    pause(cx, 200).await;
    ensure!(
        status(cx) == Some("NORMAL"),
        "Helix startup {:?}",
        status(cx)
    );
    send(&commands, "x", cx).await?;
    capture("modal", mode, id, "helix", cx).await?;
    send(&commands, "d", cx).await?;
    ensure!(
        text(cx) == "Été 🍎\nDernière ligne\n",
        "Helix delete {:?} {:?}",
        text(cx),
        status(cx)
    );
    send(&commands, "u", cx).await?;
    ensure!(text(cx) == original, "Helix undo {:?}", text(cx));
    send(&commands, "i", cx).await?;
    ensure!(
        status(cx) == Some("INSERT"),
        "Helix insert {:?}",
        status(cx)
    );
    commands.send(Command::Dismiss)?;
    pause(cx, 160).await;
    ensure!(
        status(cx) == Some("NORMAL"),
        "Helix escape {:?}",
        status(cx)
    );
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(vim::ToggleHelixMode), cx)
    })?;
    pause(cx, 210).await;
    ensure!(status(cx).is_none(), "disable {:?}", status(cx));
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| place(e, window, cx))
    })?;
    send(&commands, "dw", cx).await?;
    ensure!(
        text(cx) == format!("dw{original}"),
        "restored {:?}",
        text(cx)
    );
    commands.send(Command::Undo)?;
    pause(cx, 160).await;
    ensure!(text(cx) == original, "standard undo {:?}", text(cx));
    if mode != "sftp" {
        let saved = if mode == "local" {
            modal::EditingMode::Vim
        } else {
            modal::EditingMode::Helix
        };
        view.update_in(cx, |w, window, cx| w.toggle_modal(saved, window, cx))?;
        pause(cx, 350).await;
    }
    Ok(())
}

async fn send(commands: &EditorCommands, text: &str, cx: &mut AsyncWindowContext) -> Result<()> {
    commands.insert_text(text)?;
    pause(cx, 145).await;
    Ok(())
}
