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
    let (editor, commands) = open(view, "prix.ts", place, cx).await?;
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let notice = |cx: &AsyncWindowContext| view.read_with(cx, |w, _| w.notice.clone()).unwrap();
    let original = text(cx);
    if mode != "mac" {
        commands.send(Command::Format)?;
        pause(cx, 140).await;
        ensure!(
            notice(cx).contains("Ce Mac") && original == text(cx),
            "unpaired {}",
            notice(cx)
        );
        return Ok(());
    }
    capture("format", mode, id, "before", cx).await?;
    commands.send(Command::Format)?;
    pause(cx, 100).await;
    wait_for_storage(view, cx).await?;
    let full = text(cx);
    ensure!(
        full.contains("let total = prix * quantite;") && full.contains("article = "),
        "full {full:?} {}",
        notice(cx)
    );
    ensure!(notice(cx).is_empty(), "banner shifted code: {}", notice(cx));
    capture("format", mode, id, "after", cx).await?;
    commands.send(Command::Format)?;
    pause(cx, 120).await;
    wait_for_storage(view, cx).await?;
    ensure!(
        text(cx) == full && notice(cx) == "Déjà formaté",
        "no-op {}",
        notice(cx)
    );
    commands.send(Command::Undo)?;
    pause(cx, 150).await;
    ensure!(text(cx) == original, "undo {:?}", text(cx));
    commands.send(Command::Redo)?;
    pause(cx, 150).await;
    ensure!(text(cx) == full, "redo");
    commands.send(Command::Undo)?;
    pause(cx, 150).await;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| {
            let ranges = ["let prix=2;", "let total=prix*quantite;"].map(|needle| {
                let p = original.find(needle).unwrap();
                editor::MultiBufferOffset(p)..editor::MultiBufferOffset(p + needle.len())
            });
            e.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges(ranges)
            });
        });
        window.dispatch_action(Box::new(editor::actions::FormatSelections), cx);
    })?;
    pause(cx, 150).await;
    wait_for_storage(view, cx).await?;
    let selected = text(cx);
    ensure!(
        selected.contains("prix = 2")
            && selected.contains("quantite=3")
            && selected.contains("total = prix * quantite")
            && selected.contains("article="),
        "selections {selected:?} {}",
        notice(cx)
    );
    commands.send(Command::Undo)?;
    pause(cx, 160).await;
    ensure!(text(cx) == original, "selection undo");
    picker_keystroke(view, "cmd-shift-i", cx).await?;
    pause(cx, 100).await;
    wait_for_storage(view, cx).await?;
    ensure!(text(cx) == full, "shortcut {}", notice(cx));
    commands.send(Command::Undo)?;
    pause(cx, 160).await;
    view.update_in(cx, |w, window, cx| {
        w.navigate_symbol(Method::Formatting, window, cx);
        editor.update(cx, |e, cx| e.set_text("let keep=1;\n", window, cx));
    })?;
    wait_for_storage(view, cx).await?;
    ensure!(
        text(cx) == "let keep=1;\n" && notice(cx).contains("modifié pendant"),
        "stale {}",
        notice(cx)
    );
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_text(original, window, cx))
    })?;
    let (rs, keys) = open(view, "main.rs", place, cx).await?;
    keys.send(Command::Format)?;
    pause(cx, 100).await;
    wait_for_storage(view, cx).await?;
    ensure!(
        rs.read_with(cx, |e, cx| e.text(cx).contains("let x = 2;")),
        "rust {}",
        notice(cx)
    );
    keys.send(Command::Undo)?;
    pause(cx, 160).await;
    let (py, keys) = open(view, "calcul.py", place, cx).await?;
    let set =
        |editor: &Entity<Editor>, value: &'static str, cx: &mut AsyncWindowContext| -> Result<()> {
            view.update_in(cx, |_, window, cx| {
                editor.update(cx, |e, cx| e.set_text(value, window, cx))
            })?;
            Ok(())
        };
    let toggle = |cx: &mut AsyncWindowContext| {
        view.update_in(cx, |w, window, cx| {
            w.command(view::PanelAction::File("format-on-save"), window, cx)
        })
    };
    toggle(cx)?;
    set(&py, "x=5\ny=4\n", cx)?;
    pause(cx, 130).await;
    keys.send(Command::Save)?;
    pause(cx, 150).await;
    wait_for_storage(view, cx).await?;
    ensure!(
        py.read_with(cx, |e, cx| e.text(cx) == "x = 5\ny = 4\n"),
        "save {}",
        notice(cx)
    );
    set(&py, "x=5\ny=6\n", cx)?;
    let (other, keys) = open(view, "test.py", place, cx).await?;
    toggle(cx)?;
    set(&other, "p=8\n", cx)?;
    pause(cx, 130).await;
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(workspace::SaveWithoutFormat), cx)
    })?;
    pause(cx, 160).await;
    wait_for_storage(view, cx).await?;
    ensure!(other.read_with(cx, |e, cx| e.text(cx) == "p=8\n"), "bypass");
    keys.send(Command::SaveAll)?;
    pause(cx, 140).await;
    wait_for_storage(view, cx).await?;
    ensure!(
        py.read_with(cx, |e, cx| e.text(cx) == "x = 5\ny = 6\n"),
        "save all {}",
        notice(cx)
    );
    Ok(())
}
