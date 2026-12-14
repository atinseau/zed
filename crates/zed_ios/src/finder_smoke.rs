use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
type View = WeakEntity<Workspace>;
const DRAFT: &str = "# Recherche\nCafé non enregistré\n";

async fn query(view: &View, text: &'static str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::QuickOpen)),
            "Recherche fermée · {}",
            w.notice
        );
        w.input
            .update(cx, |field, cx| field.set_text(text, win, cx));
        Ok(())
    })??;
    wait_finder(view, cx, text).await?;
    pause(cx, 160).await;
    Ok(())
}

async fn keyboard(view: &View, commands: &EditorCommands, cx: &mut Cx) -> Result<gpui::EntityId> {
    let field = view.update_in(cx, |w, win, cx| {
        win.focus(&w.input.focus_handle(cx), cx);
        win.request_virtual_keyboard();
        cx.notify();
        w.input.entity_id()
    })?;
    wait_responder(commands, field, false, cx).await?;
    Ok(field)
}

async fn ready(view: &View, cx: &mut Cx) -> Result<()> {
    for _ in 0..250 {
        pause(cx, 60).await;
        if view.read_with(cx, |w, _| w.finder.opening.is_none() && !w.busy)? {
            pause(cx, 160).await;
            return Ok(());
        }
    }
    anyhow::bail!("Délai de lecture dépassé")
}

fn selection(view: &View, cx: &mut Cx) -> Result<usize> {
    view.read_with(cx, |w, _| w.finder.selected)
}

async fn quick(view: &View, cx: &mut Cx) -> Result<()> {
    key(view, "cmd-p", cx).await?;
    wait_finder(view, cx, "").await?;
    Ok(())
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("SFTP")?
            };
            w.open_project(Project::Server(remote), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = open(view, "guide.md", |_, _, _| {}, cx).await?;
    view.update_in(cx, |_, win, cx| {
        editor.update(cx, |e, cx| e.set_text(DRAFT, win, cx))
    })?;
    commands.send(Command::QuickOpen)?;
    query(view, "team/", cx).await?;
    let (field, rows, layout) = view.update_in(cx, |w, win, cx| -> Result<_> {
        let focus = w.input.focus_handle(cx);
        ensure!(
            win.is_action_available_in(&finder::SelectPrevious, &focus, cx)
                && win.is_action_available_in(&finder::OpenWithoutDismiss, &focus, cx),
            "Finder actions"
        );
        ensure!(
            w.finder.rows.len() == 3,
            "initial · {:?} · {}",
            w.finder.rows,
            w.finder.message
        );
        win.dismiss_virtual_keyboard();
        Ok((
            w.input.entity_id(),
            w.finder.rows.clone(),
            (
                win.viewport_size(),
                win.insets().safe_area,
                w.wide_layout(win),
            ),
        ))
    })??;
    pause(cx, 400).await;
    eprintln!(
        "ZED_FINDER_LAYOUT {mode} · {:?} · {:?} · wide={}",
        layout.0, layout.1, layout.2
    );
    key(view, "cmd-shift-p", cx).await?;
    ensure!(selection(view, cx)? == 2, "previous wrap");
    key(view, "cmd-p", cx).await?;
    ensure!(selection(view, cx)? == 0, "next wrap");
    key(view, "cmd-shift-i", cx).await?;
    wait_finder(view, cx, "team/").await?;
    ensure!(
        view.read_with(cx, |w, _| w.finder.rows.len() == 4 && w.finder.ignored)?,
        "ignored"
    );
    key(view, "cmd-shift-i", cx).await?;
    wait_finder(view, cx, "team/").await?;
    tap(view, "finder-menu", cx).await?;
    capture("ff", mode, id, "menu", cx).await?;
    tap(view, "finder-stay", cx).await?;
    ready(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.input.entity_id() == field
                && w.input.focus_handle(cx).is_focused(win)
                && w.tabs
                    .get(w.active)
                    .is_some_and(|t| Some(&t.path) == rows.first())
                && w.finder.rows == rows
                && w.finder.selected == 0
                && w.input.read(cx).text(cx) == "team/",
            "stay · {} · {}",
            w.notice,
            w.finder.failure
        );
        Ok(())
    })??;
    capture("ff", mode, id, "stay", cx).await?;
    query(view, "team/beta.txt:2:3", cx).await?;
    key(view, "cmd-enter", cx).await?;
    ready(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("open beta")?;
        let cursor = tab
            .editor
            .update(cx, |e, cx| e.selected_text_range(false, win, cx));
        ensure!(
            tab.path == "team/beta.txt"
                && cursor.map(|s| s.range) == Some(13..13)
                && w.input.entity_id() == field
                && w.input.focus_handle(cx).is_focused(win),
            "line and column · {} · {}",
            tab.path,
            w.finder.failure
        );
        Ok(())
    })??;

    query(view, "unused.txt", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.open_matches(finder::Destination::Stay, win, cx);
        w.input.update(cx, |e, cx| e.set_text("guide.md", win, cx));
        w.filter_paths(cx);
    })?;
    wait_finder(view, cx, "guide.md").await?;
    key(view, "cmd-shift-s", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.finder.multi)?, "multi-select");
    tap(view, "finder-first", cx).await?;
    query(view, "team/gamma.txt", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.finder.rows == ["guide.md", "team/gamma.txt"] && w.finder.marked == ["guide.md"],
            "query · {:?}",
            w.finder.rows
        );
        Ok(())
    })??;
    ensure!(
        keyboard(view, &commands, cx).await? == field,
        "field changed"
    );
    commands.send(Command::Next)?;
    view.update_in(cx, |_, win, _| win.dismiss_virtual_keyboard())?;
    key(view, "tab", cx).await?;
    ensure!(selection(view, cx)? == 0, "tab advance");
    query(view, "docs/plan.md", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.finder.rows == ["guide.md", "team/gamma.txt", "docs/plan.md"]
                && w.finder.marked.len() == 2,
            "batch · {:?}",
            w.finder.rows
        );
        Ok(())
    })??;
    capture("ff", mode, id, "multi", cx).await?;
    tap(view, "finder-open", cx).await?;
    ready(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let active = w.tabs.get(w.active).context("batch")?;
        ensure!(
            active.path == "team/gamma.txt"
                && w.form.is_none()
                && w.finder.marked.is_empty()
                && w.tabs.iter().filter(|t| t.path == "guide.md").count() == 1
                && !w
                    .tabs
                    .iter()
                    .any(|t| matches!(t.path.as_str(), "unused.txt" | "docs/plan.md"))
                && active.editor.focus_handle(cx).is_focused(win),
            "batch result · {} · {}",
            active.path,
            w.finder.failure
        );
        Ok(())
    })??;

    quick(view, cx).await?;
    query(view, "gone.txt", cx).await?;
    capture("ff", "mac", id, "removed", cx).await?;
    key(view, "cmd-enter", cx).await?;
    ready(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| !w.finder.failure.is_empty()
            && matches!(w.form, Some(Form::QuickOpen))
            && !w.tabs.iter().any(|t| t.path == "gone.txt"))?,
        "deleted file"
    );
    view.update_in(cx, |_, win, _| win.dismiss_virtual_keyboard())?;
    pause(cx, 300).await;
    capture("ff", mode, id, "missing", cx).await?;
    query(view, "docs/plan.md", cx).await?;
    tap(view, "finder-menu", cx).await?;
    tap(view, "finder-multi", cx).await?;
    tap(view, "finder-first", cx).await?;
    key(view, "cmd-shift-s", cx).await?;
    wait_finder(view, cx, "docs/plan.md").await?;
    ensure!(
        view.read_with(cx, |w, _| !w.finder.multi && w.finder.marked.is_empty())?,
        "clear"
    );
    key(view, "escape", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none()
            && !w.tabs.iter().any(|t| t.path == "docs/plan.md"))?,
        "escape"
    );

    quick(view, cx).await?;
    query(view, "docs/plan.md", cx).await?;
    key(view, "tab", cx).await?;
    query(view, "guide.md", cx).await?;
    key(view, "down", cx).await?;
    key(view, "tab", cx).await?;
    tap(view, "finder-menu", cx).await?;
    tap(view, "finder-right", cx).await?;
    ready(view, cx).await?;
    pause(cx, 250).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.form.is_none()
                && w.tabs
                    .get(w.active)
                    .is_some_and(|t| t.editor == editor && t.dirty)
                && editor.read(cx).text(cx) == DRAFT
                && w.tabs.iter().any(|t| t.path == "docs/plan.md")
                && w.split.as_ref().is_some_and(|s| s.columns
                    && s.second
                    && w.tabs
                        .iter()
                        .any(|t| t.editor.entity_id() == s.other && t.path == "team/gamma.txt")),
            "split · {} · {}",
            w.notice,
            w.finder.failure
        );
        ensure!(win.viewport_size() == layout.0, "layout");
        Ok(())
    })??;
    super::entry_open_smoke::visible_pair(view, mode, "finder", cx).await?;
    capture("ff", mode, id, "split", cx).await?;
    for (shortcut, native, columns, second) in [
        ("cmd-h", Command::FinderLeft, true, false),
        ("cmd-k", Command::FinderUp, false, false),
        ("cmd-j", Command::FinderDown, false, true),
        ("cmd-l", Command::FinderRight, true, true),
    ] {
        for via_uikit in [false, true] {
            quick(view, cx).await?;
            query(view, "team/beta.txt", cx).await?;
            if via_uikit {
                keyboard(view, &commands, cx).await?;
                commands.send(native)?;
            } else {
                key(view, shortcut, cx).await?;
            }
            ready(view, cx).await?;
            ensure!(
                view.read_with(cx, |w, _| w.form.is_none()
                    && w.split
                        .as_ref()
                        .is_some_and(|s| s.columns == columns && s.second == second))?,
                "split {shortcut}, UIKit={via_uikit}"
            );
        }
    }
    quick(view, cx).await?;
    query(view, "team/", cx).await?;
    let field = keyboard(view, &commands, cx).await?;
    commands.send(Command::FinderMenu)?;
    ensure!(view.read_with(cx, |w, _| w.finder.menu)?, "UIKit menu");
    pause(cx, 150).await;
    commands.send(Command::FinderMenu)?;
    ensure!(
        view.read_with(cx, |w, _| !w.finder.menu)?,
        "UIKit close menu"
    );
    commands.send(Command::FinderPrevious)?;
    ensure!(selection(view, cx)? == 2, "UIKit reverse");
    commands.send(Command::FinderNext)?;
    ensure!(selection(view, cx)? == 0, "UIKit next");
    commands.send(Command::FinderMulti)?;
    commands.send(Command::FinderMark)?;
    ensure!(
        view.read_with(cx, |w, _| w.finder.marked.len() == 1
            && w.finder.selected == 1)?,
        "UIKit mark"
    );
    commands.send(Command::FinderMulti)?;
    wait_finder(view, cx, "team/").await?;
    commands.send(Command::FinderIgnored)?;
    wait_finder(view, cx, "team/").await?;
    ensure!(
        view.read_with(cx, |w, _| w.finder.rows.len() == 4)?,
        "UIKit ignored"
    );
    commands.send(Command::FinderStay)?;
    ready(view, cx).await?;
    wait_responder(&commands, field, false, cx).await?;
    commands.send(Command::FinderNext)?;
    let next = view
        .read_with(cx, |w, _| w.finder.rows.get(w.finder.selected).cloned())?
        .context("target")?;
    commands.send(Command::ReleaseFinder)?;
    ready(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none()
            && w.tabs.get(w.active).is_some_and(|t| t.path == next))?,
        "UIKit release"
    );
    eprintln!(
        "ZED_FINDER_OK {mode} · UIKit · GPUI · touch · cycle · stay · UTF-16 · ignored · multi · draft · cancel · stale · missing · four splits · release"
    );
    Ok(())
}
