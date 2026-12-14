use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use crate::thread_store::{Effort, Thinking};
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use view::agent_thinking::{COMMANDS, Change};

type View = WeakEntity<Workspace>;

async fn verify(view: &View, expected: Thinking, cx: &mut Cx) -> Result<()> {
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| {
        let thread = &w.tabs[w.active].thread;
        let actual = w.thread_thinking(thread);
        ensure!(
            actual == expected,
            "attendu {expected:?}, obtenu {actual:?} · {}",
            w.notice
        );
        Ok(())
    })?
}

async fn ask(view: &View, expected: Thinking, cx: &mut Cx) -> Result<()> {
    verify(view, expected, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.show_review(win, cx);
        w.ask_agent(
            format!("Essai {}", expected.parameter().unwrap_or("auto")),
            false,
            cx,
        )?;
        let current = w.thread_thinking(&w.tabs[w.active].thread);
        w.change_thinking(Change::Toggle, win, cx);
        ensure!(
            w.thread_thinking(&w.tabs[w.active].thread) == current,
            "Réglage modifié pendant une requête"
        );
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.notice.clear();
        w.error = false;
        w.show_review(win, cx);
    })?;
    Ok(())
}

async fn dispatch(view: &View, name: &'static str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let action = cx.build_action(name, None)?;
        win.focus(&w.agent_focus, cx);
        win.dispatch_action(action, cx);
        Ok(())
    })??;
    pause(cx, 230).await;
    wait_thread(view, cx).await
}

pub(super) async fn run(view: &View, stage: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    let (mode, phase) = stage.split_once('-').context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    let high = Thinking::Enabled(Effort::High);
    let off = Thinking::Disabled(Effort::High);
    if phase == "resume" {
        verify(view, high, cx).await?;
        view.update_in(cx, |w, win, cx| -> Result<()> {
            ensure!(w.agent_catalog().default_id() == "minimal");
            let previous = w.settings.agent_model.replace("another-model".to_owned());
            ensure!(
                w.agent_catalog().thinking == Thinking::Automatic
                    && w.agent_catalog().default_id() == "write"
            );
            w.settings.agent_model = previous;
            w.thread_command("thread-history", win, cx);
            Ok(())
        })??;
        wait_thread(view, cx).await?;
        view.update(cx, |w, cx| -> Result<()> {
            let library = w.tabs[w.active]
                .thread
                .library
                .as_ref()
                .context("historique absent")?;
            let [item] = library.rows.as_slice() else {
                anyhow::bail!("historique inattendu")
            };
            w.resume_thread(item.id.clone(), cx);
            Ok(())
        })??;
        verify(view, off, cx).await?;
        view.update_in(cx, |w, win, cx| w.show_review(win, cx))?;
        key(view, "cmd-alt-'", cx).await?;
        capture("th", mode, id, "resume", cx).await?;
        dispatch(view, "agent::ResetThreadToDefaults", cx).await?;
        verify(view, high, cx).await?;
        view.update_in(cx, |w, win, cx| -> Result<()> {
            ensure!(w.tabs[w.active].thread.record.profile == "minimal");
            w.thread_command("thread-new", win, cx);
            Ok(())
        })??;
        ask(view, high, cx).await?;
        eprintln!("ZED_THINKING_RESUME_OK {mode} · SQLite · scoped defaults · new thread");
        return Ok(());
    }

    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_THINKING_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        for (command, _, _) in COMMANDS {
            w.present(Form::ActionFilter, win, cx);
            w.input
                .update(cx, |field, cx| field.set_text(command, win, cx));
            ensure!(
                w.action_rows(cx)
                    .into_iter()
                    .any(|(_, a)| matches!(a,view::PanelAction::File(key) if key==command)),
                "Action absente {command}"
            );
            w.dismiss(win, cx);
        }
        w.show_review(win, cx);
        Ok(())
    })??;
    ask(view, Thinking::Automatic, cx).await?;
    key(view, "cmd-alt-m", cx).await?;
    capture("th", mode, id, "menu", cx).await?;
    tap(view, "thinking-open", cx).await?;
    tap(view, "high", cx).await?;
    verify(view, high, cx).await?;
    capture("th", mode, id, "level", cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(w.tabs[w.active].thread.menu.is_none());
        w.profile_op(agent_profiles::Op::Choose("minimal".to_owned()), win, cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    dispatch(view, "agent::SaveThreadAsDefaults", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.agent_catalog().thinking == high && w.agent_catalog().default_id() == "minimal",
            "défaut · {}",
            w.notice
        );
        Ok(())
    })??;
    for level in [
        Effort::XHigh,
        Effort::Max,
        Effort::Minimal,
        Effort::Low,
        Effort::Medium,
        Effort::High,
    ] {
        key(view, "ctrl-'", cx).await?;
        ask(view, Thinking::Enabled(level), cx).await?;
    }
    key(view, "cmd-alt-k", cx).await?;
    verify(view, off, cx).await?;
    key(view, "cmd-alt-k", cx).await?;
    verify(view, high, cx).await?;
    key(view, "cmd-alt-'", cx).await?;
    tap(view, "thinking-off", cx).await?;
    verify(view, off, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.notice.is_empty())?,
        "Ancien niveau encore affiché"
    );
    capture("th", mode, id, "off", cx).await?;
    key(view, "cmd-alt-'", cx).await?;
    ask(view, off, cx).await?;
    eprintln!("ZED_THINKING_OK {mode} · menu · tap · shortcuts · palette · cycle · pending · save");
    Ok(())
}
