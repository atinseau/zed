use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use source_control::comparison::Base;
use storage::GitDiffBase;
use view::comparison_view as action;
type View = WeakEntity<Workspace>;

thread_local! {
    pub(super) static FILE:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(in crate::ios) fn locate(row: gpui::Div, path: &str) -> gpui::Div {
    if path == "settings.rs"
        && (std::env::var_os("ZED_IOS_SMOKE").is_some() || git_documents_smoke::active())
    {
        row.on_children_prepainted(|b, _, _| FILE.set(b.last().map(|b| b.center())))
    } else {
        row
    }
}

async fn shot(cx: &mut Cx, name: &str) {
    if std::env::var_os("ZED_IOS_COMPARE_CAPTURE").is_some() {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(330))
            .await;
        eprintln!("ZED_GIT_COMPARE_SHOT {name}");
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1800))
            .await;
    }
}

async fn check(view: &View, base: Base, total: usize, cx: &mut Cx) -> Result<()> {
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let r = w
            .git_report
            .as_ref()
            .with_context(|| format!("Comparaison {base:?} · {}", w.git_error))?;
        let p = r.comparison.as_ref().context("Comparaison absente")?;
        ensure!(
            p.query.base == base && p.total == total && r.branch == "duo/theme",
            "Comparaison {:?} {} {}",
            p.query.base,
            p.total,
            r.branch
        );
        Ok(())
    })?
}

pub(super) async fn run(
    view: &View,
    root: &std::path::Path,
    path: &str,
    cx: &mut Cx,
) -> Result<()> {
    let index = std::fs::read(root.join(".git/index"))?;
    let head = std::fs::read(root.join(".git/HEAD"))?;
    let document = std::fs::read(root.join(path))?;
    view.update(cx, |w, cx| {
        w.panel = Panel::Files;
        w.compact_panel = false;
        w.sidebar = false;
        w.git_report = None;
        cx.notify();
    })?;
    open_completion_file(view, path, cx).await?;
    // The smoke workspace deliberately starts with unreadable settings.
    // Hold a profile write open to defer checkpoints on this isolated copy.
    let previous = view.update(cx, |w, _| -> Result<_> {
        let mut settings = WorkspaceSettings::default();
        settings.readable = true;
        let _pending = settings.begin_change(|_| {})?;
        Ok(std::mem::replace(&mut w.settings, settings))
    })??;
    index_key(view, "ctrl-shift-d", cx).await?;
    check(view, Base::Head, 0, cx).await?;
    dispatch_editor_action(view, action::DiffBranch, cx).await?;
    check(view, Base::DefaultBranch, 1, cx).await?;
    dispatch_editor_action(view, action::ToggleDiffBase, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let bytes = serde_json::to_vec(&w.settings.snapshot())?;
        ensure!(
            serde_json::from_slice::<Settings>(&bytes)?.git_diff_base == GitDiffBase::DefaultBranch
        );
        Ok(())
    })??;
    dispatch_editor_action(view, action::Diff, cx).await?;
    check(view, Base::DefaultBranch, 1, cx).await?;
    dispatch_editor_action(view, action::DiffHead, cx).await?;
    check(view, Base::Head, 0, cx).await?;
    dispatch_editor_action(view, action::ToggleDiffBase, cx).await?;
    view.update(cx, |w, _| -> Result<()> {
        ensure!(w.settings.git_diff_base == GitDiffBase::Head);
        w.settings = previous;
        Ok(())
    })??;
    let scratch = root.join("nouveau.txt");
    std::fs::write(&scratch, "untracked\n")?;
    dispatch_editor_action(view, action::Add, cx).await?;
    check(view, Base::Head, 1, cx).await?;
    dispatch_editor_action(view, zed_actions::git::ViewUncommittedChanges, cx).await?;
    check(view, Base::Head, 1, cx).await?;
    dispatch_editor_action(view, zed_actions::git::ViewUnstagedChanges, cx).await?;
    check(view, Base::Unstaged, 1, cx).await?;
    dispatch_editor_action(view, zed_actions::git::ViewStagedChanges, cx).await?;
    check(view, Base::Staged, 0, cx).await?;
    BRANCH_POINT.set(None);
    dispatch_editor_action(view, action::CompareWithBranch, cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.git_report
                .as_ref()
                .and_then(|r| r.picker.as_ref())
                .is_some_and(|p| p.query.compare)
        );
        Ok(())
    })??;
    shot(cx, "branches").await;
    FILE.set(None);
    tap_control(view, &BRANCH_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .context("Choix de branche")?;
        ensure!(
            page.label == "main" && page.total == 2 && page.files.iter().any(|f| f.path == path)
        );
        Ok(())
    })??;
    shot(cx, "files").await;
    tap_control(view, &FILE, cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .context("Ouvrir le diff")?;
        let patch = page.patch.as_deref().context("Diff absent")?;
        ensure!(
            patch.contains("-const LIMIT: usize = 40;")
                && patch.contains("+const LIMIT: usize = 20;")
                && !patch.contains("untracked"),
            "Diff de branche incorrect"
        );
        Ok(())
    })??;
    shot(cx, "patch").await;
    git_documents_smoke::tap_open(view, false, cx).await?;
    ensure!(
        std::fs::read(root.join(".git/index"))? == index
            && std::fs::read(root.join(".git/HEAD"))? == head
            && std::fs::read(root.join(path))? == document
    );
    std::fs::remove_file(scratch)?;
    view.update_in(cx, |w, win, cx| close_completion_file(w, win, cx))??;
    eprintln!(
        "ZED_GIT_COMPARE_OK local · ctrl-shift-d · Diff · DiffBranch · DiffHead · ToggleDiffBase · Add · staged · unstaged · CompareWithBranch · touch · index unchanged"
    );
    Ok(())
}
