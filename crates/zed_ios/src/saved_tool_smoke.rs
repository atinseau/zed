thread_local! {
    static TARGET:std::cell::Cell<Option<(uuid::Uuid,&'static str)>>=const{std::cell::Cell::new(None)};
    static BUTTON:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(id: uuid::Uuid, glyph: &'static str, row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(move |bounds, _, _| {
        if TARGET.get() == Some((id, glyph)) {
            BUTTON.set(bounds.first().map(|b| b.center()));
        }
    })
}

use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use crate::thread_store::{Filter, Store};
use gpui::{AsyncWindowContext, WeakEntity};
use uuid::Uuid;

async fn tap(
    view: &WeakEntity<Workspace>,
    id: Uuid,
    glyph: &'static str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    TARGET.set(Some((id, glyph)));
    BUTTON.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, &BUTTON, cx)
        .await
        .with_context(|| format!("tool {glyph}"))?;
    pause(cx, 220).await;
    wait_thread(view, cx).await?;
    Ok(())
}

pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    stage: &str,
    id: Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let (mode, phase) = stage.split_once('-').context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    macro_rules! key {
        ($k:expr) => {{
            picker_keystroke(view, $k, cx).await?;
            pause(cx, 220).await;
        }};
    }
    if phase == "seed" {
        let card = tool_card_smoke::seed(view, cx).await?;
        pause(cx, 250).await;
        key!("escape");
        key!("home");
        key!("shift-pagedown");
        tool_card_smoke::toggle(view, card, cx).await?;
        capture("ph", mode, id, "keep", cx).await?;
        tap(view, card, "pin", cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let t = &w.tabs[w.active].thread;
            ensure!(
                t.record.saved_tools.len() == 1 && t.record.saved_tools[0].id == card,
                "not pinned"
            );
            ensure!(!t.record.export_json()?.contains("nébuleuse"));
            Ok(())
        })??;
        capture("ph", mode, id, "kept", cx).await?;
        key!("escape");
        view.update(cx, |w, cx| {
            w.ask_agent("Résume en une phrase.".into(), false, cx)
        })??;
        wait_thread(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let t = &w.tabs[w.active].thread;
            ensure!(
                t.record.turns.len() == 3
                    && t.activity.is_empty()
                    && t.record.saved_tools.len() == 1
                    && !t.record.saved_tools[0].open
            );
            Ok(())
        })??;
        return Ok(());
    }

    view.update_in(cx, |w, win, cx| w.thread_command("thread-history", win, cx))?;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        let library = t.library.as_ref().context("missing library")?;
        ensure!(library.rows.len() == 1, "unexpected thread count");
        let owner = library.rows[0].id.clone();
        w.resume_thread(owner, cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    let card = view.update_in(cx, |w, win, cx| -> Result<Option<Uuid>> {
        let t = &w.tabs[w.active].thread;
        ensure!(t.activity.is_empty() && !t.explore && t.record.turns.len() == 3);
        ensure!(!t.record.export_json()?.contains("nébuleuse"));
        let db = Store::open(&thread_history::database(), w.agent_scope()?)?;
        ensure!(
            db.list(&Filter {
                query: "nébuleuse".into(),
                ..Default::default()
            })?
            .is_empty()
        );
        if phase == "cleared" {
            ensure!(t.record.saved_tools.is_empty());
            w.output_command("agent::ToggleSearch", win, cx);
            return Ok(None);
        }
        let [a] = t.record.saved_tools.as_slice() else {
            anyhow::bail!("wrong retained count")
        };
        ensure!(
            a.turn == 1
                && a.slot == 0
                && !a.open
                && a.shared.as_deref().is_some_and(|s| s.contains("nébuleuse"))
        );
        let card = a.id;
        w.output_command("results", win, cx);
        Ok(Some(card))
    })??;
    pause(cx, 300).await;
    if let Some(card) = card {
        tool_card_smoke::toggle(view, card, cx).await?;
        key!("cmd-f");
    }
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let o = w.tabs[w.active].thread.output.as_ref().context("reader")?;
        o.field.update(cx, |f, cx| f.set_text("nébuleuse", win, cx));
        Ok(())
    })??;
    pause(cx, 350).await;
    view.read_with(cx, |w, _| -> Result<()> {
        let o = w.tabs[w.active].thread.output.as_ref().context("reader")?;
        ensure!(
            o.position() == if card.is_some() { (1, 1) } else { (0, 0) },
            "restored results {:?}",
            o.position()
        );
        Ok(())
    })??;
    let Some(card) = card else {
        capture("ph", mode, id, "cleared", cx).await?;
        return Ok(());
    };
    capture("ph", mode, id, "restored", cx).await?;
    key!("escape");
    tap(view, card, "unpin", cx).await?;
    capture("ph", mode, id, "confirm", cx).await?;
    tap(view, card, "close", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(w.tabs[w.active].thread.record.saved_tools.len() == 1);
        Ok(())
    })??;
    // A changed project/model must not remove another scope's copy.
    tap(view, card, "unpin", cx).await?;
    let previous = view.update(cx, |w, cx| {
        let old = w.settings.agent_model.replace("unrelated-model".into());
        cx.notify();
        old
    })?;
    tap(view, card, "trash", cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        w.settings.agent_model = previous;
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.saved_tools.len() == 1
                && t.output.as_ref().is_some_and(|o| o.save_error.is_some())
        );
        let db = Store::open(&thread_history::database(), w.agent_scope()?)?;
        ensure!(db.get(&t.record.id)?.saved_tools.len() == 1);
        cx.notify();
        Ok(())
    })??;
    tap(view, card, "unpin", cx).await?;
    tap(view, card, "trash", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.saved_tools.is_empty()
                && t.record.turns.len() == 3
                && t.output.as_ref().is_some_and(|o| o.list.item_count() == 6),
            "removal"
        );
        Ok(())
    })??;
    Ok(())
}
