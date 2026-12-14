use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use semantic_smoke::{open, pause};
use task_smoke::capture;
use view::PanelAction;

type View = WeakEntity<Workspace>;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static TARGET: Point = const { std::cell::Cell::new(None) };
    static EXPECTED: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}
pub(in crate::ios) fn locate(row: gpui::Div, choice: &'static str) -> gpui::Div {
    row.when(EXPECTED.get() == Some(choice), |row| {
        row.on_children_prepainted(|b, _, _| TARGET.set(b.first().map(|b| b.center())))
    })
}

async fn touch(view: &View, choice: &'static str, cx: &mut Cx) -> Result<()> {
    TARGET.set(None);
    EXPECTED.set(Some(choice));
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, &TARGET, cx).await?;
    EXPECTED.set(None);
    pause(cx, 130).await;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.palette.selector.is_none())?,
        "Tap {choice}"
    );
    Ok(())
}

async fn ending(view: &View, cx: &mut Cx) -> Result<()> {
    dispatch_editor_action(view, line_ending_selector::Toggle, cx).await?;
    pause(cx, 180).await;
    ensure!(
        view.read_with(cx, |w, _| w.palette.selector.is_some())?,
        "No ending selector"
    );
    Ok(())
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let server = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("SFTP")?
            };
            w.open_project(Project::Server(server), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    let (editor, _) = open(
        view,
        "example.txt",
        |e, win, cx| {
            e.set_selected_text_range(3..7, win, cx);
        },
        cx,
    )
    .await?;
    let initial = view.read_with(cx, |w, cx| {
        let tab = &w.tabs[w.active];
        (
            tab.buffer.clone(),
            tab.editor.read(cx).selections.newest_anchor().head(),
        )
    })?;
    picker_keystroke(view, "cmd-k", cx).await?;
    picker_keystroke(view, "m", cx).await?;
    pause(cx, 160).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.palette.selector.is_some(),
            "No language picker after chord"
        );
        w.input.update(cx, |e, cx| e.set_text("rust", win, cx));
        ensure!(w.action_rows(cx) == [("Rust", PanelAction::Choice("file.rs"))]);
        Ok(())
    })??;
    capture("ds", mode, id, "language", cx).await?;
    touch(view, "file.rs", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.editor == editor
                && tab.buffer == initial.0
                && tab.language_name().as_ref() == "Rust"
                && tab.buffer.read(cx).language().is_some(),
            "Rust buffer"
        );
        ensure!(
            tab.editor.read(cx).selections.newest_anchor().head() == initial.1
                && !tab.dirty
                && tab.path == "example.txt"
        );
        ensure!(w.navigation_server().is_none());
        tab.editor.update(cx, |e, cx| {
            e.set_selected_text_range(0..0, win, cx);
            e.replace_text_in_range(None, "// café 🦀\n", win, cx);
        });
        Ok(())
    })??;
    pause(cx, 230).await;
    capture("ds", mode, id, "rust", cx).await?;
    dispatch_editor_action(view, language_selector::Toggle, cx).await?;
    pause(cx, 140).await;
    view.update_in(cx, |w, win, cx| {
        w.input.update(cx, |e, cx| e.set_text("auto", win, cx));
        w.palette_key(Command::Confirm, win, cx);
    })?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].language.is_none()
            && w.tabs[w.active].dirty)?,
        "Auto"
    );
    ending(view, cx).await?;
    capture("ds", mode, id, "ending", cx).await?;
    picker_keystroke(view, "escape", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.form.is_none())?, "Escape");
    view.read_with(cx, |w, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.dirty
                && matches!(tab.line_endings, LineEndings::Mixed)
                && tab.contents(false, cx).is_err(),
            "Mixed after cancellation"
        );
        Ok(())
    })??;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.open_palette(win, cx);
        w.input.update(cx, |field, cx| {
            field.set_text("line_ending_selector::Toggle", win, cx)
        });
        ensure!(
            w.action_rows(cx)
                .iter()
                .any(|(_, a)| *a == PanelAction::File("line_ending_selector::Toggle")),
            "Action palette"
        );
        w.palette_key(Command::Confirm, win, cx);
        ensure!(w.palette.selector.is_some(), "Activate through palette");
        Ok(())
    })??;
    pause(cx, 220).await;
    touch(view, "CRLF", cx).await?;
    let crlf = "// café 🦀\r\nfn main() {\r\n    run();\r\n}\r\n";
    view.read_with(cx, |w, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            !w.error
                && !tab.dirty
                && tab.base == crlf
                && tab.contents(false, cx)? == crlf
                && tab.buffer.read(cx).line_ending() == language::LineEnding::Windows,
            "CRLF · {} · {:?}",
            w.notice,
            tab.base
        );
        Ok(())
    })??;

    let (second, _) = open(view, "second.rs", |_, _, _| {}, cx).await?;
    dispatch_editor_action(view, language_selector::Toggle, cx).await?;
    pause(cx, 130).await;
    touch(view, "file.txt", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].language.is_none()
            && w.navigation_server().is_none())?,
        "plain"
    );
    ending(view, cx).await?;
    picker_keystroke(view, "down", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.palette.selected == Some(PanelAction::Choice("LF")),
            "Down"
        );
        w.palette_key(Command::Confirm, win, cx);
        ensure!(w.busy, "No save");
        second.update(cx, |e, cx| {
            e.replace_text_in_range(None, "// later\n", win, cx)
        });
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.dirty
                && tab.base == "fn second() {}\n"
                && tab.buffer.read(cx).line_ending() == language::LineEnding::Unix
                && tab.contents(false, cx)? == "// later\nfn second() {}\n",
            "Concurrent edit · {} · {:?}",
            w.notice,
            tab.base
        );
        Ok(())
    })??;

    let (third, _) = open(
        view,
        "external.txt",
        |e, win, cx| e.replace_text_in_range(None, "draft ", win, cx),
        cx,
    )
    .await?;
    ending(view, cx).await?;
    capture("ds", "mac", id, "external", cx).await?;
    touch(view, "CRLF", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            w.error
                && tab.dirty
                && tab.editor == third
                && tab.base == "before\n"
                && matches!(tab.line_endings, LineEndings::Lf)
                && tab.contents(false, cx)? == "draft before\n",
            "Stale protection · {}",
            w.notice
        );
        Ok(())
    })??;
    capture("ds", mode, id, "conflict", cx).await?;
    eprintln!(
        "ZED_SELECTORS_UI_OK {mode} · cmd-k m · touch · selection · auto · plain · cancel · draft · stale"
    );
    Ok(())
}
