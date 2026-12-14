use super::semantic_smoke::{capture, open, pause, press};
use super::*;
use editor::actions as action;
use gpui::{AsyncWindowContext, WeakEntity};

thread_local! {
    static ALL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const {std::cell::Cell::new(None)};
}

// The provider can finish before the next layout. Record the last action before
// the close button is appended, regardless of optional cycling controls.
pub(in crate::ios) fn mark_accept(strip: gpui::Div) -> gpui::Div {
    strip.on_children_prepainted(|children, _, _| {
        ALL.set(children.iter().rev().nth(1).map(|child| child.center()));
    })
}

fn end(e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let n = e.text(cx).encode_utf16().count();
    e.set_selected_text_range(n..n, window, cx);
}
async fn dispatch(
    view: &WeakEntity<Workspace>,
    action: impl gpui::Action,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(action), cx)
    })?;
    pause(cx, 160).await;
    Ok(())
}
async fn key(
    view: &WeakEntity<Workspace>,
    name: &'static str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    picker_keystroke(view, name, cx).await?;
    pause(cx, 160).await;
    Ok(())
}
async fn touch(view: &WeakEntity<Workspace>, x: f32, cx: &mut AsyncWindowContext) -> Result<()> {
    let bottom = view.update_in(cx, |_, window, _| {
        f32::from(
            window.viewport_size().height
                - window
                    .insets()
                    .safe_area
                    .bottom
                    .max(view::keyboard_area(window)),
        )
    })?;
    press(view, x, bottom - 20., cx).await
}
pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |w, window, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("Manual")?
            };
            w.open_project(Project::Server(remote), window, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    let (editor, keys) = open(view, "repeat.txt", end, cx).await?;
    let text = |cx: &AsyncWindowContext| editor.read_with(cx, |e, cx| e.text(cx));
    let visible =
        |cx: &AsyncWindowContext| editor.read_with(cx, |e, _| e.has_active_edit_prediction());
    let state = |cx: &AsyncWindowContext| {
        view.read_with(cx, |w, cx| {
            let t = &w.tabs[w.active];
            let p = t.predictions.as_ref().map(|p| p.provider.read(cx));
            (
                w.notice.clone(),
                p.map(|p| (p.count(), p.automatic, p.status, p.pending.is_some())),
                t.editor.read(cx).edit_predictions_enabled(),
            )
        })
        .unwrap()
    };
    let original = text(cx);
    ensure!(!visible(cx) && state(cx).1.is_none());
    key(view, "alt-tab", cx).await?;
    ensure!(
        visible(cx) && state(cx).1.is_some_and(|p| p.0 == 2) && original == text(cx),
        "first {:?}",
        state(cx)
    );
    capture("pred", mode, id, "ghost", cx).await?;
    touch(view, 86., cx).await?;
    key(view, "tab", cx).await?;
    ensure!(
        text(cx) == format!("{original}eady:\n    save()"),
        "next {:?} {:?}",
        text(cx),
        state(cx)
    );
    keys.send(Command::Undo)?;
    pause(cx, 180).await;
    ensure!(text(cx) == original, "undo {:?}", text(cx));
    dispatch(view, action::ShowEditPrediction, cx).await?;
    key(view, "escape", cx).await?;
    ensure!(!visible(cx) && text(cx) == original, "escape");
    key(view, "alt-tab", cx).await?;
    key(view, "alt-tab", cx).await?;
    key(view, "alt-shift-tab", cx).await?;
    if mode == "local" {
        touch(view, 151., cx).await?
    } else {
        key(view, "ctrl-cmd-right", cx).await?
    }
    ensure!(
        text(cx) == format!("{original}unning") && visible(cx),
        "word {:?} {:?}",
        text(cx),
        state(cx)
    );
    if mode == "local" {
        touch(view, 153., cx).await?
    } else {
        key(view, "ctrl-cmd-down", cx).await?
    }
    ensure!(
        text(cx) == format!("{original}unning:\n") && visible(cx),
        "line {:?} {:?}",
        text(cx),
        state(cx)
    );
    dispatch(view, action::AcceptEditPrediction, cx).await?;
    ensure!(
        text(cx) == format!("{original}unning:\n    stop()") && !visible(cx),
        "accept tail {:?} {:?}",
        text(cx),
        state(cx)
    );
    key(view, "ctrl-cmd-e", cx).await?;
    keys.insert_text("\nif ")?;
    keys.insert_text("r")?;
    pause(cx, 90).await;
    let initial = state(cx);
    pause(cx, 510).await;
    ensure!(
        visible(cx),
        "auto {initial:?} {:?} {:?}",
        text(cx),
        state(cx)
    );
    let old = text(cx);
    touch(view, 360., cx).await?;
    pause(cx, 180).await;
    ensure!(!visible(cx) && old == text(cx), "dismiss {:?}", state(cx));
    dispatch(view, action::ToggleEditPrediction, cx).await?;
    view.update_in(cx, |_, window, _| window.request_virtual_keyboard())?;
    wait_responder(&keys, editor.entity_id(), true, cx).await?;
    keys.insert_text("u")?;
    pause(cx, 450).await;
    ensure!(
        state(cx).1.is_none() && !visible(cx),
        "disable {:?}",
        state(cx)
    );
    let (other, _) = open(view, "model.py", end, cx).await?;
    let start = other.read_with(cx, |e, cx| e.text(cx));
    let pending = view.update_in(cx, |w, window, cx| {
        w.predict("predict-model", window, cx);
        let pending = w.tabs[w.active]
            .predictions
            .as_ref()
            .is_some_and(|p| p.provider.read(cx).pending.is_some());
        let i = w.tabs.iter().position(|t| t.editor == editor).unwrap();
        w.activate(i, window, cx);
        pending
    })?;
    ensure!(pending, "request missing");
    pause(cx, 600).await;
    ensure!(
        !visible(cx)
            && other.read_with(cx, |e, cx| !e.has_active_edit_prediction()
                && e.text(cx) == start),
        "switched"
    );
    view.update_in(cx, |w, window, cx| {
        let i = w.tabs.iter().position(|t| t.editor == other).unwrap();
        w.activate(i, window, cx);
        window.focus(&other.focus_handle(cx), cx);
    })?;
    pause(cx, 250).await;
    ensure!(
        !other.read_with(cx, |e, _| e.has_active_edit_prediction()),
        "late {:?}",
        state(cx)
    );
    ALL.set(None);
    view.update_in(cx, |w, window, cx| w.predict("predict-model", window, cx))?;
    for _ in 0..100 {
        pause(cx, 100).await;
        if other.read_with(cx, |e, _| e.has_active_edit_prediction()) {
            break;
        }
    }
    ensure!(
        other.read_with(cx, |e, cx| e.has_active_edit_prediction()
            && e.text(cx) == start),
        "Qwen {:?}",
        state(cx)
    );
    capture("pred", mode, id, "model", cx).await?;
    for _ in 0..80 {
        if ALL.get().is_some() {
            break;
        }
        pause(cx, 25).await;
    }
    let target = ALL.take().context("Qwen · bouton Tout absent")?;
    press(view, target.x.into(), target.y.into(), cx).await?;
    let result = other.read_with(cx, |e, cx| e.text(cx));
    ensure!(result == format!("{start}a + b"), "model {result:?}");
    keys.send(Command::Undo)?;
    pause(cx, 180).await;
    ensure!(
        other.read_with(cx, |e, cx| e.text(cx) == start),
        "undo model"
    );
    let (private, _) = open(view, "credentials.json", end, cx).await?;
    dispatch(view, action::ShowEditPrediction, cx).await?;
    ensure!(
        state(cx).1.is_none()
            && !private.read_with(cx, |e, _| e.has_active_edit_prediction())
            && state(cx).0.contains("exclues"),
        "excluded {:?}",
        state(cx)
    );
    Ok(())
}
