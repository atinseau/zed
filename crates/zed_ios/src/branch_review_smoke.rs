use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use view::branch_context::PROMPT;
type View = WeakEntity<Workspace>;

async fn compare(view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| w.project_diff("git::DiffBranch", win, cx))?;
    wait_for_storage(view, cx).await?;
    pause(cx, 280).await;
    view.read_with(cx, |w, _| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .with_context(|| format!("Git · {} {}", w.notice, w.git_error))?;
        ensure!(
            page.label == "main" && page.total >= 35,
            "{} {}",
            page.label,
            page.total
        );
        Ok(())
    })?
}
async fn verify(view: &View, cx: &mut Cx) -> Result<()> {
    wait_for_storage(view, cx).await?;
    pause(cx, 250).await;
    view.read_with(cx, |w, cx| -> Result<()> {
        let session = w
            .composer
            .as_ref()
            .with_context(|| format!("no composer: {}", w.notice))?;
        let sources = &session.sources;
        let patch = sources
            .branch
            .as_ref()
            .with_context(|| format!("no branch: {}", w.notice))?;
        ensure!(
            w.picking_context()
                && sources.files.is_empty()
                && !sources.history
                && sources.threads.is_empty()
                && sources.diagnostics.is_none(),
            "leaked context"
        );
        ensure!(
            patch.uri == "zed:///agent/git-diff?base=main"
                && patch.text.contains("34.py")
                && patch.text.contains("+index = 42")
                && patch.text.contains("+working = 51")
                && !patch.text.contains("PRIVÉ"),
            "{}",
            patch.uri
        );
        ensure!(
            w.resolve_sources(w.active, false, sources, cx)?
                .0
                .is_empty()
        );
        let mut wrong = sources.clone();
        wrong.branch.as_mut().context("missing")?.scope.push('x');
        ensure!(w.resolve_sources(w.active, false, &wrong, cx).is_err());
        ensure!(w.resolve_sources(w.active, true, sources, cx).is_err());
        ensure!(w.input.read(cx).text(cx) == PROMPT, "prompt");
        Ok(())
    })?
}

pub(super) async fn run(view: &View, stage: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-review").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    let original = view.update_in(cx, |w, win, cx| -> Result<_> {
        eprintln!(
            "ZED_BRANCH_REVIEW_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        let scope = w.agent_scope()?;
        let tab = &mut w.tabs[w.active];
        tab.editor
            .update(cx, |e, cx| e.set_text("BROUILLON PRIVÉ", win, cx));
        let thread = &mut tab.thread;
        thread.namespace = Some(scope);
        thread.record.profile = "minimal".into();
        thread.record.push(
            "main.py",
            "ANCIEN FIL PRIVÉ".into(),
            "Réponse initiale".into(),
        );
        let original = thread.record.id.clone();
        let owner = tab.editor.entity_id();
        w.save_thread(owner, cx);
        Ok(original)
    })??;
    wait_thread(view, cx).await?;
    if mode == "sftp" {
        view.update_in(cx, |w, win, cx| -> Result<()> {
            ensure!(!w.git_supported());
            w.load_branch_context(false, win, cx);
            w.open_context(false, win, cx);
            w.load_branch_context(true, win, cx);
            ensure!(!w.busy && w.active_sources(w.active).branch.is_none());
            ensure!(w.tabs[w.active].thread.record.id == original);
            Ok(())
        })??;
        eprintln!("ZED_BRANCH_REVIEW_BLOCKED sftp · no Git · no request");
        return Ok(());
    }
    compare(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.tabs[w.active].thread.retry = Some(("Pending".into(), false));
        w.load_branch_context(false, win, cx);
        ensure!(!w.busy && w.tabs[w.active].thread.retry.is_some());
        w.tabs[w.active].thread.retry = None;
        w.load_branch_context(false, win, cx);
        ensure!(w.busy);
        w.show_review(win, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none()
            && w.tabs[w.active].thread.record.id == original)?,
        "stale reply"
    );
    compare(view, cx).await?;
    capture("br", mode, id, "git", cx).await?;
    tap(view, "branch-review", cx).await?;
    verify(view, cx).await?;
    capture("br", mode, id, "patch", cx).await?;
    tap(view, "Replier le diff", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.composer.as_ref().is_some_and(|s| s
            .branch_collapsed
            && s.sources
                .branch
                .as_ref()
                .is_some_and(|p| p.label() == "Diff · main · 35 fichiers")))?
    );
    tap(view, "Afficher le diff", cx).await?;
    tap(view, "Retirer le diff", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.active_sources(w.active).branch.is_none())?);
    view.update_in(cx, |w, win, cx| {
        w.input.update(cx, |input, cx| {
            input.set_text(format!("{PROMPT}@diff"), win, cx)
        })
    })?;
    tap(view, "@Diff", cx).await?;
    verify(view, cx).await?;
    view.update_in(cx, |w, win, cx| w.dismiss(win, cx))?;
    compare(view, cx).await?;
    view.update_in(cx, |_, win, cx| -> Result<()> {
        let action = cx.build_action(
            "agent::ReviewBranchDiff",
            Some(serde_json::json!({
                "base_ref":"duo/ref+v2",
                "diff_text":"diff --git a/a b/a\\n+code"
            })),
        )?;
        win.dispatch_action(action, cx);
        Ok(())
    })??;
    pause(cx, 220).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let sources = w.active_sources(w.active);
        ensure!(
            sources
                .branch
                .is_some_and(|p| p.uri == "zed:///agent/git-diff?base=duo%2Fref%2Bv2")
                && sources.files.is_empty()
                && w.picking_context(),
            "action agent"
        );
        w.dismiss(win, cx);
        Ok(())
    })??;
    compare(view, cx).await?;
    key(view, "cmd-alt-g", cx).await?;
    key(view, "r", cx).await?;
    verify(view, cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(!w.picking_context() && w.tabs[w.active].thread.record.id != original);
        w.keep_draft(win, cx);
        ensure!(w.tabs[w.active].thread.drafts[0].is_some(), "lost draft");
        w.present(Form::Prompt(false), win, cx);
        ensure!(w.active_sources(w.active).branch.is_some());
        win.dismiss_virtual_keyboard();
        Ok(())
    })??;
    pause(cx, 430).await;
    capture("br", mode, id, "draft", cx).await?;
    view.update_in(cx, |w, win, cx| w.submit(win, cx))?;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.thread.record.turns.len() == 1 && tab.thread.record.profile == "minimal",
            "{} {}",
            w.notice,
            tab.thread.error
        );
        ensure!(tab.dirty && tab.editor.read(cx).text(cx) == "BROUILLON PRIVÉ");
        let store =
            crate::thread_store::Store::open(&thread_history::database(), w.agent_scope()?)?;
        ensure!(store.get(&original)?.turns.len() == 1);
        win.dismiss_virtual_keyboard();
        Ok(())
    })??;
    pause(cx, 250).await;
    capture("br", mode, id, "answer", cx).await?;
    eprintln!(
        "ZED_BRANCH_REVIEW_OK {mode} · touch · chord · action · stale · draft · scope · fold · detach · @Diff · history · preserved"
    );
    Ok(())
}
