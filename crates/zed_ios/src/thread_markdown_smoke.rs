use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

thread_local! {
    static EXPORT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(move |b, _, _| EXPORT.set(b.first().map(|b| b.center())))
}

pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    tool_card_smoke::open(view, mode, cx).await?;
    tool_card_smoke::seed(view, cx).await?;
    EXPORT.set(None);
    let original_paths = view.read_with(cx, |w, _| w.session_paths())?;
    ensure!(original_paths.iter().any(|p| p == "main.py"));
    let (source, turns) = view.update_in(cx, |w, win, cx| {
        let tab = &mut w.tabs[w.active];
        tab.thread.output = None;
        tab.thread.menu = Some(agent::ThreadMenu::Options);
        win.dismiss_virtual_keyboard();
        cx.notify();
        (tab.editor.clone(), tab.thread.record.turns.clone())
    })?;
    pause(cx, 450).await;
    capture("om", mode, id, "menu", cx).await?;
    tap_control(view, &EXPORT, cx).await?;
    pause(cx, 450).await;
    let editor = view.update_in(cx, |w, win, cx| -> Result<_> {
        let t = &w.tabs[w.active];
        ensure!(
            t.editor != source
                && t.draft_title.is_some()
                && t.dirty
                && t.thread.private
                && languages::markdown(&t.path),
            "draft not active"
        );
        ensure!(
            t.tab_title() == turns[0].0 && t.language_name().as_ref() == "Markdown",
            "title or language"
        );
        ensure!(
            w.session_paths() == original_paths
                && !w.entries.iter().any(|e| e.name == "conversation.md"),
            "draft persisted"
        );
        let text = t.editor.read(cx).text(cx);
        ensure!(text.starts_with("## User\n\nQuel est le rôle du projet ?\n\n## Assistant\n\n"));
        ensure!(
            text.contains("nébuleuse")
                && text.contains("solstice21")
                && !text.contains("modifié = 2")
                && !text.contains("invisible17")
        );
        ensure!(
            text.matches("**Tool Call:").count() == 3
                && text.matches("Status: Rejected").count() == 1
                && text.ends_with("Contrôle 15 terminé.\n\n")
        );
        let editor = t.editor.clone();
        editor.update(cx, |e, cx| e.set_selected_text_range(0..0, win, cx));
        win.dismiss_virtual_keyboard();
        Ok(editor)
    })??;
    pause(cx, 300).await;
    capture("om", mode, id, "draft", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(None, "# Revue locale\n\n", win, cx)
        });
        w.save(win, cx);
        ensure!(
            matches!(w.form, Some(Form::Draft(..)))
                && w.input.read(cx).text(cx) == "conversation.md"
        );
        w.input
            .update(cx, |e, cx| e.set_text("collision.md", win, cx));
        w.apply(win, cx)
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.error && w.tabs[w.active].editor == editor && w.tabs[w.active].dirty,
            "collision"
        );
        w.present(Form::Copy, win, cx);
        w.input
            .update(cx, |e, cx| e.set_text("../private.md", win, cx));
        ensure!(w.apply(win, cx).is_err());
        w.dismiss(win, cx);
        w.save_all(win, cx);
        ensure!(matches!(w.form, Some(Form::Draft(_, AfterDraft::SaveAll))));
        let destination = w.copy_destination();
        ensure!(
            destination.contains(w.project.as_ref().unwrap().name())
                && destination.starts_with(if mode == "local" { "iPhone" } else { "SSH" })
        );
        Ok(())
    })??;
    pause(cx, 450).await;
    capture("om", mode, id, "save", cx).await?;
    view.update_in(cx, |w, win, cx| w.apply(win, cx))??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.editor == editor
                && tab.path == "conversation.md"
                && tab.draft_title.is_none()
                && !tab.dirty
                && !w.error,
            "first save: {}",
            w.notice
        );
        ensure!(
            tab.base.starts_with("# Revue locale\n\n## User")
                && w.session_paths().contains(&tab.path)
        );
        editor.update(cx, |e, cx| {
            e.set_selected_text_range(0..0, win, cx);
            e.replace_text_in_range(None, "<!-- deuxième sauvegarde -->\n", win, cx);
        });
        w.save(win, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            !w.error && !w.tabs[w.active].dirty,
            "second save: {}",
            w.notice
        );
        w.open_markdown(view::preview::Mode::Single, "", win, cx);
        win.dismiss_virtual_keyboard();
        Ok(())
    })??;
    pause(cx, 600).await;
    ensure!(
        view.read_with(cx, |w, _| w
            .preview
            .single_focus(&w.tabs[w.active])
            .is_some())?,
        "preview not mounted"
    );
    capture("om", mode, id, "preview", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let i = w
            .tabs
            .iter()
            .position(|t| t.editor == source)
            .context("source")?;
        ensure!(w.tabs[i].thread.record.turns == turns && !w.tabs[i].dirty);
        w.activate(i, win, cx);
        w.present(Form::ActionFilter, win, cx);
        w.input.update(cx, |e, cx| {
            e.set_text("agent::OpenActiveThreadAsMarkdown", win, cx)
        });
        let action = w
            .action_rows(cx)
            .into_iter()
            .find(|(_, a)| matches!(a, view::PanelAction::File("thread-markdown")))
            .context("palette")?
            .1;
        w.command(action, win, cx);
        ensure!(
            w.tabs[w.active].draft_title.is_some()
                && !w.tabs[w.active]
                    .editor
                    .read(cx)
                    .text(cx)
                    .contains("Revue locale"),
            "new snapshot"
        );
        w.close(w.active, win, cx);
        ensure!(matches!(w.form, Some(Form::Close(..))));
        w.save_and_close(win, cx);
        ensure!(matches!(w.form, Some(Form::Draft(_, AfterDraft::Close(_)))));
        w.dismiss(win, cx);
        w.close(w.active, win, cx);
        w.discard(win, cx);
        ensure!(w.tabs.len() == original_paths.len() + 1);
        w.activate(i, win, cx);
        w.show_review(win, cx);
        w.ask_agent("Résume en une phrase.".into(), false, cx)?;
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    dispatch_editor_action(view, thread_history::OpenActiveThreadAsMarkdown, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let t = &w.tabs[w.active];
        ensure!(
            t.draft_title.is_some()
                && t.editor
                    .read(cx)
                    .text(cx)
                    .contains("Vérification terminée.")
        );
        let draft = t.editor.clone();
        w.close(w.active, win, cx);
        w.save_and_close(win, cx);
        w.input
            .update(cx, |field, cx| field.set_text("suite.md", win, cx));
        w.apply(win, cx)?;
        // A new keystroke before the storage response must keep the tab open.
        draft.update(cx, |e, cx| {
            e.set_selected_text_range(0..0, win, cx);
            e.replace_text_in_range(None, "# Suite\n", win, cx);
        });
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let t = &w.tabs[w.active];
        ensure!(
            t.path == "suite.md"
                && t.dirty
                && !t.base.contains("# Suite")
                && t.editor.read(cx).text(cx).starts_with("# Suite"),
            "draft lost during save"
        );
        w.close(w.active, win, cx);
        w.save_and_close(win, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            !w.tabs.iter().any(|t| t.path == "suite.md")
                && w.tabs.len() == original_paths.len() + 1,
            "close after save"
        );
        Ok(())
    })??;
    Ok(())
}
