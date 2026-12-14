use super::semantic_smoke::{pause, press};
use super::task_smoke::capture;
use super::*;
use crate::agent_review::Decision;
use gpui::{AsyncWindowContext, WeakEntity};
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    pub(super) static MENU:Point=const {std::cell::Cell::new(None)};
    static REJECT:Point=const {std::cell::Cell::new(None)};
}
pub(in crate::ios) fn mark(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|children, _, _| REJECT.set(children.first().map(|b| b.center())))
}
pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "sftp" {
                w.settings.servers.first().cloned().context("SFTP")?
            } else {
                storage::paired().context("Mac")?.server
            };
            w.open_project(Project::Server(remote), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    for name in ["notes.txt", "article.txt"] {
        view.update_in(cx, |w, win, cx| w.choose(name.into(), false, win, cx))?;
        wait_for_storage(view, cx).await?;
    }
    let (a, b) = view.read_with(cx, |w, _| -> Result<_> {
        ensure!(w.tabs[w.active].path == "article.txt");
        Ok((
            w.tabs[w.active].editor.clone(),
            w.tabs
                .iter()
                .find(|t| t.path == "notes.txt")
                .context("Notes")?
                .editor
                .clone(),
        ))
    })??;
    let gap = "café 🦀\n".repeat(10);
    let base = format!("Titre\n{gap}Fin\n");
    let partial = format!("Titre\nRésumé 🪶\n{gap}Fin\n");
    let after = format!("Titre\nRésumé 🪶\n{gap}Fin.\n");
    macro_rules! key {
        ($name:literal) => {{
            picker_keystroke(view, $name, cx).await?;
            pause(cx, 190).await;
        }};
    }
    macro_rules! check {
        ($t:ident,$app:ident,$test:expr) => {{
            view.read_with(cx, |w, $app| -> Result<()> {
                let $t = &w.tabs[w.active].thread;
                ensure!(
                    $test,
                    "{} · {:?} · {} · {}",
                    stringify!($test),
                    $t.proposal.as_ref().map(|p| p.review.counts()),
                    w.notice,
                    $t.error
                );
                Ok(())
            })??;
        }};
    }
    macro_rules! request {
        () => {{
            view.update_in(cx, |w, win, cx| -> Result<()> {
                w.thread_command("thread-private", win, cx);
                w.toggle_attachment(a.entity_id(), b.entity_id(), cx);
                w.ask_agent("Révise le titre et les notes".into(), true, cx)?;
                w.show_review(win, cx);
                Ok(())
            })??;
            for _ in 0..160 {
                pause(cx, 60).await;
                if view.read_with(cx, |w, _| w.tabs[w.active].thread.pending.is_none())? {
                    break;
                }
            }
            pause(cx, 280).await;
            check!(
                t,
                _cx,
                t.proposal
                    .as_ref()
                    .is_some_and(|p| p.review.counts() == (3, 3))
            );
        }};
    }
    request!();
    let old = view.read_with(cx, |w, _| {
        w.tabs[w.active].thread.proposal.as_ref().unwrap().id
    })?;
    let first = AGENT_BUTTONS.get()[0].context("First block")?;
    press(view, first.x.into(), first.y.into(), cx).await?;
    check!(
        t,
        _cx,
        t.proposal.as_ref().unwrap().review.counts() == (2, 3)
    );
    capture("rv", mode, id, "blocks", cx).await?;
    tap_control(view, &MENU, cx).await?;
    pause(cx, 210).await;
    check!(t, _cx, t.review_menu);
    capture("rv", mode, id, "menu", cx).await?;
    tap_control(view, &REJECT, cx).await?;
    pause(cx, 200).await;
    check!(
        t,
        app,
        t.proposal
            .as_ref()
            .is_some_and(|p| p.review.counts() == (1, 1))
            && a.read(app).text(app) == base
    );
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(w.apply_proposal(old, win, cx).is_err(), "replayed tap");
        Ok(())
    })??;
    capture("rv", mode, id, "partial", cx).await?;
    key!("cmd-y");
    check!(
        t,
        app,
        t.proposal.is_none() && t.rejected.is_some() && a.read(app).text(app) == partial
    );
    view.update_in(cx, |w, win, cx| w.show_review(win, cx))?;
    pause(cx, 200).await;
    key!("shift-alt-u");
    check!(
        t,
        _cx,
        t.proposal
            .as_ref()
            .is_some_and(|p| p.review.counts() == (2, 2))
    );
    check!(
        t,
        _cx,
        t.proposal.as_ref().unwrap().review.files[0].blocks[1]
            .diff
            .starts_with("@@ -10,4 +10,4 @@")
    );
    capture("rv", mode, id, "restore", cx).await?;
    key!("cmd-alt-z");
    check!(t, _cx, t.proposal.is_none() && t.rejected.is_some());
    key!("shift-alt-u");
    view.update_in(cx, |w, win, cx| {
        w.compact_panel = false;
        w.sidebar = false;
        w.focus(win, cx);
        cx.notify();
    })?;
    pause(cx, 250).await;
    key!("shift-ctrl-r");
    check!(t, _cx, t.proposal.is_some());
    view.update_in(cx, |w, win, cx| {
        assert!(w.compact_panel && w.panel == Panel::Agent);
        b.update(cx, |ed, cx| ed.replace_text_in_range(None, "!", win, cx));
    })?;
    key!("shift-alt-y");
    check!(
        t,
        app,
        t.proposal.is_some()
            && a.read(app).text(app) == partial
            && b.read(app).text(app).contains('!')
    );
    view.update_in(cx, |_, win, cx| {
        b.update(cx, |ed, cx| ed.undo(&Undo, win, cx))
    })?;
    key!("shift-alt-y");
    check!(
        t,
        app,
        t.proposal.is_none()
            && a.read(app).text(app) == after
            && b.read(app).text(app) == "gamma\n"
    );
    view.update_in(cx, |_, win, cx| {
        for editor in [&a, &a, &b] {
            editor.update(cx, |ed, cx| ed.undo(&Undo, win, cx));
        }
    })?;
    check!(
        t,
        app,
        t.proposal.is_none() && a.read(app).text(app) == base && b.read(app).text(app) == "bêta\n"
    );
    request!();
    key!("shift-alt-z");
    check!(t, _cx, t.rejected.is_some() && t.proposal.is_none());
    view.update_in(cx, |w, win, cx| -> Result<()> {
        for command in [
            "agent::UndoLastReject",
            "agent::OpenAgentDiff",
            "agent::RejectAll",
        ] {
            w.present(Form::ActionFilter, win, cx);
            w.input
                .update(cx, |field, cx| field.set_text(command, win, cx));
            let action = w
                .action_rows(cx)
                .into_iter()
                .find(|(_, a)| matches!(a,view::PanelAction::File(key) if *key==command))
                .with_context(|| format!("Missing {command}"))?
                .1;
            w.command(action, win, cx);
        }
        ensure!(w.tabs[w.active].thread.rejected.is_some());
        w.thread_command("thread-private", win, cx);
        ensure!(
            w.tabs[w.active]
                .thread
                .review_target(Decision::Undo)
                .is_none()
        );
        Ok(())
    })??;
    Ok(())
}
