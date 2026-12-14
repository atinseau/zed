use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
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

async fn capture(
    mode: &str,
    id: uuid::Uuid,
    name: &str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    if mode == "local" {
        storage::atomic(
            &storage::data().join(format!("qa-data-{name}-{id}.ok")),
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
    open(view, "activité.svg", cx).await?;
    key(view, "cmd-shift-v", cx).await?;
    let first = svg(view, Mode::Single, cx).await?;
    capture(mode, id, "svg", cx).await?;
    key(view, "cmd-shift-v", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.current_embedded().is_none()
            && w.tabs[w.active].path == "activité.svg")?,
        "return to SVG"
    );
    picker_keystroke(view, "cmd-k", cx).await?;
    key(view, "v", cx).await?;
    svg(view, Mode::Side, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let editor = w.tabs[w.active].editor.clone();
        window.focus(&editor.focus_handle(cx), cx);
        let start = editor.read(cx).text(cx).find("#151c2c").context("fill")?;
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(Some(start..start + 7), "#154c41", window, cx)
        });
        Ok(())
    })??;
    pause(cx, 600).await;
    ensure!(first != svg(view, Mode::Side, cx).await?, "live SVG");
    view.update_in(cx, |w, window, cx| {
        w.tabs[w.active]
            .editor
            .clone()
            .update(cx, |e, cx| e.undo(&Undo, window, cx));
        window.dispatch_action(Box::new(svg_preview::OpenFollowingPreview), cx);
    })?;
    pause(cx, 300).await;
    svg(view, Mode::Follow, cx).await?;
    open(view, "suite.SVG", cx).await?;
    ensure!(svg(view, Mode::Follow, cx).await? != first, "follow SVG");
    open(view, "externe.svg", cx).await?;
    pause(cx, 300).await;
    ensure!(view.read_with(cx,|w,cx| matches!(w.current_embedded().map(|v|&v.content),Some(Content::Svg(s)) if matches!(s.read(cx).rendered(),Some(Err(e)) if e.contains("autonome"))))?,"external image");
    open(view, "mesures.csv", cx).await?;
    key(view, "cmd-shift-v", cx).await?;
    grid(view, Mode::Single, Some((30, 4)), cx).await?;
    frame(view, cx, |window, cx| {
        tap(gpui::point(px(95.), px(179.)), window, cx)
    })
    .await?;
    let tapped = view.read_with(cx, |w, cx| w.current_embedded()?.selection(cx))?;
    ensure!(tapped.as_deref() == Some("Lyon"), "touch {tapped:?}");
    key(view, "escape", cx).await?;
    key(view, "right", cx).await?;
    key(view, "shift-right", cx).await?;
    key(view, "shift-down", cx).await?;
    let selection = view.read_with(cx, |w, cx| w.current_embedded()?.selection(cx))?;
    ensure!(
        selection.as_deref() == Some("Lyon\t23\nParis\t17"),
        "grid selection {selection:?}"
    );
    capture(mode, id, "grid", cx).await?;
    key(view, "escape", cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w
            .current_embedded()
            .is_some_and(|v| v.selection(cx).is_none()))?,
        "clear"
    );
    key(view, "cmd-shift-v", cx).await?;
    picker_keystroke(view, "cmd-k", cx).await?;
    key(view, "v", cx).await?;
    grid(view, Mode::Side, Some((30, 4)), cx).await?;
    view.update_in(cx, |w, window, cx| {
        let editor = w.tabs[w.active].editor.clone();
        window.focus(&editor.focus_handle(cx), cx);
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(Some(19..19), "Tours,15,6,Centre\n", window, cx)
        });
    })?;
    pause(cx, 600).await;
    grid(view, Mode::Side, Some((31, 4)), cx).await?;
    view.update_in(cx, |w, window, cx| {
        w.tabs[w.active]
            .editor
            .clone()
            .update(cx, |e, cx| e.undo(&Undo, window, cx));
    })?;
    pause(cx, 600).await;
    grid(view, Mode::Side, Some((30, 4)), cx).await?;
    for (name, shape) in [
        ("deux.tsv", Some((1, 2))),
        ("trois.ssv", Some((1, 2))),
        ("quatre.psv", Some((1, 2))),
        ("cinq.jsonl", Some((2, 3))),
        ("six.ndjson", Some((2, 3))),
        ("erreur.jsonl", None),
    ] {
        open(view, name, cx).await?;
        key(view, "cmd-shift-v", cx).await?;
        grid(view, Mode::Single, shape, cx)
            .await
            .with_context(|| name)?;
        key(view, "cmd-shift-v", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.current_embedded().is_none()
                && w.tabs[w.active].path == name)?,
            "return {name}"
        );
    }
    Ok(())
}
use view::preview::{Mode, embedded::Content};

async fn open(view: &WeakEntity<Workspace>, name: &str, cx: &mut AsyncWindowContext) -> Result<()> {
    view.update_in(cx, |w, window, cx| {
        w.sidebar = false;
        w.compact_panel = false;
        w.choose(name.into(), false, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("open")?;
        ensure!(tab.path == name, "file {name} got {}", tab.path);
        window.focus(&tab.editor.focus_handle(cx), cx);
        cx.notify();
        Ok(())
    })??;
    pause(cx, 140).await;
    Ok(())
}

async fn key(
    view: &WeakEntity<Workspace>,
    key: &'static str,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    picker_keystroke(view, key, cx).await?;
    pause(cx, 100).await;
    Ok(())
}

pub(super) async fn svg(
    view: &WeakEntity<Workspace>,
    mode: Mode,
    cx: &mut AsyncWindowContext,
) -> Result<Vec<u8>> {
    for _ in 0..50 {
        if let Some(data) = view.read_with(cx, |w, cx| -> Result<_> {
            let v = w.current_embedded().with_context(|| {
                format!(
                    "preview SVG {mode:?} {} {:?}",
                    w.tabs[w.active].path,
                    w.preview.embedded.as_ref().map(|p| p.mode)
                )
            })?;
            ensure!(v.mode == mode, "mode {:?} vs {mode:?}", v.mode);
            let Content::Svg(s) = &v.content else {
                anyhow::bail!("expected SVG")
            };
            Ok(match s.read(cx).rendered() {
                Some(Ok(img)) => Some(img.as_bytes(0).context("pixels")?.to_vec()),
                Some(Err(e)) => anyhow::bail!("{e}"),
                None => None,
            })
        })?? {
            return Ok(data);
        }
        pause(cx, 60).await;
    }
    anyhow::bail!("SVG timeout")
}
async fn grid(
    view: &WeakEntity<Workspace>,
    mode: Mode,
    expected: Option<(usize, usize)>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    for _ in 0..50 {
        if view.read_with(cx, |w, cx| -> Result<bool> {
            let v = w.current_embedded().context("preview grid")?;
            ensure!(v.mode == mode, "mode {:?}", v.mode);
            let Content::Grid(g) = &v.content else {
                anyhow::bail!("expected grid")
            };
            let pane = g.read(cx);
            if pane.is_parsing() {
                return Ok(false);
            }
            let dims = pane.table().read(cx).dimensions();
            ensure!(
                pane.parse_error().is_none().then_some(dims) == expected,
                "grid {dims:?} error {:?}",
                pane.parse_error()
            );
            Ok(true)
        })?? {
            return Ok(());
        }
        pause(cx, 60).await;
    }
    anyhow::bail!("grid timeout")
}
