use super::*;
use git_tabs_smoke::{action, key, settle, touch};
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use task_smoke::capture;
use view::git_graph;
type View = WeakEntity<Workspace>;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static GRAPH: Point = const {std::cell::Cell::new(None)};
    static TREE: Point = const {std::cell::Cell::new(None)};
    static COPY: Point = const {std::cell::Cell::new(None)};
    static FOLDER: Point = const {std::cell::Cell::new(None)};
}

pub(in crate::ios) fn active() -> bool {
    std::env::var("ZED_IOS_RECOVERY_STAGE").is_ok_and(|s| s.starts_with("tree-gh-"))
}

pub(in crate::ios) fn locate(control: gpui::Div, name: &'static str) -> gpui::Div {
    control.when(active(), |d| {
        d.on_children_prepainted(move |bounds, _, _| {
            let target = match name {
                "graph" => &GRAPH,
                "tree" => &TREE,
                "folder" => &FOLDER,
                _ => &COPY,
            };
            target.set(bounds.first().map(|b| b.center()));
        })
    })
}

fn position(view: &View, expected: usize, cx: &mut Cx) -> Result<()> {
    view.update_in(cx,|w,win,_|->Result<()> {
        let page=w.git_report.as_ref().and_then(|r| r.log.as_ref()).context("no graph")?;
        let i=page.query.cursor.unwrap_or(0);
        let b=w.graph.list.bounds_for_item(i).context("missing commit bounds")?;
        let offset=w.graph.list.offset().y;
        let clip=w.graph.list.bounds();
        ensure!(page.detail.is_none() && expected==page.query.page*source_control::history::PAGE+i
            && w.git_focus.is_focused(win) && w.form.is_none() && b.top()+offset>=clip.top()-px(1.) && b.bottom()+offset<=clip.bottom()+px(1.),
            "expected {expected}, query {:?}, bounds {b:?} clip {clip:?}, offset {offset:?}, focus {}",page.query,w.git_focus.is_focused(win));
        Ok(())
    })?
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.choose("settings.rs".into(), false, win, cx)
    })?;
    settle(view, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.edit("// brouillon\n", win, cx);
        win.dismiss_virtual_keyboard();
    })?;
    settle(view, cx).await?;
    view.update_in(cx, |w, win, cx| w.open_git_history(false, win, cx))?;
    settle(view, cx).await?;
    position(view, 0, cx)?;
    let step = view.read_with(cx, |w, _| w.graph.step())?;
    key(view, "ctrl-d", cx).await?;
    position(view, step, cx)?;
    capture("gh", mode, id, "history", cx).await?;
    key(view, "ctrl-u", cx).await?;
    position(view, 0, cx)?;
    action(view, git_graph::CopyCommitTag, cx).await?;
    let clipboard =
        |cx: &mut Cx| view.read_with(cx, |_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    ensure!(clipboard(cx)?.as_deref() == Some("v2.0"), "single tag");
    key(view, "tab", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::GitFilter)) && w.input.focus_handle(cx).is_focused(win),
            "search focus"
        );
        w.input
            .update(cx, |field, cx| field.set_text("Fondations", win, cx));
        Ok(())
    })??;
    key(view, "shift-tab", cx).await?;
    position(view, 0, cx)?;
    key(view, "shift-tab", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::GitFilter)) && w.input.read(cx).text(cx) == "Fondations",
            "search draft"
        );
        w.submit(win, cx);
        Ok(())
    })??;
    settle(view, cx).await?;
    let first = view
        .read_with(cx, |w, _| w.graph_entry().map(|e| e.id.clone()))?
        .context("no match")?;
    key(view, "enter", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .and_then(|p| p.detail.as_ref())
            .is_some_and(|d| d.total >= 4))?,
        "commit detail"
    );
    capture("gh", mode, id, "flat", cx).await?;
    touch(view, &TREE, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.graph.tree)?, "tree");
    view.update(cx, |w, cx| {
        w.graph.detail.scroll_to_top_of_item(3);
        cx.notify()
    })?;
    settle(view, cx).await?;
    capture("gh", mode, id, "tree", cx).await?;
    touch(view, &FOLDER, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.graph.folders.collapsed.len() == 1)?,
        "collapse"
    );
    touch(view, &FOLDER, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.graph.folders.collapsed.is_empty())?,
        "expand"
    );
    action(view, git_graph::ToggleChangedFilesView, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| !w.graph.tree
            && w.graph.detail.offset().y == px(0.))?,
        "flat"
    );
    touch(view, &COPY, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.graph.picking == Some(0))?
            && clipboard(cx)?.as_deref() == Some("v2.0"),
        "picker"
    );
    key(view, "down", cx).await?;
    capture("gh", mode, id, "tags", cx).await?;
    key(view, "enter", cx).await?;
    ensure!(
        clipboard(cx)?.as_deref() == Some("release/1.0"),
        "annotated tag"
    );
    touch(view, &GRAPH, cx).await?;
    position(view, 29, cx)?;
    ensure!(
        view.read_with(cx, |w, _| w
            .graph_entry()
            .is_some_and(|e| e.id == first && e.graph.is_some()))?,
        "wrong anchor"
    );
    capture("gh", mode, id, "anchor", cx).await?;
    let mut at = 29;
    while at >= 24 {
        let step = view.read_with(cx, |w, _| w.graph.step())?;
        key(view, "ctrl-u", cx).await?;
        at -= step;
        position(view, at, cx)?;
    }
    for _ in 0..10 {
        let step = view.read_with(cx, |w, _| w.graph.step())?;
        key(view, "ctrl-d", cx).await?;
        at = (at + step).min(29);
        position(view, at, cx)?;
        if at == 29 {
            break;
        }
    }
    ensure!(at == 29);
    key(view, "enter", cx).await?;
    key(view, "escape", cx).await?;
    position(view, 29, cx)?;
    ensure!(
        view.read_with(cx, |w, cx| w.tabs.len() == 1
            && w.tabs[0].dirty
            && w.tabs[0].editor.read(cx).text(cx).contains("brouillon"))?,
        "lost draft"
    );
    eprintln!(
        "ZED_GIT_GRAPH_UI_OK {mode} · 30 commits · half page · tab shift-tab · filter · enter · tree flat · folder · tags · anchor · back · draft · {first}"
    );
    Ok(())
}
