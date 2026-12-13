use super::semantic_smoke::{capture, open, pause};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

fn place(e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let text = e.text(cx);
    let at = text[..text.rfind(" = total").unwrap()]
        .encode_utf16()
        .count();
    e.set_selected_text_range(at..at, window, cx);
}

async fn ready(
    view: &WeakEntity<Workspace>,
    editor: &Entity<Editor>,
    labels: &[&str],
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    for _ in 0..700 {
        let items = editor.read_with(cx, |e, cx| e.paired_hint_labels(cx));
        if labels
            .iter()
            .all(|wanted| items.iter().any(|label| label.trim() == *wanted))
        {
            pause(cx, 120).await;
            return Ok(());
        }
        pause(cx, 20).await;
    }
    anyhow::bail!(
        "Missing hints {labels:?} {:?} {:?}",
        editor.read_with(cx, |e, cx| (
            e.inlay_hints_enabled(),
            e.paired_hint_labels(cx)
        )),
        view.read_with(cx, |w, _| w.notice.clone())?
    )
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
            w.navigate_symbol(Method::InlayHint, window, cx);
            ensure!(w.notice.contains("Ce Mac"), "missing Mac explanation");
            Ok(())
        })??;
        picker_keystroke(view, "ctrl-:", cx).await?;
        pause(cx, 160).await;
        ensure!(
            editor.read_with(cx, |e, cx| e.paired_hint_labels(cx).is_empty()),
            "unpaired menu"
        );
        return Ok(());
    }
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let original = text(cx);
    commands.send(Command::InlayHints)?;
    ready(view, &editor, &[": number", "prix:", "nb:"], cx).await?;
    ensure!(
        !editor.read_with(cx, |e, _| e.has_editable_paired_hint()),
        "display-only TypeScript"
    );
    capture("hint", mode, id, "ts", cx).await?;
    for (width, height) in [
        (376., 526.),
        (638., 294.),
        (624., 802.),
        (828., 504.),
        (376., 526.),
    ] {
        let size = gpui::size(px(width), px(height));
        PANE_FRAME.set(Some(size));
        view.update_in(cx, |_, window, cx| {
            window.refresh();
            cx.notify();
        })?;
        pause(cx, 190).await;
        view.update_in(cx, |_, window, cx| {
            editor.update(cx, |e, cx| -> Result<()> {
                let bounds = e.last_bounds().context("missing editor geometry")?;
                ensure!(
                    (bounds.size.width - size.width).abs() < px(2.)
                        && (bounds.size.height - size.height).abs() < px(2.),
                    "hint viewport {:?} vs {:?}",
                    bounds.size,
                    size
                );
                let display = e.display_text(cx);
                ensure!(
                    display.contains("prix: 2") && display.contains("nb: 4"),
                    "missing inline parameters {display:?}"
                );
                let length = original.encode_utf16().count();
                ensure!(
                    e.text_for_range(0..length, &mut None, window, cx)
                        .as_deref()
                        == Some(original.as_str()),
                    "visible label in text input"
                );
                Ok(())
            })
        })??;
    }
    PANE_FRAME.set(None);
    view.update_in(cx, |_, window, cx| {
        window.refresh();
        editor.update(cx, |e, cx| {
            e.set_selected_text_range(0..original.encode_utf16().count(), window, cx)
        });
        window.dispatch_action(Box::new(editor::actions::Copy), cx);
    })?;
    pause(cx, 170).await;
    ensure!(
        view.read_with(cx, |_, cx| cx
            .read_from_clipboard()
            .and_then(|item| item.text()))?
            .as_deref()
            == Some(original.as_str()),
        "copied hints"
    );
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| place(e, window, cx))
    })?;
    view.update_in(cx, |w, window, cx| w.accept_hint(window, cx))?;
    ensure!(text(cx) == original, "informational label inserted");
    picker_keystroke(view, "ctrl-:", cx).await?;
    pause(cx, 140).await;
    ensure!(
        editor.read_with(cx, |e, cx| !e.inlay_hints_enabled()
            && e.paired_hint_labels(cx).is_empty()),
        "hide"
    );
    commands.send(Command::InlayHints)?;
    pause(cx, 110).await;
    commands.send(Command::InlayHints)?;
    pause(cx, 1100).await;
    ensure!(
        editor.read_with(cx, |e, cx| !e.inlay_hints_enabled()
            && e.paired_hint_labels(cx).is_empty()),
        "stale response"
    );

    let (python, keys) = open(view, "calcul.py", place, cx).await?;
    let py = |cx: &AsyncWindowContext| python.read_with(cx, |e, cx| e.text(cx));
    let before = py(cx);
    view.update_in(cx, |w, window, cx| {
        w.command(
            view::PanelAction::File(Method::InlayHint.command()),
            window,
            cx,
        )
    })?;
    ready(view, &python, &[": int", "prix=", "nb="], cx).await?;
    capture("hint", mode, id, "py", cx).await?;
    ensure!(before == py(cx), "hints changed source");
    view.update_in(cx, |w, window, cx| {
        python.update(cx, |e, cx| {
            let cursors = [" = total", "2, 4", "4)"].map(|needle| {
                let p = editor::MultiBufferOffset(before.rfind(needle).unwrap());
                p..p
            });
            e.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges(cursors)
            });
        });
        w.command(
            view::PanelAction::File("editor::AcceptInlayHint"),
            window,
            cx,
        );
    })?;
    pause(cx, 120).await;
    ensure!(
        py(cx) == before.replace("calc = total(2, 4)", "calc: int = total(prix=2, nb=4)"),
        "multicursor {:?}",
        py(cx)
    );
    keys.send(Command::Undo)?;
    pause(cx, 160).await;
    ensure!(before == py(cx), "undo");
    ready(view, &python, &[": int", "prix=", "nb="], cx).await?;
    keys.send(Command::InlayHints)?;
    pause(cx, 160).await;
    let (rust, keys) = open(view, "lib.rs", place, cx).await?;
    let rs = |cx: &AsyncWindowContext| rust.read_with(cx, |e, cx| e.text(cx));
    let before = rs(cx);
    picker_keystroke(view, "ctrl-:", cx).await?;
    ready(view, &rust, &[": i32", "prix:", "nb:"], cx).await?;
    view.update_in(cx, |_, window, cx| {
        rust.update(cx, |e, cx| {
            e.accept_inlay_hint(&editor::actions::AcceptInlayHint, window, cx)
        })
    })?;
    pause(cx, 150).await;
    ensure!(
        rs(cx) == before.replace("let sum =", "let sum: i32 ="),
        "Rust resolved {:?}",
        rs(cx)
    );
    keys.send(Command::Undo)?;
    pause(cx, 150).await;
    ensure!(rs(cx) == before, "Rust undo");
    keys.send(Command::InlayHints)?;
    Ok(())
}
