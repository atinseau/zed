use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

thread_local! {
    static HISTORY:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static CLEAR:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| {
        HISTORY.set(b.first().map(|b| b.center()));
        CLEAR.set(b.get(2).map(|b| b.center()));
    })
}
pub(super) async fn key(view: &View, key: &'static str, cx: &mut Cx) -> Result<()> {
    pause(cx, 160).await;
    picker_keystroke(view, key, cx).await?;
    pause(cx, 180).await;
    Ok(())
}
pub(super) async fn send(view: &View, prompt: &str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            !w.picking_context() && w.form.is_some(),
            "form · {}",
            w.notice
        );
        w.input
            .update(cx, |e, cx| e.set_text(prompt.to_owned(), win, cx));
        w.apply(win, cx)
    })??;
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.turns.last().is_some_and(|(q, _)| q == prompt),
            "{} {}",
            w.notice,
            t.error
        );
        Ok(())
    })??;
    Ok(())
}
pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-context").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.compact_panel = false;
        w.focus(win, cx);
        let target = &w.tabs[w.active].editor;
        let text = target.read(cx).text(cx);
        let quote = "salut('🦀')";
        let start = text[..text.find(quote).context("fixture")?]
            .encode_utf16()
            .count();
        target.update(cx, |e, cx| {
            e.set_selected_text_range(start..start + quote.encode_utf16().count(), win, cx)
        });
        Ok(())
    })??;
    key(view, "cmd->", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(w.picking_context(), "no picker · {}", w.notice);
        let src = w.active_sources(w.active);
        ensure!(w.resolve_sources(w.active, true, &src, cx).is_err());
        let (docs, _) = w.resolve_sources(w.active, false, &src, cx)?;
        ensure!(
            docs.len() == 1 && docs[0].text == "salut('🦀')",
            "selection"
        );
        Ok(())
    })??;
    pause(cx, 300).await;
    capture("ct", mode, id, "menu", cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.input
            .update(cx, |e, cx| e.set_text("Explique cet appel.", win, cx));
        w.keep_draft(win, cx);
        w.present(Form::Prompt(false), win, cx);
    })?;
    pause(cx, 450).await;
    capture("ct", mode, id, "selection", cx).await?;
    send(view, "Explique cet appel.", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_selected_text_range(0..0, win, cx));
        w.command(
            view::PanelAction::File("agent::AddSelectionToThread"),
            win,
            cx,
        );
    })?;
    key(view, "enter", cx).await?;
    send(view, "Et cette ligne ?", cx).await?;
    view.update_in(cx, |w, win, cx| w.present(Form::Prompt(false), win, cx))?;
    HISTORY.set(None);
    CLEAR.set(None);
    key(view, "ctrl-;", cx).await?;
    tap_control(view, &HISTORY, cx).await?;
    tap_control(view, &CLEAR, cx).await?;
    pause(cx, 280).await;
    capture("ct", mode, id, "empty", cx).await?;
    key(view, "escape", cx).await?;
    send(view, "Sans contexte.", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.command(
            view::PanelAction::File("agent::OpenAddContextMenu"),
            win,
            cx,
        );
        ensure!(w.picking_context(), "palette");
        let target = w.tabs[w.active].editor.clone();
        w.choose_source(target.entity_id().as_u64(), Some(true), cx);
        target.update(cx, |e, cx| e.set_text("autre contenu", win, cx));
        w.open_context(false, win, cx);
        w.input.update(cx, |e, cx| e.set_text("Bloqué", win, cx));
        let error = w.apply(win, cx).unwrap_err();
        ensure!(
            error.to_string().contains("Fichier modifié")
                && w.tabs[w.active].thread.pending.is_none(),
            "{error}"
        );
        w.open_context(false, win, cx);
        Ok(())
    })??;
    pause(cx, 340).await;
    capture("ct", mode, id, "stale", cx).await?;
    Ok(())
}
