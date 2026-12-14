use super::agent_diagnostics_smoke::tap;
use super::context_smoke::{CLEAR, key, send};
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use crate::thread_store::{Access, Record, Store};
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use thread_mention::Page;
use uuid::Uuid;
type View = WeakEntity<Workspace>;

fn seed(db: Store) -> Result<()> {
    for (title, archived) in [
        ("Cache du projet", false),
        ("Migration SQLite", false),
        ("Ancien format", true),
    ] {
        let mut record = Record::default();
        for n in 1..=6 {
            record.push(
                "src/store.rs",
                format!("Question {n} · {title}"),
                format!("Réponse {n} · 🦀"),
            );
        }
        record.title = title.into();
        db.save(&record)?;
        let mut record = db.get(&record.id)?;
        record.review = "CORRECTIF PRIVÉ".into();
        record.keep_tool(&Access {
            id: Uuid::new_v4(),
            turn: 0,
            slot: 0,
            tool: "read_file".into(),
            title: "Partagé · read_file · fichier".into(),
            shared: Some("OUTIL PRIVÉ".into()),
            open: true,
        })?;
        record.archived = archived;
        db.save(&record)?;
    }
    Ok(())
}

pub(super) async fn ready(view: &View, step: &str, cx: &mut Cx) -> Result<()> {
    for _ in 0..150 {
        if view.read_with(cx, |w, _| -> Result<bool> {
            let picker = w.mentions().context("missing picker")?;
            ensure!(picker.error.is_none(), "{:?}", picker.error);
            Ok(matches!(
                (&picker.page, step),
                (Page::List(_), "list")
                    | (Page::Source(_), "source")
                    | (Page::Preview(_), "summary")
            ))
        })?? {
            pause(cx, 150).await;
            return Ok(());
        }
        pause(cx, 50).await;
    }
    anyhow::bail!("Timeout · {step}")
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-summary").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    let task = view.update_in(cx, |w, win, cx| -> Result<_> {
        eprintln!(
            "ZED_THREAD_MENTION_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        w.compact_panel = false;
        w.present(Form::Prompt(false), win, cx);
        Ok(w.history_queue.run(w.agent_scope()?, cx, seed))
    })??;
    task.await?;
    CLEAR.set(None);
    key(view, "ctrl-;", cx).await?;
    tap_control(view, &CLEAR, cx).await?;
    tap(view, "@Fil", cx).await?;
    ready(view, "list", cx).await?;
    capture("mt", mode, id, "list", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let picker = w.mentions().context("picker")?;
        ensure!(matches!(&picker.page,Page::List(rows) if rows.len()==2));
        picker
            .field
            .update(cx, |e, cx| e.set_text("sqlite", win, cx));
        Ok(())
    })??;
    tap(view, "Chercher", cx).await?;
    ready(view, "list", cx).await?;
    tap(view, "first-mention", cx).await?;
    ready(view, "source", cx).await?;
    view.read_with(cx,|w,_|->Result<()>{
        ensure!(matches!(&w.mentions().context("source")?.page,Page::Source(s) if s.title=="Migration SQLite" && s.turns.len()==6));
        Ok(())
    })??;
    capture("mt", mode, id, "source", cx).await?;
    tap(view, "Résumer", cx).await?;
    ready(view, "summary", cx).await?;
    capture("mt", mode, id, "summary", cx).await?;
    tap(view, "Joindre", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let sources = w.active_sources(w.active);
        ensure!(
            sources.threads.len() == 1 && sources.files.is_empty() && w.mentions().is_none(),
            "attachment"
        );
        ensure!(w.resolve_sources(w.active, true, &sources, cx).is_err());
        Ok(())
    })??;
    capture("mt", mode, id, "attached", cx).await?;
    tap(view, "@Fil", cx).await?;
    ready(view, "list", cx).await?;
    tap(view, "Archives", cx).await?;
    ready(view, "list", cx).await?;
    capture("mt", mode, id, "archive", cx).await?;
    tap(view, "first-mention", cx).await?;
    ready(view, "source", cx).await?;
    tap(view, "Résumer", cx).await?;
    ready(view, "summary", cx).await?;
    tap(view, "Joindre", cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.input
            .update(cx, |e, cx| e.set_text("Compare ces choix.", win, cx));
        w.keep_draft(win, cx);
        w.present(Form::Prompt(false), win, cx);
        ensure!(w.active_sources(w.active).threads.len() == 2, "draft");
        Ok(())
    })??;
    send(view, "Compare ces choix.", cx).await?;
    view.update_in(cx, |w, win, cx| w.present(Form::Prompt(false), win, cx))?;
    CLEAR.set(None);
    key(view, "ctrl-;", cx).await?;
    tap_control(view, &CLEAR, cx).await?;
    tap(view, "@Fil", cx).await?;
    ready(view, "list", cx).await?;
    tap(view, "Archives", cx).await?;
    ready(view, "list", cx).await?;
    tap(view, "first-mention", cx).await?;
    ready(view, "source", cx).await?;
    tap(view, "Résumer", cx).await?;
    ready(view, "summary", cx).await?;
    tap(view, "Joindre", cx).await?;
    tap(view, "remove-mention", cx).await?;
    key(view, "escape", cx).await?;
    send(view, "Sans pièce jointe.", cx).await?;
    eprintln!(
        "ZED_THREAD_MENTION_UI_OK {mode} · touch · search · archives · preview · draft · detach · edit guard"
    );
    Ok(())
}
