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
    modal_search(view, &other, &other_keys, mode, id, cx).await?;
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
    let (long, long_keys) = open(view, "long.txt", place, cx).await?;
    long_search(view, &long, &long_keys, cx).await?;
    for key in [(index + 1).to_string().as_str(), "g", "t"] {
        send(&long_keys, key, cx).await?;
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
    for key in ["/", "al|br|ch"] {
        send(&commands, key, cx).await?;
    }
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(vim::IosSearchSubmit), cx)
    })?;
    pause(cx, 170).await;
    for (key, at) in [("", 6), ("n", 12), ("N", 6), ("N", 0)] {
        if !key.is_empty() {
            send(&commands, key, cx).await?;
        }
        view.update_in(cx, |_, window, cx| -> Result<()> {
            let range = editor
                .update(cx, |e, cx| e.selected_text_range(false, window, cx))
                .map(|s| s.range);
            ensure!(
                range == Some(at..at + 2) && vim::ios_mode(editor.read(cx), cx) == Some("NORMAL"),
                "Helix search {key} {range:?}"
            );
            Ok(())
        })??;
    }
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

async fn modal_search(
    view: &WeakEntity<Workspace>,
    editor: &Entity<Editor>,
    keys: &EditorCommands,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let check = |at: usize, stage: &str, cx: &mut AsyncWindowContext| -> Result<()> {
        view.update_in(cx, |w, window, cx| {
            let r = editor
                .update(cx, |e, cx| e.selected_text_range(false, window, cx))
                .map(|s| s.range);
            ensure!(
                r == Some(at..at) && w.form.is_none() && w.modal_find.is_none(),
                "{stage}: expected {at}, got {r:?} · {:?} · {:?} · {:?}",
                w.notice,
                vim::ios_mode(editor.read(cx), cx),
                w.modal_find.as_ref().map(|s| &s.position)
            );
            Ok(())
        })?
    };
    let original = editor.read_with(cx, |e, cx| e.text(cx));
    for (key, at) in [("*", 14), ("n", 22), ("N", 14), ("#", 0), ("n", 22)] {
        send(keys, key, cx).await?;
        check(at, key, cx)?;
    }
    send(keys, "2", cx).await?;
    send(keys, "n", cx).await?;
    check(0, "2n", cx)?;
    send(keys, "/", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| matches!(w.form, Some(Form::ModalFind)))?,
        "open /"
    );
    send(keys, "m.t", cx).await?;
    let pos = view.read_with(cx, |w, _| w.modal_find.as_ref().map(|s| s.position.clone()))?;
    ensure!(pos.as_deref() == Some("2/4"), "preview {pos:?}");
    capture("modal", mode, id, "search", cx).await?;
    super::semantic_smoke::press(view, 352., 72., cx).await?;
    check(4, "/m.t", cx)?;
    send(keys, "?", cx).await?;
    send(keys, "\n", cx).await?;
    check(0, "? previous", cx)?;
    send(keys, "/", cx).await?;
    send(keys, "été", cx).await?;
    picker_keystroke(view, "escape", cx).await?;
    pause(cx, 180).await;
    check(0, "cancel", cx)?;
    send(keys, "n", cx).await?;
    check(22, "retained backwards after cancellation", cx)?;
    send(keys, "/", cx).await?;
    send(keys, "[", cx).await?;
    send(keys, "\n", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .modal_find
            .as_ref()
            .is_some_and(|s| s.position == "⚠"))?,
        "bad regex"
    );
    picker_keystroke(view, "escape", cx).await?;
    pause(cx, 180).await;
    check(22, "invalid", cx)?;
    for key in ["d", "/", "été"] {
        send(keys, key, cx).await?;
    }
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| place(e, window, cx))
    })?;
    send(keys, "\n", cx).await?;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == original,
        "stale operator"
    );
    check(0, "stale selection", cx)?;
    for key in ["g", "g", "0", "d", "/", "été", "\n"] {
        send(keys, key, cx).await?;
    }
    let cut = editor.read_with(cx, |e, cx| e.text(cx));
    ensure!(cut == "été mot\n", "operator slash {cut:?}");
    send(keys, "u", cx).await?;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == original,
        "search undo"
    );
    for key in ["g", "g", "0", "v", "/", "🍎", "\n"] {
        send(keys, key, cx).await?;
    }
    view.update_in(cx, |_, window, cx| -> Result<()> {
        let r = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .map(|s| s.range);
        ensure!(
            r == Some(0..13) && vim::ios_mode(editor.read(cx), cx) == Some("VISUAL"),
            "visual slash {r:?}"
        );
        Ok(())
    })??;
    keys.send(Command::Dismiss)?;
    pause(cx, 150).await;
    Ok(())
}

async fn long_search(
    view: &WeakEntity<Workspace>,
    editor: &Entity<Editor>,
    keys: &EditorCommands,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let scroll = |cx: &mut AsyncWindowContext| {
        view.update_in(cx, |_, _, cx| {
            editor.update(cx, |e, cx| e.scroll_position(cx).y)
        })
    };
    let original = editor.read_with(cx, |e, cx| e.text(cx));
    ensure!(original.len() > 8192, "large fixture");
    for key in ["/", "fin"] {
        send(keys, key, cx).await?;
    }
    pause(cx, 220).await;
    ensure!(scroll(cx)? > 2400., "large preview scroll {}", scroll(cx)?);
    picker_keystroke(view, "escape", cx).await?;
    pause(cx, 200).await;
    ensure!(scroll(cx)? < 1., "restore scroll {}", scroll(cx)?);
    for key in ["d", "/", "fin"] {
        send(keys, key, cx).await?;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.submit_return(window, cx);
        ensure!(
            w.modal_find.as_ref().is_some_and(|s| s.position == "…"),
            "must run async"
        );
        editor.update(cx, |e, cx| e.set_text(format!("A{original}"), window, cx));
        Ok(())
    })??;
    pause(cx, 360).await;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == format!("A{original}")
            && view.read_with(cx, |w, _| w.modal_find.is_none()
                && w.form.is_none()
                && w.notice.contains("cible"))?,
        "stale revision changed the file"
    );
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.set_text(original.clone(), window, cx);
            place(e, window, cx);
        })
    })?;
    pause(cx, 180).await;
    for key in ["/", "fin", "\n"] {
        send(keys, key, cx).await?;
    }
    pause(cx, 200).await;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let r = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .map(|s| s.range);
        ensure!(
            r == Some(15006..15006) && w.form.is_none(),
            "commit long search {r:?}"
        );
        Ok(())
    })??;
    Ok(())
}
