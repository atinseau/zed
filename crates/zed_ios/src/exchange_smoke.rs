use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

thread_local! {
    static IMPORT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(in crate::ios) fn locate(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| IMPORT.set(b.first().map(|b| b.center())))
}

async fn settle(view: &View, cx: &mut Cx) -> Result<()> {
    pause(cx, 160).await;
    wait_for_storage(view, cx).await?;
    pause(cx, 170).await;
    Ok(())
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let (mode, phase) = stage.split_once('-').context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    settle(view, cx).await?;
    if phase == "resume" {
        return resume(view, mode, id, cx).await;
    }
    let previous = view.update(cx, |_, cx| cx.read_from_clipboard())?;
    let result = transfer(view, mode, id, cx).await;
    view.update(cx, |_, cx| {
        cx.write_to_clipboard(previous.unwrap_or_else(|| ClipboardItem::new_string(String::new())))
    })?;
    result
}

async fn transfer(view: &View, mode: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let data = storage::data();
    let input = std::fs::read_to_string(data.join(format!("qa-tx-input-{id}.ok")))?;
    let original = view.update(cx, |w, cx| -> Result<_> {
        let scope = w.agent_scope()?;
        let tab = &mut w.tabs[w.active];
        tab.thread.namespace = Some(scope);
        tab.thread
            .record
            .push("main.py", "Fil initial".into(), "À conserver".into());
        let key = tab.thread.record.id.clone();
        let owner = tab.editor.entity_id();
        w.save_thread(owner, cx);
        Ok(key)
    })??;
    wait_thread(view, cx).await?;
    picker_keystroke(view, "cmd-alt-m", cx).await?;
    settle(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].thread.menu
            == Some(agent::ThreadMenu::Options))?,
        "menu"
    );
    capture("tx", mode, id, "options", cx).await?;
    picker_keystroke(view, "cmd-alt-m", cx).await?;
    settle(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].thread.menu
            != Some(agent::ThreadMenu::Options))?,
        "menu still open"
    );
    for expected in ["ask", "minimal", "write"] {
        picker_keystroke(view, "shift-tab", cx).await?;
        settle(view, cx).await?;
        wait_thread(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let tab = &w.tabs[w.active];
            ensure!(
                tab.thread.record.profile == expected && tab.thread.record.id == original,
                "mode {expected} · {}",
                tab.thread.record.profile
            );
            ensure!(
                w.profile_policy(true).is_ok() == (expected == "write"),
                "edit policy"
            );
            Ok(())
        })??;
    }
    view.update(cx, |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("not a thread".into()))
    })?;
    dispatch_editor_action(view, thread_history::LoadThreadFromClipboard, cx).await?;
    settle(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        ensure!(
            w.error && w.form.is_none() && w.tabs[w.active].thread.record.id == original,
            "invalid clipboard"
        );
        cx.write_to_clipboard(ClipboardItem::new_string(input));
        Ok(())
    })??;
    dispatch_editor_action(view, thread_history::LoadThreadFromClipboard, cx).await?;
    settle(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::ThreadImport(_))),
            "no preview · {}",
            w.notice
        );
        w.submit_return(win, cx);
        ensure!(matches!(w.form, Some(Form::ThreadImport(_))));
        let previous = w.settings.agent_model.replace("different-model".into());
        let stale = w.apply(win, cx);
        w.settings.agent_model = previous;
        ensure!(
            stale.is_err() && matches!(w.form, Some(Form::ThreadImport(_))),
            "scope guard"
        );
        w.dismiss(win, cx);
        ensure!(w.tabs[w.active].thread.record.id == original);
        w.tabs[w.active].thread.private = true;
        w.thread_command("thread-import", win, cx);
        w.tabs[w.active].thread.private = false;
        ensure!(
            w.error && !w.busy && w.form.is_none(),
            "private thread guard"
        );
        Ok(())
    })??;
    IMPORT.set(None);
    dispatch_editor_action(view, thread_history::LoadThreadFromClipboard, cx).await?;
    settle(view, cx).await?;
    capture("tx", mode, id, "preview", cx).await?;
    tap_control(view, &IMPORT, cx).await?;
    settle(view, cx).await?;
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.id != original && t.record.revision == 1 && t.record.turns.len() == 2,
            "import · {}",
            w.notice
        );
        ensure!(
            t.record.saved_tools.is_empty()
                && t.record.profile.is_empty()
                && t.record.review.is_empty()
                && !t.explore
                && t.pending.is_none()
        );
        Ok(())
    })??;
    capture("tx", mode, id, "imported", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.thread_command("thread-json", win, cx);
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .context("JSON")?;
        let json: serde_json::Value = serde_json::from_str(&text)?;
        ensure!(json["file"] == "main.py" && json["turns"][1][0] == "Et les tests ?");
        Ok(())
    })??;
    dispatch_editor_action(view, thread_history::CopyThreadToClipboard, cx).await?;
    settle(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        ensure!(!w.error, "copy · {}", w.notice);
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .context("export")?;
        storage::atomic(&data.join(format!("qa-tx-output-{id}.ok")), text.as_bytes())
    })??;
    Ok(())
}

async fn resume(view: &View, mode: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    view.update(cx, |w, cx| w.browse_threads(Default::default(), cx))?;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        let rows = &w.tabs[w.active]
            .thread
            .library
            .as_ref()
            .context("history")?
            .rows;
        ensure!(rows.len() == 2 && rows.iter().any(|r| r.title == "Fil initial"));
        let row = rows.iter().find(|r| r.count == 2).context("import")?;
        w.resume_thread(row.id.clone(), cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        ensure!(w.tabs[w.active].thread.record.turns.len() == 2);
        w.ask_agent("On continue ?".into(), false, cx)?;

        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(
            t.record.turns.len() == 3
                && t.record
                    .turns
                    .last()
                    .is_some_and(|(_, a)| a == "Suite validée."),
            "response · {}",
            t.error
        );
        Ok(())
    })??;
    capture("tx", mode, id, "resume", cx).await?;
    eprintln!(
        "ZED_EXCHANGE_UI_OK {mode} · cmd-alt-m · shift-tab · Write Ask Minimal Write · malformed · Return · cancel · scope · private · touch · JSON · restart"
    );
    Ok(())
}
