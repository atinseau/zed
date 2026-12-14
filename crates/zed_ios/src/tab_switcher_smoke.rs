use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use view::tab_switcher::{OpenInActivePane, ToggleAll};
type View = WeakEntity<Workspace>;

fn check(view: &View, expected: &[&str], selected: usize, cx: &mut Cx) -> Result<()> {
    view.read_with(cx, |w, _| -> Result<()> {
        let (paths, index) = w.tab_selection().context("missing tab picker")?;
        ensure!(
            paths == expected && index == selected,
            "expected {expected:?} {selected}, got {paths:?} {index}"
        );
        Ok(())
    })?
}

async fn filter(view: &View, query: &str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.input
            .update(cx, |e, cx| e.set_text(query.to_owned(), win, cx));
        win.dismiss_virtual_keyboard();
    })?;
    pause(cx, 220).await;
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
    let api = "api/routes.py";
    let tests = "tests/routes.py";
    let notes = "NOTES.md";
    let main = "main.py";
    for path in [main, api, tests, notes] {
        open(view, path, |_, _, _| {}, cx).await?;
    }
    let (editor, commands) = open(view, main, |_, _, _| {}, cx).await?;
    view.update_in(cx, |w, win, _| {
        eprintln!(
            "ZED_SWITCH_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
    })?;
    let order = [main, notes, tests, api];
    view.update_in(cx, |w, win, cx| {
        win.dismiss_virtual_keyboard();
        w.file_menu_open = true;
        w.submenu = view::panes::Menu::Tabs;
        cx.notify();
    })?;
    pause(cx, 340).await;
    tap(view, "launch-switcher", cx).await?;
    check(view, &order, 1, cx)?;
    ensure!(
        view.update_in(cx, |w, win, _| w.tabs_focus.is_focused(win))?,
        "touch focus"
    );
    capture("sw", mode, id, "recent", cx).await?;
    key(view, "escape", cx).await?;
    key(view, "ctrl-shift-tab", cx).await?;
    check(view, &order, 3, cx)?;
    key(view, "ctrl-tab", cx).await?;
    check(view, &order, 0, cx)?;
    key(view, "ctrl-tab", cx).await?;
    check(view, &order, 1, cx)?;
    key(view, "ctrl-shift-tab", cx).await?;
    check(view, &order, 0, cx)?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, _| -> Result<()> {
        ensure!(
            w.form.is_none() && w.tabs[w.active].editor == editor && !w.sidebar && !w.compact_panel
        );
        win.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::NextTab)?;
    pause(cx, 220).await;
    check(view, &order, 1, cx)?;
    let input = view.update_in(cx, |w, win, _| {
        win.request_virtual_keyboard();
        w.input.entity_id()
    })?;
    wait_responder(&commands, input, false, cx).await?;
    commands.send(Command::PreviousTab)?;
    check(view, &order, 0, cx)?;
    commands.send(Command::NextTab)?;
    check(view, &order, 1, cx)?;
    commands.send(Command::ReleaseTabs)?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none()
            && w.tabs[w.active].path == notes)?,
        "release"
    );
    key(view, "ctrl-tab", cx).await?;
    check(view, &[notes, main, tests, api], 1, cx)?;
    filter(view, "absent", cx).await?;
    check(view, &[], 0, cx)?;
    filter(view, "tsts/rt", cx).await?;
    check(view, &[tests], 0, cx)?;
    capture("sw", mode, id, "search", cx).await?;
    tap(view, "switch-tab", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none()
            && w.tabs[w.active].path == tests)?,
        "touch"
    );
    key(view, "cmd-\\", cx).await?;
    open(view, api, |_, _, _| {}, cx).await?;
    key(view, "ctrl-tab", cx).await?;
    check(view, &[api, notes, main], 1, cx)?;
    key(view, "escape", cx).await?;
    dispatch_editor_action(view, ToggleAll, cx).await?;
    pause(cx, 230).await;
    check(view, &[api, tests, notes, main], 1, cx)?;
    view.update_in(cx, |_, win, _| win.dismiss_virtual_keyboard())?;
    pause(cx, 320).await;
    capture("sw", mode, id, "all", cx).await?;
    key(view, "enter", cx).await?;
    let second = view.read_with(cx, |w, _| -> Result<_> {
        ensure!(w.tabs[w.active].path == tests && w.form.is_none());
        Ok(w.split.as_ref().context("peer")?.second)
    })??;
    dispatch_editor_action(view, OpenInActivePane, cx).await?;
    pause(cx, 220).await;
    check(view, &[tests, api, notes, main], 1, cx)?;
    key(view, "enter", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let split = w.split.as_ref().context("here")?;
        let mirror = split.mirror().context("missing clone")?;
        let tab = &w.tabs[w.active];
        ensure!(
            tab.path == api
                && split.second == second
                && split.other == tab.editor.entity_id()
                && mirror != &tab.editor
        );
        ensure!(mirror.read(cx).buffer() == tab.editor.read(cx).buffer());
        Ok(())
    })??;
    dispatch_editor_action(view, ToggleAll, cx).await?;
    check(view, &[api, api, tests, notes, main], 1, cx)?;
    key(view, "escape", cx).await?;
    dispatch_editor_action(view, OpenInActivePane, cx).await?;
    check(view, &[api, tests, notes, main], 1, cx)?;
    key(view, "escape", cx).await?;
    dispatch_editor_action(view, ToggleAll, cx).await?;
    key(view, "ctrl-backspace", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs.len() == 4
            && w.split.is_none()
            && w.form.is_none())?,
        "close mirror"
    );
    dispatch_editor_action(view, workspace::pane::TogglePinTab, cx).await?;
    key(view, "ctrl-shift-tab", cx).await?;
    key(view, "ctrl-backspace", cx).await?;
    check(view, &[api, tests, notes], 2, cx)?;
    key(view, "ctrl-tab", cx).await?;
    key(view, "ctrl-backspace", cx).await?;
    check(view, &[api, tests, notes], 0, cx)?;
    key(view, "escape", cx).await?;
    open(
        view,
        tests,
        |e, win, cx| e.set_text("unsaved\n", win, cx),
        cx,
    )
    .await?;
    key(view, "ctrl-tab", cx).await?;
    key(view, "ctrl-shift-tab", cx).await?;
    check(view, &[tests, api, notes], 0, cx)?;
    view.update_in(cx, |_, win, _| win.dismiss_virtual_keyboard())?;
    pause(cx, 320).await;
    capture("sw", mode, id, "protected", cx).await?;
    let input = view.update_in(cx, |w, win, _| {
        win.request_virtual_keyboard();
        w.input.entity_id()
    })?;
    wait_responder(&commands, input, false, cx).await?;
    commands.send(Command::CloseTab)?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::Close(..))) && w.tabs.len() == 3 && w.tabs[w.active].dirty,
            "dirty prompt"
        );
        w.dismiss(win, cx);
        ensure!(w.tabs[w.active].editor.read(cx).text(cx) == "unsaved\n");
        Ok(())
    })??;
    eprintln!(
        "ZED_SWITCH_OK {mode} · MRU · reverse · UIKit · release · fuzzy · touch · pane · all · here · clone · pin · dirty"
    );
    Ok(())
}
