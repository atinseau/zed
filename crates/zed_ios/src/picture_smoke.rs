use super::*;
use gpui::{AsyncWindowContext, WeakEntity, point};
use std::time::Duration;

async fn pause(cx: &mut AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

async fn frame(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
    run: impl FnOnce(&mut Window, &mut App) + 'static,
) -> Result<()> {
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            run(window, cx);
            let _ = tx.send(());
        });
        cx.notify();
    })?;
    rx.await?;
    pause(cx, 120).await;
    Ok(())
}

async fn press(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
    index: usize,
) -> Result<()> {
    let at = IMAGE_BAR
        .with(|v| v.borrow().get(index).copied())
        .context("image toolbar")?;
    frame(view, cx, move |win, cx| tap(at, win, cx)).await
}

async fn capture(
    mode: &str,
    id: uuid::Uuid,
    name: &str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    if mode == "local" {
        storage::atomic(
            &storage::data().join(format!("qa-img-{name}-{id}.ok")),
            b"ready",
        )?;
        pause(cx, 1350).await;
    }
    Ok(())
}

pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    use view::picture::{Controls::*, layout};
    for (width, height, left, right, top, mode, canvas) in [
        (390., 844., 0., 0., 54., Bottom, (390., 694.)),
        (844., 390., 54., 54., 0., Inline, (736., 342.)),
        (660., 880., 0., 84., 0., Rail, (576., 832.)),
        (660., 880., 84., 0., 0., Rail, (576., 832.)),
        (880., 660., 0., 0., 84., Top, (880., 528.)),
    ] {
        let (placement, bounds) = layout(
            gpui::size(px(width), px(height)),
            gpui::Edges {
                left: px(left),
                right: px(right),
                top: px(top),
                bottom: px(0.),
            },
        );
        ensure!(
            placement == mode && bounds.size == gpui::size(px(canvas.0), px(canvas.1)),
            "placement {placement:?} {bounds:?}"
        );
    }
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
    view.update_in(cx, |w, window, cx| {
        w.choose("duo.txt".into(), false, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        let editor = w.tabs.first().context("Text")?.editor.clone();
        w.sidebar = false;
        w.compact_panel = false;
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(Some(0..0), "Brouillon 🦀 ", window, cx)
        });
        Ok((editor, EditorCommands::for_window(window).context("UIKit")?))
    })??;
    pause(cx, 140).await;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.tabs[0].dirty, "draft");
        w.choose("Écran.PNG".into(), false, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    pause(cx, 400).await;
    let (fit, center) = view.read_with(cx, |w, _| -> Result<_> {
        let image = w
            .picture
            .as_ref()
            .with_context(|| format!("Open: {}", w.notice))?;
        let bounds = image.bounds.context("Layout")?;
        let actual = IMAGE_VIEWPORT.get().context("No image layer")?;
        ensure!(
            (actual.origin.x - bounds.origin.x).abs() < px(1.)
                && (actual.origin.y - bounds.origin.y).abs() < px(1.)
                && (actual.size.width - bounds.size.width).abs() < px(1.)
                && (actual.size.height - bounds.size.height).abs() < px(1.),
            "viewport {bounds:?} vs {actual:?}"
        );
        let fit = image_viewer::viewport::fit(bounds, image.dimensions);
        ensure!(
            image.path == "Écran.PNG"
                && image.dimensions == (3456, 2168)
                && image.data.frame_count() == 1
                && fit > 0.
                && fit < 1.
                && image.zoom == fit
                && image.fitting,
            "initial fit {fit} {:?}",
            image.bounds
        );
        Ok((fit, bounds.center()))
    })??;
    commands.check_enabled(false)?;
    capture(mode, id, "fit", cx).await?;
    let check = |w: &Workspace, z: f32| -> Result<()> {
        let p = w.picture.as_ref().context("viewer closed")?;
        ensure!(
            (p.zoom - z).abs() < 0.0001,
            "expected zoom {z}, actual {}",
            p.zoom
        );
        Ok(())
    };
    for (key, zoom) in [
        ("cmd-=", fit * 1.1),
        ("cmd--", fit),
        ("cmd-1", 1.),
        ("cmd-shift-0", fit),
        ("cmd-0", 1.),
    ] {
        picker_keystroke(view, key, cx).await?;
        pause(cx, 80).await;
        view.read_with(cx, |w, _| check(w, zoom))??;
    }
    for (index, zoom) in [(2, 1.1), (0, 1.), (4, fit), (1, 1.)] {
        press(view, cx, index).await?;
        view.read_with(cx, |w, _| check(w, zoom))??;
    }
    let x = f32::from(center.x) + 50.;
    let y = f32::from(center.y);
    ensure!(
        commands.simulate_pinch(1.5, x.into(), y.into()),
        "UIKit pinch callback"
    );
    view.read_with(cx, |w, _| -> Result<()> {
        check(w, 1.5)?;
        ensure!(
            (f32::from(w.picture.as_ref().unwrap().pan.x) + 25.).abs() < 0.01,
            "anchor"
        );
        Ok(())
    })??;
    frame(view, cx, move |window, cx| {
        use gpui::TouchPhase::*;
        for (phase, x) in [(Started, 0.), (Moved, 20.), (Moved, 60.), (Ended, 60.)] {
            window.dispatch_event(
                gpui::PlatformInput::Touch(gpui::TouchEvent {
                    id: gpui::TouchId(3),
                    phase,
                    position: center + point(px(x), px(0.)),
                    predicted_position: None,
                    force: None,
                }),
                cx,
            );
        }
    })
    .await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let p = w.picture.as_ref().context("pan")?;
        ensure!((f32::from(p.pan.x) + 25.).abs() > 1., "pan {:?}", p.pan);
        Ok(())
    })??;
    picker_keystroke(view, "cmd-1", cx).await?;
    pause(cx, 120).await;
    view.read_with(cx, |w, _| -> Result<()> {
        check(w, 1.)?;
        ensure!(
            w.picture.as_ref().unwrap().pan == Default::default(),
            "center"
        );
        Ok(())
    })??;
    capture(mode, id, "actual", cx).await?;
    picker_keystroke(view, "escape", cx).await?;
    pause(cx, 150).await;
    ensure!(
        !commands.simulate_pinch(1.5, x.into(), y.into()),
        "pinch still active"
    );
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.picture.is_none() && editor.focus_handle(cx).is_focused(window),
            "restore focus"
        );
        w.open_finder(&Default::default(), window, cx);
        w.input.update(cx, |e, cx| e.set_text("Écran", window, cx));
        Ok(())
    })??;
    for _ in 0..200 {
        if view.read_with(cx, |w, _| w.finder.rows.iter().any(|r| r == "Écran.PNG"))? {
            break;
        }
        pause(cx, 25).await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let i = w
            .finder
            .rows
            .iter()
            .position(|p| p == "Écran.PNG")
            .with_context(|| format!("Finder {:?} {}", w.finder.rows, w.finder.message))?;
        w.pick_path(w.finder.revision, i, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    pause(cx, 250).await;
    ensure!(
        view.read_with(cx, |w, _| w.picture.is_some())?,
        "Finder open"
    );
    picker_keystroke(view, "cmd-w", cx).await?;
    pause(cx, 100).await;
    for path in ["broken.png", "large.png"] {
        view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, cx| -> Result<()> {
            ensure!(
                w.picture.is_none() && w.error && !w.notice.is_empty(),
                "reject {path}: {}",
                w.notice
            );
            ensure!(
                w.tabs.len() == 1
                    && w.tabs[0].dirty
                    && w.tabs[0].editor == editor
                    && editor.read(cx).text(cx) == "Brouillon 🦀 local\n",
                "draft preserved"
            );
            Ok(())
        })??;
    }
    Ok(())
}
