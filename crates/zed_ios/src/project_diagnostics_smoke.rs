use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
type View = WeakEntity<Workspace>;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static WARNINGS: Point = const {std::cell::Cell::new(None)};
    static REFRESH: Point = const {std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(control: gpui::Div, warnings: bool) -> gpui::Div {
    control.when(
        std::env::var("ZED_IOS_RECOVERY_STAGE").is_ok_and(|s| s.starts_with("tree-pd-")),
        |d| {
            d.on_children_prepainted(move |bounds, _, _| {
                let target = if warnings { &WARNINGS } else { &REFRESH };
                target.set(bounds.first().map(|b| b.center()));
            })
        },
    )
}

const DRAFT: &str = "import os\nprix: int = \"texte\"\n";
const FIXED: &str = "prix: int = 2\n";
fn check(view: &View, expected: &[&str], cx: &mut Cx) -> Result<()> {
    view.read_with(cx, |w, _| -> Result<()> {
        let state = w.symbols.as_ref().context("missing diagnostics")?;
        let report = state
            .lookup
            .as_ref()
            .and_then(|l| l.report.as_ref())
            .with_context(|| format!("no report · {}", state.message))?;
        let paths = state
            .rows
            .iter()
            .map(|row| row.path.as_ref())
            .collect::<Vec<&str>>();
        ensure!(
            !state.pending
                && report.checked.values().sum::<usize>() == 4
                && !report.partial
                && paths == expected,
            "Expected {expected:?} · found {paths:?} · {:?} · {} · {}",
            report.checked,
            report.description,
            state.message
        );
        Ok(())
    })?
}
async fn touch(
    view: &View,
    point: &'static std::thread::LocalKey<Point>,
    cx: &mut Cx,
) -> Result<()> {
    point.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, point, cx).await?;
    pause(cx, 140).await;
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
    let (editor, _) = open(view, "app.py", |_, _, _| {}, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_DIAGNOSTICS_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        ensure!(w.paired_diagnostics() == (mode == "mac"));
        if mode != "mac" {
            w.navigate_symbol(Method::ProjectDiagnostics, win, cx);
            ensure!(w.form.is_none() && w.symbols.is_none());
        } else {
            editor.update(cx, |e, cx| e.set_text(DRAFT, win, cx));
        }
        Ok(())
    })??;
    if mode != "mac" {
        return Ok(());
    }
    pause(cx, 200).await;
    picker_keystroke(view, "cmd-shift-m", cx).await?;
    wait_symbols(view, cx, "").await?;
    check(view, &["app.py", "src/price.ts", "app.py"], cx)?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("no draft")?;
        ensure!(
            w.diagnostic_focus.is_focused(win)
                && tab.dirty
                && tab.buffer.read(cx).buffer_diagnostics(None).len() == 2,
            "draft annotations"
        );
        Ok(())
    })??;
    capture("pd", mode, id, "all", cx).await?;
    touch(view, &WARNINGS, cx).await?;
    check(view, &["app.py", "src/price.ts"], cx)?;
    capture("pd", mode, id, "errors", cx).await?;
    touch(view, &WARNINGS, cx).await?;
    check(view, &["app.py", "src/price.ts", "app.py"], cx)?;
    picker_keystroke(view, "ctrl-r", cx).await?;
    pause(cx, 85).await;
    picker_keystroke(view, "ctrl-r", cx).await?;
    pause(cx, 130).await;
    ensure!(
        view.read_with(cx, |w, _| w
            .symbols
            .as_ref()
            .is_some_and(|s| !s.pending && s.message.contains("annulée")))?,
        "cancel"
    );
    capture("pd", mode, id, "cancel", cx).await?;
    touch(view, &REFRESH, cx).await?;
    view.update_in(cx, |_, win, cx| {
        editor.update(cx, |e, cx| e.set_text(FIXED, win, cx))
    })?;
    wait_symbols(view, cx, "").await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .symbols
            .as_ref()
            .is_some_and(|s| s.message.contains("Brouillons") && s.rows.is_empty()))?,
        "stale reply"
    );
    view.update_in(cx, |w, win, cx| {
        win.focus(&w.diagnostic_focus, cx);
        win.dismiss_virtual_keyboard();
    })?;
    picker_keystroke(view, "ctrl-r", cx).await?;
    wait_symbols(view, cx, "").await?;
    check(view, &["src/price.ts"], cx)?;
    ensure!(
        view.read_with(cx, |w, cx| w.tabs[w.active]
            .buffer
            .read(cx)
            .buffer_diagnostics(None)
            .is_empty())?,
        "old diagnostics"
    );
    view.update_in(cx, |w, win, cx| {
        w.input
            .update(cx, |e, cx| e.set_text("price 2322", win, cx));
        w.filter_symbols(cx);
    })?;
    check(view, &["src/price.ts"], cx)?;
    capture("pd", mode, id, "filter", cx).await?;
    picker_keystroke(view, "enter", cx).await?;
    wait_for_storage(view, cx).await?;
    pause(cx, 180).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.path == "src/price.ts" && w.form.is_none() && editor.read(cx).text(cx) == FIXED,
            "destination {} · {}",
            tab.path,
            w.notice
        );
        ensure!(
            tab.buffer.read(cx).buffer_diagnostics(None).len() == 1,
            "missing annotation after opening"
        );
        let selected = tab
            .editor
            .update(cx, |e, cx| e.selected_text_range(false, win, cx))
            .context("selection")?;
        let start = "export const label = \"🍎\"; export const "
            .encode_utf16()
            .count();
        ensure!(
            selected.range == (start..start + 5),
            "wrong UTF-16 range {:?}",
            selected.range
        );
        win.dismiss_virtual_keyboard();
        Ok(())
    })??;
    capture("pd", mode, id, "jump", cx).await?;
    eprintln!(
        "ZED_PROJECT_DIAGNOSTICS_UI_OK mac · cmd-shift-m · draft · closed · warnings · ctrl-r · cancel · touch · stale · refresh · filter · UTF-16 · annotated"
    );
    Ok(())
}
