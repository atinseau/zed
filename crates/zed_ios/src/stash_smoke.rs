use super::*;
use git_tabs_smoke::{action, key, settle, touch};
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use source_control::stash::{Kind, Operation as StashOperation, Scope};
use task_smoke::capture;
type View = WeakEntity<Workspace>;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static STASHES: Point = const {std::cell::Cell::new(None)};
    static BRANCHES: Point = const {std::cell::Cell::new(None)};
    static FIRST: Point = const {std::cell::Cell::new(None)};
    static CONFIRM: Point = const {std::cell::Cell::new(None)};
    static INDEX: Point = const {std::cell::Cell::new(None)};
    static STAGED: Point = const {std::cell::Cell::new(None)};
    static UNSTAGED: Point = const {std::cell::Cell::new(None)};
    static EXTRA: Point = const {std::cell::Cell::new(None)};
    static FILE: Point = const {std::cell::Cell::new(None)};
    static PLUS: Point = const {std::cell::Cell::new(None)};
    static ALL: Point = const {std::cell::Cell::new(None)};
}
pub(in crate::ios) fn active() -> bool {
    std::env::var("ZED_IOS_RECOVERY_STAGE").is_ok_and(|s| s.starts_with("tree-gs-"))
}

pub(in crate::ios) fn locate(control: gpui::Div, name: &'static str) -> gpui::Div {
    control.when(active(), |d| {
        d.on_children_prepainted(move |bounds, _, _| {
            let target = match name {
                "branches" => &BRANCHES,
                "stashes" => &STASHES,
                "first" => &FIRST,
                "confirm" => &CONFIRM,
                "index" => &INDEX,
                "Index" => &STAGED,
                "Hors index" => &UNSTAGED,
                "Nouveaux" => &EXTRA,
                "file" => &FILE,
                "create" => &PLUS,
                "all" => &ALL,
                _ => return,
            };
            target.set(bounds.first().map(|b| b.center()));
        })
    })
}

async fn save(view: &View, kind: Kind, message: &'static str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form,Some(Form::Stash(actual)) if actual==kind),
            "Missing {kind:?} · {}",
            w.notice
        );
        w.input.update(cx, |e, cx| e.set_text(message, win, cx));
        w.submit(win, cx);
        Ok(())
    })??;
    settle(view, cx).await
}

fn check(
    view: &View,
    count: usize,
    size: usize,
    delay: usize,
    index: bool,
    extra: bool,
    cx: &mut Cx,
) -> Result<()> {
    view.update_in(cx,|w,win,cx|->Result<()>{
        let report=w.git_report.as_ref().context("no Git report")?;
        let page=w.stash_page().context("stash list missing")?;
        let tab=w.tabs.get(w.active).context("tab closed")?;
        let text=tab.editor.read(cx).text(cx);
        ensure!(page.entries.len()==count && page.query.selected.is_none() && w.stash.pending.is_none()
            && w.git_focus.is_focused(win) && !tab.dirty && tab.path=="settings.rs"
            && text.contains(&format!("SIZE: usize = {size};")) && text.contains(&format!("DELAY: usize = {delay};"))
            && report.files.iter().any(|f| f.path=="settings.rs" && f.staged)==index
            && report.files.iter().any(|f| f.path=="notes.txt" && !f.staged)==extra,
            "Expected count {count} size {size} delay {delay} index {index} extra {extra} · actual {} · {} · focus {} · {text}",page.entries.len(),w.notice,w.git_focus.is_focused(win));
        Ok(())
    })?
}

async fn confirm(view: &View, pop: Option<bool>, cx: &mut Cx) -> Result<()> {
    view.read_with(cx, |w, _| -> Result<()> {
        match (&w.stash.pending, pop) {
            (Some(StashOperation::Apply { pop, key, .. }), Some(expected))
                if *pop == expected && key.index == 0 => {}
            (Some(StashOperation::Drop(key)), None) if key.index == 0 => {}
            _ => anyhow::bail!("wrong confirmation {:?} · {}", w.stash.pending, w.notice),
        }
        Ok(())
    })??;
    if pop.is_some() {
        touch(view, &INDEX, cx).await?;
        ensure!(
            view.read_with(cx, |w, _| matches!(
                w.stash.pending,
                Some(StashOperation::Apply {
                    restore_index: true,
                    ..
                })
            ))?,
            "index toggle"
        );
    }
    touch(view, &CONFIRM, cx).await
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.choose("settings.rs".into(), false, win, cx)
    })?;
    settle(view, cx).await?;
    action(view, zed_actions::git::ViewStash, cx).await?;
    check(view, 1, 2, 40, true, true, cx)?;
    key(view, "cmd-1", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .is_some_and(|r| r.picker.is_some()))?,
        "Branches"
    );
    key(view, "cmd-2", cx).await?;
    check(view, 1, 2, 40, true, true, cx)?;
    touch(view, &BRANCHES, cx).await?;
    touch(view, &STASHES, cx).await?;
    touch(view, &PLUS, cx).await?;
    capture("gs", mode, id, "create", cx).await?;
    touch(view, &ALL, cx).await?;
    view.update_in(cx, |w, win, cx| w.dismiss(win, cx))?;
    settle(view, cx).await?;
    action(view, git::StashAll, cx).await?;
    save(view, Kind::All, "Réglages et notes", cx).await?;
    check(view, 2, 1, 30, false, false, cx)?;
    capture("gs", mode, id, "list", cx).await?;
    key(view, "ctrl-shift-v", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.stash_page().is_some_and(|p| p
            .query
            .selected
            .is_some()
            && p.untracked))?,
        "no stash detail"
    );
    capture("gs", mode, id, "detail", cx).await?;
    for (target, scope, expected) in [
        (&STAGED, Scope::Index, "+const SIZE: usize = 2;"),
        (&UNSTAGED, Scope::Unstaged, "+const DELAY: usize = 40;"),
        (&EXTRA, Scope::Untracked, "+notes du Duo"),
    ] {
        touch(view, target, cx).await?;
        touch(view, &FILE, cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w
                .stash_page()
                .is_some_and(|p| p.query.scope == scope
                    && p.patch.as_deref().is_some_and(|s| s.contains(expected))))?,
            "patch {scope:?}"
        );
        if scope == Scope::Unstaged {
            capture("gs", mode, id, "patch", cx).await?;
        }
        key(view, "escape", cx).await?;
    }
    key(view, "ctrl-shift-backspace", cx).await?;
    ensure!(view.read_with(cx, |w, _| matches!(
        w.stash.pending,
        Some(StashOperation::Drop(_))
    ))?);
    capture("gs", mode, id, "drop", cx).await?;
    key(view, "escape", cx).await?;
    key(view, "ctrl-space", cx).await?;
    capture("gs", mode, id, "apply", cx).await?;
    confirm(view, Some(false), cx).await?;
    check(view, 2, 2, 40, true, true, cx)?;
    touch(view, &FIRST, cx).await?;
    key(view, "ctrl-shift-backspace", cx).await?;
    confirm(view, None, cx).await?;
    check(view, 1, 2, 40, true, true, cx)?;
    action(view, git::StashTracked, cx).await?;
    save(view, Kind::Tracked, "Suivis", cx).await?;
    check(view, 2, 1, 30, false, true, cx)?;
    action(view, git::StashApply, cx).await?;
    confirm(view, Some(false), cx).await?;
    check(view, 2, 2, 40, true, true, cx)?;
    action(view, git::StashTracked, cx).await?;
    save(view, Kind::Tracked, "Doublon temporaire", cx).await?;
    check(view, 3, 1, 30, false, true, cx)?;
    key(view, "ctrl-shift-backspace", cx).await?;
    confirm(view, None, cx).await?;
    check(view, 2, 1, 30, false, true, cx)?;
    touch(view, &FIRST, cx).await?;
    key(view, "ctrl-shift-space", cx).await?;
    confirm(view, Some(true), cx).await?;
    check(view, 1, 2, 40, true, true, cx)?;
    action(view, git::StashStaged, cx).await?;
    save(view, Kind::Staged, "Seulement l’index", cx).await?;
    check(view, 2, 1, 40, false, true, cx)?;
    action(view, git::StashPop, cx).await?;
    confirm(view, Some(true), cx).await?;
    check(view, 1, 2, 40, true, true, cx)?;
    eprintln!(
        "ZED_GIT_STASH_UI_OK {mode} · tabs · all tracked staged · index work extra · apply pop drop · cancel · reload · partial"
    );
    Ok(())
}
