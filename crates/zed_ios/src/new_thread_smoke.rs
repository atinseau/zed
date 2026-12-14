use super::agent_diagnostics_smoke::tap;
use super::context_smoke::{key, send};
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::thread_mention_smoke::ready;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

async fn verify_menu(view: &View, open: bool, cx: &mut Cx) -> Result<()> {
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            (w.tabs[w.active].thread.menu == Some(agent::ThreadMenu::New)) == open,
            "menu · {}",
            w.notice
        );
        Ok(())
    })??;
    Ok(())
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-resume").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    let original = view.update_in(cx, |w, win, cx| -> Result<_> {
        eprintln!(
            "ZED_NEW_THREAD_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        let scope = w.agent_scope()?;
        let tab = &mut w.tabs[w.active];
        let thread = &mut tab.thread;
        thread.namespace = Some(scope);
        thread.record.profile = "minimal".into();
        for n in 1..=crate::thread_store::MAX_TURNS {
            thread.record.push(
                "main.py",
                format!("Étape {n} · migration"),
                format!("Résultat {n} · 🦀"),
            );
        }
        thread.record.title = "Migration des données".into();
        let original = thread.record.id.clone();
        let owner = tab.editor.entity_id();
        w.save_thread(owner, cx);
        w.show_review(win, cx);
        Ok(original)
    })??;
    wait_thread(view, cx).await?;
    pause(cx, 320).await;
    tap(view, "limit-summary", cx).await?;
    ready(view, "source", cx).await?;
    key(view, "escape", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.form.is_none() && w.tabs[w.active].thread.record.id == original,
            "annulation"
        );
        Ok(())
    })??;
    key(view, "cmd-alt-shift-n", cx).await?;
    verify_menu(view, true, cx).await?;
    key(view, "escape", cx).await?;
    verify_menu(view, false, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.present(Form::ActionFilter, win, cx);
        w.input.update(cx, |e, cx| {
            e.set_text("agent::NewNativeAgentThreadFromSummary", win, cx)
        });
        let action = w
            .action_rows(cx)
            .into_iter()
            .find(|(_, a)| matches!(a, view::PanelAction::File("thread-summary")))
            .context("palette")?
            .1;
        w.command(action, win, cx);
        Ok(())
    })??;
    ready(view, "source", cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |_, win, cx| -> Result<()> {
        let action = cx.build_action(
            "agent::NewNativeAgentThreadFromSummary",
            Some(serde_json::json!({"from_session_id":original})),
        )?;
        win.dispatch_action(action, cx);
        Ok(())
    })??;
    pause(cx, 260).await;
    ready(view, "source", cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| w.show_review(win, cx))?;
    pause(cx, 250).await;
    tap(view, "new-menu", cx).await?;
    verify_menu(view, true, cx).await?;
    capture("nt", mode, id, "menu", cx).await?;
    tap(view, "continue-thread", cx).await?;
    ready(view, "source", cx).await?;
    capture("nt", mode, id, "source", cx).await?;
    tap(view, "Résumer", cx).await?;
    ready(view, "summary", cx).await?;
    capture("nt", mode, id, "summary", cx).await?;
    tap(view, "Créer le fil", cx).await?;
    let new_id = view.update_in(cx, |w, win, cx| -> Result<_> {
        let thread = &w.tabs[w.active].thread;
        let sources = w.active_sources(w.active);
        ensure!(
            thread.record.id != original
                && thread.record.turns.is_empty()
                && thread.record.profile == "minimal"
                && thread.pending.is_none(),
            "destination"
        );
        ensure!(
            sources.threads.len() == 1
                && sources.threads[0].id == original
                && sources.files.is_empty()
                && w.input.read(cx).text(cx).is_empty(),
            "contexte"
        );
        let next = thread.record.id.clone();
        w.input.update(cx, |e, cx| {
            e.set_text("Quelle est la prochaine étape ?", win, cx)
        });
        w.keep_draft(win, cx);
        w.continue_thread(original.clone(), win, cx);
        ensure!(
            w.form.is_none() && w.tabs[w.active].thread.drafts[0].is_some(),
            "lost draft"
        );
        w.present(Form::Prompt(false), win, cx);
        win.dismiss_virtual_keyboard();
        Ok(next)
    })??;
    pause(cx, 350).await;
    capture("nt", mode, id, "draft", cx).await?;
    send(view, "Quelle est la prochaine étape ?", cx).await?;
    view.update_in(cx, |w, win, cx| w.thread_command("thread-history", win, cx))?;
    wait_thread(view, cx).await?;
    pause(cx, 250).await;
    view.read_with(cx, |w, _| -> Result<()> {
        let rows = &w.tabs[w.active]
            .thread
            .library
            .as_ref()
            .context("historique")?
            .rows;
        ensure!(
            rows.len() == 2
                && rows.iter().any(|r| r.id == original && r.count == 100)
                && rows.iter().any(|r| r.id == new_id && r.count == 1)
        );
        Ok(())
    })??;
    capture("nt", mode, id, "history", cx).await?;
    view.update(cx, |w, cx| w.resume_thread(original.clone(), cx))?;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].thread.record.id == original
                && w.tabs[w.active].thread.record.turns.len() == 100
        );
        w.show_review(win, cx);
        Ok(())
    })??;
    key(view, "cmd-n", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].thread.record.turns.is_empty() && w.tabs[w.active].path == "main.py",
            "cmd-n · {} turns · file_form={} · {}",
            w.tabs[w.active].thread.record.turns.len(),
            matches!(w.form, Some(Form::File)),
            w.notice
        );
        w.thread_command("thread-private", win, cx);
        w.continue_thread(original.clone(), win, cx);
        ensure!(
            w.form.is_none() && w.tabs[w.active].thread.private,
            "fil privé"
        );
        Ok(())
    })??;
    eprintln!(
        "ZED_NEW_THREAD_UI_OK {mode} · plus · cmd-alt-shift-n · escape · palette · GPUI · 100 turns · draft · history · cmd-n · private"
    );
    Ok(())
}
