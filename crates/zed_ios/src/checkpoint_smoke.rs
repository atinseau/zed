use super::semantic_smoke::{pause, press};
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static DEFER: Point = const {std::cell::Cell::new(None)};
    static RESUME: Point = const {std::cell::Cell::new(None)};
    static REMOVE: Point = const {std::cell::Cell::new(None)};
}
pub(in crate::ios) fn mark(row: gpui::Div, defer: bool) -> gpui::Div {
    row.on_children_prepainted(move |children, _, _| {
        let first = children.first().map(|b| b.center());
        if defer {
            DEFER.set(first)
        } else {
            RESUME.set(first);
            REMOVE.set(children.get(1).map(|b| b.center()));
        }
    })
}

pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    stage: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let (mode, phase) = stage.split_once('-').context("Stage")?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let r = if mode == "sftp" {
                w.settings.servers.first().cloned().context("SFTP")?
            } else {
                storage::paired().context("Mac")?.server
            };
            w.open_project(Project::Server(r), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    let paths: &[&str] = if phase == "seed" {
        &["notes.txt", "article.txt"]
    } else {
        &["owner.txt"]
    };
    for name in paths {
        view.update_in(cx, |w, win, cx| w.choose(name.to_string(), false, win, cx))?;
        wait_for_storage(view, cx).await?;
    }
    macro_rules! settle {
        () => {{
            wait_for_storage(view, cx).await?;
            wait_thread(view, cx).await?;
            pause(cx, 220).await;
        }};
    }
    macro_rules! check {
        ($w:ident,$t:ident,$condition:expr) => {{
            view.read_with(cx, |$w, _| -> Result<()> {
                let $t = &$w.tabs[$w.active].thread;
                ensure!(
                    $condition,
                    "{phase} · {} · {} · {}",
                    stringify!($condition),
                    $w.notice,
                    $t.error
                );
                Ok(())
            })??;
        }};
    }
    macro_rules! touch {
        ($key:expr) => {{
            tap_control(view, $key, cx).await?;
            settle!();
        }};
    }
    if phase == "seed" {
        for temporary in [true, false] {
            view.update_in(cx, |w, win, cx| -> Result<()> {
                w.thread_command(
                    if temporary {
                        "thread-private"
                    } else {
                        "thread-new"
                    },
                    win,
                    cx,
                );
                let a = w.tabs[w.active].editor.entity_id();
                let b = w
                    .tabs
                    .iter()
                    .find(|t| t.path == "notes.txt")
                    .context("Notes")?
                    .editor
                    .entity_id();
                w.toggle_attachment(a, b, cx);
                w.ask_agent("Révise le titre et les notes".into(), true, cx)?;
                w.show_review(win, cx);
                Ok(())
            })??;
            settle!();
            check!(
                w,
                t,
                t.proposal.is_some() && t.record.review.is_empty() && !t.failed
            );
            if temporary {
                view.update_in(cx, |w, win, cx| -> Result<()> {
                    let p = w.tabs[w.active].thread.proposal.as_ref().unwrap().id;
                    w.defer_review(p, cx);
                    ensure!(w.error && w.notice == "Fil non disponible");
                    ensure!(w.tabs[w.active].thread.record.review.is_empty());
                    w.review_action(p, crate::agent_review::Decision::RejectAll, win, cx);
                    Ok(())
                })??;
                continue;
            }
        }
        let first = AGENT_BUTTONS.get()[0].context("First block")?;
        press(view, first.x.into(), first.y.into(), cx).await?;
        check!(w, t, t.proposal.as_ref().unwrap().review.counts() == (2, 3));
        touch!(&review_smoke::MENU);
        check!(w, t, t.review_menu && w.notice.is_empty() && !w.error);
        capture("cp", mode, id, "menu", cx).await?;
        touch!(&DEFER);
        check!(
            w,
            t,
            t.deferred() && !t.failed && t.record.revision >= 2 && t.attachments.is_empty()
        );
        capture("cp", mode, id, "saved", cx).await?;
        return Ok(());
    }
    view.update_in(cx, |w, win, cx| w.thread_command("thread-history", win, cx))?;
    settle!();
    check!(
        w,
        t,
        t.library
            .as_ref()
            .is_some_and(|l| l.rows.len() == 1 && l.rows[0].review)
    );
    if phase == "resume" {
        capture("cp", mode, id, "history", cx).await?;
    }
    touch!(&THREAD_POINT);
    check!(
        w,
        t,
        t.deferred() && t.proposal.is_none() && !t.explore && t.attachments.is_empty()
    );
    let owner = view.read_with(cx, |w, _| w.tabs[w.active].editor.entity_id())?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(w.ask_agent("Interdit".into(), false, cx).is_err());
        let rid = w.tabs[w.active].thread.record.id.clone();
        let model = w.settings.agent_model.replace("different-model".into());
        w.resume_review(rid.clone(), win, cx);
        w.settings.agent_model = model;
        ensure!(!w.busy && w.error && w.notice.contains("contexte"));
        let profile = std::mem::replace(&mut w.tabs[w.active].thread.record.profile, "ask".into());
        w.resume_review(rid, win, cx);
        w.tabs[w.active].thread.record.profile = profile;
        ensure!(!w.busy && w.error && w.notice.contains("profil"));
        Ok(())
    })??;
    touch!(&RESUME);
    if phase == "stale" {
        check!(
            w,
            t,
            w.error
                && w.notice.contains("notes.txt")
                && t.deferred()
                && !w
                    .tabs
                    .iter()
                    .any(|t| t.path == "article.txt" || t.path == "notes.txt")
        );
        capture("cp", mode, id, "stale", cx).await?;
        return Ok(());
    }
    check!(
        w,
        t,
        w.tabs[w.active].editor.entity_id() == owner
            && t.proposal
                .as_ref()
                .is_some_and(|p| p.review.counts() == (2, 3))
            && w.tabs.iter().all(|t| !t.dirty)
            && t.attachments.is_empty()
            && !t.explore
    );
    capture("cp", mode, id, "resume", cx).await?;
    picker_keystroke(view, "cmd-y", cx).await?;
    settle!();
    check!(
        w,
        t,
        t.proposal
            .as_ref()
            .is_some_and(|p| p.review.counts() == (1, 1))
            && w.tabs.iter().filter(|t| t.dirty).count() == 2
    );
    touch!(&review_smoke::MENU);
    touch!(&DEFER);
    check!(w, t, t.deferred() && !t.record.review.contains("gamma"));
    let article = view.read_with(cx, |w, _| {
        w.tabs
            .iter()
            .find(|t| t.path == "article.txt")
            .unwrap()
            .editor
            .clone()
    })?;
    view.update_in(cx, |_, win, cx| {
        article.update(cx, |e, cx| e.replace_text_in_range(None, "!", win, cx))
    })?;
    touch!(&RESUME);
    check!(
        w,
        t,
        w.error && w.notice.contains("article.txt") && t.deferred()
    );
    view.update_in(cx, |_, win, cx| {
        article.update(cx, |e, cx| e.undo(&Undo, win, cx))
    })?;
    picker_keystroke(view, "shift-ctrl-r", cx).await?;
    settle!();
    check!(
        w,
        t,
        t.proposal
            .as_ref()
            .is_some_and(|p| p.review.progress() == (2, 3) && p.review.counts() == (1, 1))
    );
    capture("cp", mode, id, "partial", cx).await?;
    picker_keystroke(view, "shift-alt-y", cx).await?;
    settle!();
    check!(
        w,
        t,
        t.proposal.is_none()
            && !t.failed
            && t.record.review.is_empty()
            && t.record
                .turns
                .last()
                .is_some_and(|(_, a)| a.ends_with("3/3"))
    );
    view.update_in(cx, |w, win, cx| -> Result<()> {
        for (path, text, n) in [
            ("notes.txt", "gamma\n".to_string(), 1),
            (
                "article.txt",
                format!("Titre\nRésumé 🪶\n{}Fin.\n", "café 🦀\n".repeat(10)),
                2,
            ),
        ] {
            let e = w
                .tabs
                .iter()
                .find(|t| t.path == path)
                .context("Closed file")?
                .editor
                .clone();
            ensure!(e.read(cx).text(cx) == text);
            for _ in 0..n {
                e.update(cx, |e, cx| e.undo(&Undo, win, cx));
            }
        }
        ensure!(w.tabs[w.active].editor.entity_id() == owner);
        let i = w
            .tabs
            .iter()
            .position(|t| t.path == "article.txt")
            .context("article")?;
        w.activate(i, win, cx);
        w.thread_command("thread-new", win, cx);
        let b = w
            .tabs
            .iter()
            .find(|t| t.path == "notes.txt")
            .unwrap()
            .editor
            .entity_id();
        w.toggle_attachment(w.tabs[i].editor.entity_id(), b, cx);
        w.ask_agent("Seconde revue".into(), true, cx)?;
        w.show_review(win, cx);
        Ok(())
    })??;
    settle!();
    touch!(&review_smoke::MENU);
    touch!(&DEFER);
    touch!(&REMOVE);
    check!(w, t, t.confirm_forget && t.deferred());
    touch!(&RESUME);
    check!(w, t, !t.confirm_forget && t.deferred());
    touch!(&REMOVE);
    touch!(&REMOVE);
    check!(
        w,
        t,
        !t.confirm_forget && !t.deferred() && !t.failed && !t.record.turns.is_empty()
    );
    Ok(())
}
