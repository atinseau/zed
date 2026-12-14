use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

thread_local! {
    static EXPAND:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static KEEP:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static ADD:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(move |b, _, _| ADD.set(b.first().map(|b| b.center())))
}
pub(in crate::ios) fn toolbar(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(move |items, _, _| {
        EXPAND.set(items.first().map(|b| b.center()));
        KEEP.set(items.get(1).map(|b| b.center()));
    })
}
fn gate(id: Uuid, tag: &str) -> std::path::PathBuf {
    storage::data().join(format!("qa-mq-gate-{tag}-{id}.ok"))
}
async fn wait_gate(id: Uuid, tag: &str, cx: &mut Cx) -> Result<()> {
    for _ in 0..250 {
        if gate(id, tag).exists() {
            return Ok(());
        }
        pause(cx, 20).await;
    }
    anyhow::bail!("no request {tag}")
}
async fn start(view: &View, tag: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.show_review(win, cx);
        w.ask_agent(tag.into(), false, cx)
    })??;
    wait_gate(id, tag, cx).await
}
async fn add(view: &View, text: &str, edit: bool, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.compose_follow(None, edit, win, cx);
        ensure!(matches!(w.form, Some(Form::Follow(_))), "no composer");
        w.input
            .update(cx, |e, cx| e.set_text(text.to_owned(), win, cx));
        w.apply(win, cx)
    })??;
    Ok(())
}
async fn key(view: &View, key: &'static str, cx: &mut Cx) -> Result<()> {
    pause(cx, 155).await;
    picker_keystroke(view, key, cx).await?;
    pause(cx, 155).await;
    Ok(())
}
async fn finished(view: &View, expected: &str, cx: &mut Cx) -> Result<()> {
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.turns.last().is_some_and(|(q, _)| q == expected) && t.queue.first().is_none(),
            "missing {:.52} · {} waiting · {:?} · {}",
            expected,
            t.queue.entries.len(),
            t.queue.paused,
            w.notice
        );
        Ok(())
    })??;
    Ok(())
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-queue").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    start(view, "Plan", id, cx).await?;
    ADD.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, &ADD, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(matches!(w.form, Some(Form::Follow(_))), "tap");
        w.input
            .update(cx, |e, cx| e.set_text("Première question", win, cx));
        Ok(())
    })??;
    pause(cx, 400).await;
    capture("mq", mode, id, "compose", cx).await?;
    key(view, "enter", cx).await?;
    add(view, "Comment vérifier la correction ?", false, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.queue_action("queue-toggle", None, win, cx)
    })?;
    pause(cx, 260).await;
    capture("mq", mode, id, "queue", cx).await?;
    key(view, "cmd-ctrl-e", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::Follow(_)))
                && w.input.read(cx).text(cx) == "Première question",
            "edit first"
        );
        Ok(())
    })??;
    std::fs::remove_file(gate(id, "Plan"))?;
    wait_thread(view, cx).await?;
    let owner = view.update_in(cx, |w, win, cx| -> Result<_> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.turns.len() == 1 && t.queue.entries.len() == 2,
            "sent while editing"
        );
        let index = w.active;
        w.input.update(cx, |e, cx| {
            e.set_text("Quels fichiers faut-il corriger ?", win, cx)
        });
        w.apply(win, cx)?;
        w.open_document("second.py".into(), "ne_pas_envoyer = 1".into(), win, cx);
        Ok(index)
    })??;
    wait_gate(id, "second", cx).await?;
    std::fs::remove_file(gate(id, "second"))?;
    pause(cx, 300).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].path == "second.py" && w.tabs[w.active].thread.record.turns.is_empty(),
            "focus stolen"
        );
        w.activate(owner, win, cx);
        w.show_review(win, cx);
        Ok(())
    })??;
    finished(view, "Comment vérifier la correction ?", cx).await?;
    pause(cx, 200).await;
    capture("mq", mode, id, "delivered", cx).await?;

    start(view, "Stop", id, cx).await?;
    add(view, "Retirer", false, cx).await?;
    add(view, "Vider", false, cx).await?;
    let wide = view.update_in(cx, |w, win, cx| {
        if !w.wide_layout(win) {
            return false;
        }
        win.focus(&w.tabs[w.active].editor.focus_handle(cx), cx);
        cx.notify();
        true
    })?;
    if wide {
        pause(cx, 180).await;
        view.update_in(cx, |w, win, cx| -> Result<()> {
            ensure!(
                w.tabs[w.active].editor.focus_handle(cx).is_focused(win),
                "editor focus"
            );
            Ok(())
        })??;
        let _ = dispatch_key(view, "escape", cx).await?;
        pause(cx, 130).await;
        view.update_in(cx, |w, win, cx| -> Result<()> {
            ensure!(
                w.tabs[w.active].thread.pending.is_some(),
                "editor Escape stopped Agent"
            );
            w.show_review(win, cx);
            Ok(())
        })??;
        eprintln!("ZED_COMPOSER_EDITOR_ESCAPE_OK");
    }
    key(view, "escape", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.pending.is_none() && t.queue.paused.is_some() && t.queue.entries.len() == 2,
            "stop"
        );
        Ok(())
    })??;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(w.require_empty_queues().is_err() && w.can_switch().is_err());
        let index = w.active;
        let editor = w.tabs[index].editor.clone();
        w.close(index, win, cx);
        ensure!(
            w.tabs[index].editor == editor && w.tabs[index].thread.queue.expanded,
            "pending queue lost"
        );
        w.queue_action("queue-toggle", None, win, cx);
        Ok(())
    })??;
    std::fs::remove_file(gate(id, "Stop"))?;
    key(view, "cmd-shift-backspace", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.tabs[w.active]
                .thread
                .queue
                .first()
                .context("missing queue")?
                .text
                == "Vider"
        );
        Ok(())
    })??;
    key(view, "cmd-alt-backspace", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(w.tabs[w.active].thread.queue.first().is_none());
        Ok(())
    })??;

    start(view, "Lent", id, cx).await?;
    add(view, "Priorité", false, cx).await?;
    add(view, "Dernière", false, cx).await?;
    key(view, "cmd-alt-shift-enter", cx).await?;
    finished(view, "Dernière", cx).await?;
    std::fs::remove_file(gate(id, "Lent"))?;

    start(view, "Interruption", id, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.compose_follow(None, false, win, cx);
        w.input
            .update(cx, |e, cx| e.set_text("Priorité\nImmédiat", win, cx))
    })?;
    key(view, "shift-alt-escape", cx).await?;
    key(view, "cmd-shift-enter", cx).await?;
    std::fs::remove_file(gate(id, "Interruption"))?;
    finished(view, "Priorité\nImmédiat", cx).await?;

    start(view, "Contexte", id, cx).await?;
    add(view, "Relis le fichier.", false, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_text("brouillon = 2\n", win, cx))
    })?;
    std::fs::remove_file(gate(id, "Contexte"))?;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].thread.queue.paused.is_some(),
            "changed file"
        );
        w.queue_action("queue-toggle", None, win, cx);
        Ok(())
    })??;
    pause(cx, 260).await;
    capture("mq", mode, id, "paused", cx).await?;
    key(view, "cmd-ctrl-e", cx).await?;
    key(view, "enter", cx).await?;
    finished(view, "Relis le fichier.", cx).await?;

    start(view, "Panne", id, cx).await?;
    add(view, "Réessai", false, cx).await?;
    std::fs::remove_file(gate(id, "Panne"))?;
    for _ in 0..250 {
        if view.read_with(cx, |w, _| w.tabs[w.active].thread.queue.paused.is_some())? {
            break;
        }
        pause(cx, 20).await;
    }
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.queue.paused.is_some() && t.queue.first().context("restored")?.text == "Réessai",
            "failed request"
        );
        w.present(Form::ActionFilter, win, cx);
        w.input.update(cx, |f, cx| {
            f.set_text("agent::SendNextQueuedMessage", win, cx)
        });
        let action = w
            .action_rows(cx)
            .into_iter()
            .find(|(_, a)| matches!(a, view::PanelAction::File("agent::SendNextQueuedMessage")))
            .context("palette")?
            .1;
        w.command(action, win, cx);
        Ok(())
    })??;
    finished(view, "Réessai", cx).await?;

    view.update(cx, |w, cx| w.toggle_exploration(cx))?;
    start(view, "Inspection", id, cx).await?;
    add(view, "Sans ce fichier", false, cx).await?;
    key(view, "cmd-ctrl-s", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.tabs[w.active]
                .thread
                .queue
                .first()
                .context("missing steer")?
                .steer,
            "steer"
        );
        Ok(())
    })??;
    std::fs::remove_file(gate(id, "Inspection"))?;
    let denied = open_tool_preview(view, cx).await?;
    ensure!(denied.contains("confidentiel"));
    permission_key(view, "cmd-alt-z", cx).await?;
    finished(view, "Inspection\n\nSans ce fichier", cx).await?;

    start(view, "Revue", id, cx).await?;
    add(view, "Corrige", true, cx).await?;
    add(view, "Après revue", false, cx).await?;
    std::fs::remove_file(gate(id, "Revue"))?;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.proposal.is_some() && t.queue.entries.len() == 1,
            "review gate"
        );
        w.review_command("agent::RejectAll", win, cx);
        Ok(())
    })??;
    finished(view, "Après revue", cx).await?;
    compose_multiline(view, mode, id, cx).await?;
    view.update_in(cx, |w, win, cx| w.thread_command("thread-private", win, cx))?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.tabs[w.active].thread.drafts[0].is_none(),
            "private draft leak"
        );
        Ok(())
    })??;
    start(view, "Privé", id, cx).await?;
    add(view, "Suite privée\nEn mémoire", false, cx).await?;
    std::fs::remove_file(gate(id, "Privé"))?;
    finished(view, "Suite privée\nEn mémoire", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(t.private && t.record.revision == 0 && t.record.turns.len() == 2);
        Ok(())
    })??;
    Ok(())
}

async fn compose_multiline(view: &View, mode: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    const PREFIX: &str = "Explique ce code 🦀";
    const CODE: &str = "    def état():\n        return 42";
    const END: &str = "Propose un test.";
    let expected = format!("{PREFIX}\n{CODE}\n{END}");
    EXPAND.set(None);
    KEEP.set(None);
    let (keys, editor) = view.update_in(cx, |w, win, cx| -> Result<_> {
        w.present(Form::Prompt(false), win, cx);
        Ok((
            EditorCommands::for_window(win).context("UIKit")?,
            w.input.clone(),
        ))
    })??;
    pause(cx, 480).await;
    keys.insert_text(PREFIX)?;
    keys.insert_text("\n")?;
    pause(cx, 150).await;
    let previous = view.update(cx, |w, cx| -> Result<_> {
        ensure!(
            w.input == editor && w.input.read(cx).text(cx) == format!("{PREFIX}\n"),
            "Return submitted or ignored"
        );
        let previous = cx.read_from_clipboard();
        cx.write_to_clipboard(ClipboardItem::new_string(CODE.into()));
        Ok(previous)
    })??;
    let result = key(view, "cmd-shift-v", cx).await;
    view.update(cx, |_, cx| {
        cx.write_to_clipboard(previous.unwrap_or_else(|| ClipboardItem::new_string(String::new())))
    })?;
    result?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            w.input.read(cx).text(cx) == format!("{PREFIX}\n{CODE}"),
            "raw paste: {:?}",
            w.input.read(cx).text(cx)
        );
        Ok(())
    })??;
    key(view, "shift-enter", cx).await?;
    keys.insert_text(END)?;
    pause(cx, 160).await;
    tap_control(view, &EXPAND, cx).await?;
    pause(cx, 260).await;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            w.composer.as_ref().is_some_and(|s| s.expanded) && w.input == editor,
            "touch expand"
        );
        ensure!(
            editor.read(cx).text(cx) == expected,
            "line break: {:?}",
            editor.read(cx).text(cx)
        );
        Ok(())
    })??;
    capture("mq", mode, id, "expanded", cx).await?;
    key(view, "shift-alt-escape", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.composer.as_ref().is_some_and(|s| !s.expanded),
            "key collapse"
        );
        Ok(())
    })??;
    tap_control(view, &KEEP, cx).await?;
    pause(cx, 180).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.form.is_none() && w.tabs[w.active].thread.pending.is_none(),
            "draft sent"
        );
        w.present(Form::Prompt(true), win, cx);
        ensure!(w.input.read(cx).text(cx).is_empty(), "question in edit");
        w.dismiss(win, cx);
        w.present(Form::Prompt(false), win, cx);
        ensure!(
            editor == w.input && editor.read(cx).text(cx) == expected,
            "lost draft"
        );
        Ok(())
    })??;
    pause(cx, 360).await;
    capture("mq", mode, id, "draft", cx).await?;
    key(view, "enter", cx).await?;
    finished(view, &expected, cx).await?;
    let long = format!("{}\nFin du bloc", "    valeur = 'é'\n".repeat(300));
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.present(Form::Prompt(false), win, cx);
        ensure!(w.input.read(cx).text(cx).is_empty(), "sent draft restored");
        for bad in [
            "  \n\t".to_owned(),
            "x".repeat(crate::thread_store::MAX_PROMPT + 1),
        ] {
            w.input.update(cx, |f, cx| f.set_text(bad.clone(), win, cx));
            ensure!(
                w.apply(win, cx).is_err() && w.input.read(cx).text(cx) == bad,
                "bad prompt sent or lost"
            );
        }
        w.input
            .update(cx, |f, cx| f.set_text(long.clone(), win, cx));
        Ok(())
    })??;
    key(view, "shift-alt-escape", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(w.composer.as_ref().is_some_and(|s| s.expanded));
        Ok(())
    })??;
    key(view, "enter", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            w.form.is_none(),
            "expanded send ignored · {} bytes · {}",
            w.input.read(cx).text(cx).len(),
            w.notice
        );
        Ok(())
    })??;
    finished(view, &long, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.present(Form::Prompt(false), win, cx);
        w.input
            .update(cx, |f, cx| f.set_text("ne_pas_envoyer", win, cx));
        w.keep_draft(win, cx);
        ensure!(w.tabs[w.active].thread.drafts[0].is_some());
        Ok(())
    })??;
    Ok(())
}
