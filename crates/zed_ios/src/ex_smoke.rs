use super::semantic_smoke::{capture, open, pause, press};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

fn place(e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    e.set_selected_text_range(0..0, window, cx);
}
async fn send(keys: &EditorCommands, text: &str, cx: &mut AsyncWindowContext) -> Result<()> {
    keys.insert_text(text)?;
    pause(cx, 140).await;
    Ok(())
}
async fn start(
    view: &WeakEntity<Workspace>,
    keys: &EditorCommands,
    prefix: &str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    send(keys, ":", cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| matches!(w.form, Some(Form::Ex))
            && w.input.read(cx).text(cx) == prefix)?,
        "Ex prompt {prefix:?} {:?}",
        view.read_with(cx, |w, cx| (
            w.notice.clone(),
            w.input.read(cx).text(cx),
            vim::ios_mode(w.tabs[w.active].editor.read(cx), cx)
        ))?
    );
    Ok(())
}
async fn command(
    view: &WeakEntity<Workspace>,
    keys: &EditorCommands,
    text: &str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    start(view, keys, "", cx).await?;
    send(keys, text, cx).await?;
    send(keys, "\n", cx).await?;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none())?,
        "Ex {text:?} {:?}",
        view.read_with(cx, |w, _| w.notice.clone())?
    );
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
    let (editor, keys) = open(view, "notes.txt", place, cx).await?;
    view.update_in(cx, |w, window, cx| {
        w.toggle_modal(modal::EditingMode::Vim, window, cx)
    })?;
    pause(cx, 240).await;
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let original = text(cx);
    let status = |cx: &AsyncWindowContext| {
        view.read_with(cx, |w, cx| {
            (w.notice.clone(), vim::ios_mode(editor.read(cx), cx))
        })
        .unwrap()
    };
    command(view, &keys, "2", cx).await?;
    let caret = view.update_in(cx, |_, window, cx| {
        editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .map(|s| s.range)
    })?;
    ensure!(caret == Some(11..11), "line 2 {caret:?} {:?}", status(cx));
    for key in ["m", "a", "g", "g", "'", "a"] {
        send(&keys, key, cx).await?;
    }
    let marked = view.update_in(cx, |_, window, cx| {
        editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .map(|s| s.range)
    })?;
    ensure!(marked == Some(11..11), "mark {marked:?}");
    command(view, &keys, "1", cx).await?;
    command(view, &keys, "%s/12/z/gn", cx).await?;
    ensure!(
        text(cx) == original && status(cx).0.starts_with("4 résultat"),
        "count {:?}",
        status(cx)
    );
    start(view, &keys, "", cx).await?;
    picker_keystroke(view, "up", cx).await?;
    pause(cx, 110).await;
    ensure!(
        view.read_with(cx, |w, cx| w.input.read(cx).text(cx) == "%s/12/z/gn")?,
        "history"
    );
    picker_keystroke(view, "escape", cx).await?;
    pause(cx, 180).await;
    send(&keys, "2", cx).await?;
    start(view, &keys, ".,.+1", cx).await?;
    send(&keys, r"s/\(1\)2/X\1/", cx).await?;
    capture("ex", mode, id, "command", cx).await?;
    press(view, 352., 72., cx).await?;
    pause(cx, 160).await;
    ensure!(
        text(cx) == "Zulu X1 12\nalpha X1\nÉté 🍎 12\n",
        "counted capture {:?} {:?}",
        text(cx),
        status(cx)
    );
    send(&keys, "u", cx).await?;
    ensure!(text(cx) == original, "undo group {:?}", text(cx));
    for key in ["g", "g", "0", "V", "j"] {
        send(&keys, key, cx).await?;
    }
    start(view, &keys, "'<,'>", cx).await?;
    send(&keys, "s/12/99/g", cx).await?;
    send(&keys, "\n", cx).await?;
    ensure!(
        text(cx) == "Zulu 99 99\nalpha 99\nÉté 🍎 12\n",
        "visual {:?} {:?}",
        text(cx),
        status(cx)
    );
    send(&keys, "u", cx).await?;
    ensure!(text(cx) == original, "undo visual {:?}", text(cx));
    command(view, &keys, "1,2sort i", cx).await?;
    ensure!(
        text(cx) == "alpha 12\nZulu 12 12\nÉté 🍎 12\n",
        "sort {:?} {:?}",
        text(cx),
        status(cx)
    );
    send(&keys, "u", cx).await?;
    ensure!(text(cx) == original, "undo sort {:?}", text(cx));
    command(view, &keys, "set gd", cx).await?;
    command(view, &keys, "1s/12/ ", cx).await?;
    ensure!(
        text(cx) == "Zulu    \nalpha 12\nÉté 🍎 12\n",
        "gdefault + spaces {:?} {:?}",
        text(cx),
        status(cx)
    );
    send(&keys, "u", cx).await?;
    command(view, &keys, "set nogd", cx).await?;
    command(view, &keys, "2s#ALPHA#Beta#i", cx).await?;
    ensure!(
        text(cx) == original.replace("alpha", "Beta"),
        "delimiter case {:?}",
        text(cx)
    );
    send(&keys, "u", cx).await?;
    command(view, &keys, "delmarks a", cx).await?;
    for invalid in [
        "%s/12",
        "%s/12/9/z",
        "w!",
        "!echo test",
        "'a",
        "set invalid",
    ] {
        start(view, &keys, "", cx).await?;
        send(&keys, invalid, cx).await?;
        send(&keys, "\n", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.error && matches!(w.form, Some(Form::Ex)))?
                && text(cx) == original,
            "invalid {invalid}"
        );
        picker_keystroke(view, "escape", cx).await?;
        pause(cx, 170).await;
    }
    for trial in 0..3 {
        start(view, &keys, "", cx).await?;
        send(&keys, "%s/12/34/gc", cx).await?;
        send(&keys, "\n", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w
                .ex
                .as_ref()
                .and_then(|s| s.review_position())
                .is_some_and(|s| s.starts_with("1/4")))?,
            "confirm {:?}",
            status(cx)
        );
        if trial == 0 {
            capture("ex", mode, id, "confirm", cx).await?;
        }
        picker_keystroke(view, "y", cx).await?;
        pause(cx, 120).await;
        ensure!(text(cx) == original, "early edit");
        if trial == 0 {
            picker_keystroke(view, "escape", cx).await?;
        } else if trial == 1 {
            view.update_in(cx, |_, window, cx| {
                editor.update(cx, |e, cx| e.set_text(format!("A{original}"), window, cx))
            })?;
            picker_keystroke(view, "a", cx).await?;
            pause(cx, 140).await;
            ensure!(
                text(cx) == format!("A{original}") && status(cx).0.contains("cible"),
                "stale {:?}",
                status(cx)
            );
            view.update_in(cx, |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.set_text(original.clone(), window, cx);
                    place(e, window, cx)
                })
            })?;
        } else {
            press(view, 303., 72., cx).await?;
            pause(cx, 100).await;
            picker_keystroke(view, "a", cx).await?;
            pause(cx, 170).await;
            ensure!(
                text(cx) == "Zulu 34 12\nalpha 34\nÉté 🍎 34\n",
                "confirm batch {:?} {:?}",
                text(cx),
                status(cx)
            );
            send(&keys, "u", cx).await?;
        }
        pause(cx, 180).await;
        ensure!(text(cx) == original, "trial {trial}");
    }
    command(view, &keys, "%s/12/34/g", cx).await?;
    ensure!(text(cx) == original.replace("12", "34"), "substitute all");
    command(view, &keys, "w", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| !w.tabs[w.active].dirty)?,
        "save {:?}",
        status(cx)
    );
    for (name, target) in [
        ("Ex", Panel::Files),
        ("AI", Panel::Agent),
        ("Git", Panel::Git),
    ] {
        command(view, &keys, name, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                w.panel == target && w.compact_panel,
                "panel {name} {:?}",
                w.notice
            );
            w.toggle(target, window, cx);
            w.focus(window, cx);
            window.request_virtual_keyboard();
            Ok(())
        })??;
        wait_responder(&keys, editor.entity_id(), true, cx).await?;
        pause(cx, 150).await;
    }
    let (peer, peer_keys) = open(view, "autre.txt", place, cx).await?;
    command(view, &peer_keys, "bp", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].editor == editor)?,
        "bp"
    );
    wait_responder(&keys, editor.entity_id(), true, cx).await?;
    command(view, &keys, "bn", cx).await?;
    wait_responder(&peer_keys, peer.entity_id(), true, cx).await?;
    command(view, &peer_keys, "s/Pair/Second/", cx).await?;
    start(view, &peer_keys, "", cx).await?;
    send(&peer_keys, "q", cx).await?;
    send(&peer_keys, "\n", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| matches!(w.form, Some(Form::Close(..))))?,
        "dirty close"
    );
    view.update_in(cx, |w, window, cx| w.dismiss(window, cx))?;
    pause(cx, 180).await;
    command(view, &peer_keys, "wq", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| !w.tabs.iter().any(|t| t.editor == peer))?,
        "wq"
    );
    Ok(())
}
