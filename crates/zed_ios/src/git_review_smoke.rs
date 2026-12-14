use super::*;
use git_tabs_smoke::{key, settle, touch};
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use source_control::comparison::{Base, PAGE};
use task_smoke::capture;
type View = WeakEntity<Workspace>;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static NEXT: Point = const {std::cell::Cell::new(None)};
    static PREV: Point = const {std::cell::Cell::new(None)};
}
pub(in crate::ios) fn active() -> bool {
    std::env::var("ZED_IOS_RECOVERY_STAGE").is_ok_and(|s| s.starts_with("tree-gr-"))
}

pub(in crate::ios) fn locate(control: gpui::Div, next: bool) -> gpui::Div {
    control.when(active(), |d| {
        d.on_children_prepainted(move |bounds, _, _| {
            let target = if next { &NEXT } else { &PREV };
            target.set(bounds.first().map(|b| b.center()));
        })
    })
}

fn check(view: &View, n: usize, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, _| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .context("no comparison")?;
        let i = n % PAGE;
        ensure!(
            page.query.base == Base::Unstaged
                && page.total == 35
                && page.query.page == n / PAGE
                && page.selected() == Some(i),
            "expected {n} · {:?} · {}",
            page.query,
            page.total
        );
        let patch = page.patch.as_deref().context("missing patch")?;
        if n == 34 {
            ensure!(
                page.query.file.as_deref() == Some("settings.rs")
                    && patch.contains("-const SIZE: usize = 2;")
                    && patch.contains("+const SIZE: usize = 3;")
                    && !patch.contains("brouillon")
            );
        } else {
            ensure!(
                page.files[i].path == format!("note-{n:02}.txt")
                    && patch.contains(&format!("+ligne {n}\n"))
            );
        }
        let count = page.neighbors.len() + 1;
        ensure!(
            count == page.files.len() && w.review.top(count) == i,
            "top={} target={} count={} offset={:?}",
            w.review.top(count),
            i,
            count,
            w.review.body.offset()
        );
        ensure!(
            w.split_review(w.wide_layout(win)).is_some() == w.wide_layout(win)
                && w.git_focus.is_focused(win),
            "focus"
        );
        if w.wide_layout(win) {
            let b = w
                .review
                .list
                .bounds_for_item(i + 1)
                .context("no sidebar row")?;
            let scroll = w.review.list.offset().y;
            let clip = w.review.list.bounds();
            ensure!(
                b.top() + scroll >= clip.top() - px(1.)
                    && b.bottom() + scroll <= clip.bottom() + px(1.),
                "sidebar {i} row={b:?} viewport={clip:?} offset={scroll:?}"
            );
        }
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
    view.update_in(cx, |w, win, cx| {
        w.project_diff("git::ViewUnstagedChanges", win, cx)
    })?;
    settle(view, cx).await?;
    key(view, "cmd-up", cx).await?;
    check(view, 0, cx)?;
    key(view, "up", cx).await?;
    check(view, 0, cx)?;
    key(view, "down", cx).await?;
    check(view, 1, cx)?;
    capture("gr", mode, id, "next", cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        let body = &w.review.body;
        let y =
            body.bounds().top() - body.bounds_for_item(30).context("no section 30")?.top() - px(6.);
        body.set_offset(gpui::point(px(0.), y));
        cx.notify();
        Ok(())
    })??;
    settle(view, cx).await?;
    check(view, 30, cx)?;
    capture("gr", mode, id, "scroll", cx).await?;
    touch(view, &NEXT, cx).await?;
    check(view, 31, cx)?;
    touch(view, &NEXT, cx).await?;
    check(view, 32, cx)?;
    capture("gr", mode, id, "page", cx).await?;
    touch(view, &PREV, cx).await?;
    check(view, 31, cx)?;
    key(view, "cmd-down", cx).await?;
    check(view, 34, cx)?;
    key(view, "down", cx).await?;
    check(view, 34, cx)?;
    key(view, "up", cx).await?;
    check(view, 33, cx)?;
    touch(view, &NEXT, cx).await?;
    check(view, 34, cx)?;
    capture("gr", mode, id, "draft", cx).await?;
    git_documents_smoke::tap_open(view, false, cx).await?;
    settle(view, cx).await?;
    ensure!(
        view.update_in(cx, |w, win, cx| w
            .split_review(w.wide_layout(win))
            .is_none()
            && w.tabs[w.active].dirty
            && w.tabs[w.active]
                .editor
                .read(cx)
                .text(cx)
                .contains("brouillon"))?,
        "lost draft"
    );
    eprintln!(
        "ZED_GIT_REVIEW_UI_OK {mode} · 35 files · first last previous next · scroll · touch 31 32 31 · index 2 disk 3 · draft"
    );
    Ok(())
}
