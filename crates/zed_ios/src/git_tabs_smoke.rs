use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use semantic_smoke::pause;
use source_control::comparison::Base;
use task_smoke::capture;
use view::git_tabs as action;

type View = WeakEntity<Workspace>;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static HISTORY: Point = const {std::cell::Cell::new(None)};
    static CHANGES: Point = const {std::cell::Cell::new(None)};
    static SCOPE: Point = const {std::cell::Cell::new(None)};
    static SIDE: Point = const {std::cell::Cell::new(None)};
}

pub(in crate::ios) fn active() -> bool {
    std::env::var("ZED_IOS_RECOVERY_STAGE").is_ok_and(|s| s.starts_with("tree-gt-"))
}

pub(in crate::ios) fn locate(cell: gpui::Div, history: bool) -> gpui::Div {
    cell.when(active(), |d| {
        d.on_children_prepainted(move |bounds, _, _| {
            let target = if history { &HISTORY } else { &CHANGES };
            target.set(bounds.first().map(|b| b.center()));
        })
    })
}
pub(in crate::ios) fn scope(cell: gpui::Div) -> gpui::Div {
    cell.when(active(), |d| {
        d.on_children_prepainted(|bounds, _, _| SCOPE.set(bounds.first().map(|b| b.center())))
    })
}
pub(in crate::ios) fn side(cell: gpui::Div) -> gpui::Div {
    cell.when(active(), |d| {
        d.on_children_prepainted(|bounds, _, _| SIDE.set(bounds.first().map(|b| b.center())))
    })
}

pub(super) async fn settle(view: &View, cx: &mut Cx) -> Result<()> {
    pause(cx, 110).await;
    wait_for_storage(view, cx).await?;
    pause(cx, 100).await;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.git_error.is_empty(),
            "Git · {} · {}",
            w.git_error,
            w.notice
        );
        Ok(())
    })?
}

pub(super) async fn touch(
    view: &View,
    target: &'static std::thread::LocalKey<Point>,
    cx: &mut Cx,
) -> Result<()> {
    target.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, target, cx).await?;
    settle(view, cx).await
}

pub(super) async fn action(view: &View, command: impl gpui::Action, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let focus = win.focused(cx).context("No Git focus")?;
        ensure!(
            win.is_action_available_in(&command, &focus, cx),
            "No {} · focused={} · {}",
            command.name(),
            w.git_focus.is_focused(win),
            w.notice
        );
        win.dispatch_action(Box::new(command), cx);
        Ok(())
    })??;
    settle(view, cx).await
}

pub(super) async fn key(view: &View, stroke: &'static str, cx: &mut Cx) -> Result<()> {
    ensure!(dispatch_key(view, stroke, cx).await?, "Unbound {stroke}");
    settle(view, cx).await
}

fn comparison(view: &View, staged: bool, cx: &mut Cx) -> Result<()> {
    view.read_with(cx, |w, _| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .context("No selected diff")?;
        let (base, before, after, number) = if staged {
            (Base::Staged, 1, 2, 0)
        } else {
            (Base::Unstaged, 2, 3, 1)
        };
        ensure!(
            page.query.base == base
                && page.query.file.as_deref() == Some("settings.rs")
                && page.query.page == number,
            "Wrong diff {:?}",
            page.query
        );
        let patch = page.patch.as_deref().context("No patch")?;
        ensure!(
            patch.contains(&format!("-const SIZE: usize = {before};"))
                && patch.contains(&format!("+const SIZE: usize = {after};"))
                && !patch.contains("brouillon"),
            "Incorrect sides"
        );
        Ok(())
    })?
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.choose("settings.rs".into(), false, win, cx)
    })?;
    settle(view, cx).await?;
    let editor = view.update_in(cx, |w, win, cx| -> Result<_> {
        let editor = w.tabs.get(w.active).context("missing tab")?.editor.clone();
        w.edit("// brouillon\n", win, cx);
        win.dismiss_virtual_keyboard();
        Ok(editor)
    })??;
    settle(view, cx).await?;
    let draft = editor.read_with(cx, |e, cx| e.text(cx));
    ensure!(draft.contains("brouillon"));
    action(view, action::Toggle, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.panel == Panel::Git && w.git_report.is_some())?,
        "Toggle"
    );
    capture("gt", mode, id, "changes", cx).await?;
    let centers = (
        CHANGES.get().context("Changes position")?,
        HISTORY.get().context("History position")?,
    );
    touch(view, &HISTORY, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .is_some_and(|p| p.entries.len() == 3 && p.entries[0].subject == "Duo"))?,
        "History tab"
    );
    capture("gt", mode, id, "history", cx).await?;
    ensure!(
        CHANGES.get() == Some(centers.0) && HISTORY.get() == Some(centers.1),
        "Tab targets moved"
    );
    touch(view, &SCOPE, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .is_some_and(|p| p.query.path.as_deref() == Some("settings.rs")
                && p.entries.len() == 1
                && p.entries[0].subject == "Initial"))?,
        "File history"
    );
    capture("gt", mode, id, "file", cx).await?;
    touch(view, &SCOPE, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .is_some_and(|p| p.query.path.is_none() && p.entries.len() == 3))?,
        "Project history"
    );
    touch(view, &CHANGES, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.git_changes_visible())?,
        "Changes tab"
    );
    key(view, "cmd-up", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_selection
            .current
            .as_ref()
            .is_some_and(|key| key.path == "settings.rs"))?,
        "Index selection"
    );
    action(view, action::ViewStagedChanges, cx).await?;
    comparison(view, true, cx)?;
    capture("gt", mode, id, "staged", cx).await?;
    touch(view, &SIDE, cx).await?;
    comparison(view, false, cx)?;
    capture("gt", mode, id, "unstaged", cx).await?;
    key(view, "cmd-2", cx).await?;
    let (detail, point) = LOG_BUTTON.take().context("Missing log entry")?;
    ensure!(!detail);
    semantic_smoke::press(view, point.x.into(), point.y.into(), cx).await?;
    settle(view, cx).await?;
    let commit = view
        .read_with(cx, |w, _| {
            w.git_report.as_ref()?.log.as_ref()?.query.selected.clone()
        })?
        .context("no selected commit")?;
    key(view, "cmd-1", cx).await?;
    comparison(view, false, cx)?;
    key(view, "cmd-2", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .is_some_and(
                |p| p.detail.is_some() && p.query.selected.as_ref() == Some(&commit)
            ))?,
        "Restore history selection"
    );
    action(view, action::ShowBranchChanges, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .is_some_and(
                |p| p.label == "main" && !p.files.iter().any(|f| f.path == "baseline.txt")
            ))?,
        "Default branch"
    );
    action(view, action::CompareAgainstBase, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.picker.as_ref())
            .is_some_and(|p| p.query.compare))?,
        "Comparison picker"
    );
    touch(view, &BRANCH_POINT, cx).await?;
    for pass in 0..2 {
        ensure!(
            view.read_with(cx, |w, _| w.git_report.as_ref().is_some_and(|r| r.branch
                == "feature"
                && r.comparison
                    .as_ref()
                    .is_some_and(|p| p.label == "base"
                        && p.files.iter().any(|file| file.path == "baseline.txt"))))?,
            "Chosen base {pass}"
        );
        if pass == 0 {
            capture("gt", mode, id, "branch", cx).await?;
            action(view, action::ShowUncommittedChanges, cx).await?;
            ensure!(view.read_with(cx, |w, _| w.git_changes_visible())?);
            action(view, action::ShowBranchChanges, cx).await?;
        }
    }
    action(view, action::Close, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            !w.sidebar && !w.compact_panel && editor.focus_handle(cx).is_focused(win),
            "Close"
        );
        ensure!(
            w.tabs
                .get(w.active)
                .is_some_and(|tab| tab.editor == editor && tab.dirty)
                && editor.read(cx).text(cx) == draft,
            "Draft changed"
        );
        Ok(())
    })??;
    eprintln!(
        "ZED_GIT_TABS_UI_OK {mode} · toggle · touch · fixed tabs · file filter · cmd-1 cmd-2 · commit restored · staged · unstaged page 2 · main · choose base · working · retained base · close · draft"
    );
    Ok(())
}
