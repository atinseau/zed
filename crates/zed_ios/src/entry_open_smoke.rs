use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use view::{entry_open::*, preview::Mode};
type View = WeakEntity<Workspace>;

async fn select(view: &View, name: &str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.panel = Panel::Files;
        w.sidebar = true;
        w.compact_panel = true;
        let index = w
            .entries
            .iter()
            .position(|e| e.name == name)
            .with_context(|| format!("{name} absent · {}", w.notice))?;
        w.select_entry(index, false, win, cx);
        Ok(())
    })??;
    pause(cx, 160).await;
    Ok(())
}

async fn options(view: &View, name: &str, cx: &mut Cx) -> Result<()> {
    select(view, name, cx).await?;
    key(view, "shift-f10", cx).await?;
    tap(view, "tree-open", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tree_open_menu && w.tree_menu)?,
        "opening submenu {name}"
    );
    Ok(())
}

async fn dispatch(view: &View, action: impl gpui::Action, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            win.is_action_available_in(&action, &w.tree_focus, cx) && w.tree_focus.is_focused(win),
            "unavailable {}",
            action.name()
        );
        win.dispatch_action(Box::new(action), cx);
        Ok(())
    })??;
    pause(cx, 120).await;
    wait_for_storage(view, cx).await
}

fn active(view: &View, path: &str, preview: bool, cx: &mut Cx) -> Result<gpui::EntityId> {
    view.read_with(cx, |w, _| -> Result<_> {
        let tab = w.tabs.get(w.active).context("no document")?;
        ensure!(
            tab.path == path && (w.tree_preview == Some(tab.editor.entity_id())) == preview,
            "{path} preview={preview}, got {} {:?} · {}",
            tab.path,
            w.tree_preview,
            w.notice
        );
        Ok(tab.editor.entity_id())
    })?
}

fn pair(view: &View, path: &str, peer: &str, columns: bool, cx: &mut Cx) -> Result<()> {
    view.read_with(cx, |w, _| -> Result<()> {
        let s = w
            .split
            .as_ref()
            .with_context(|| format!("split {path} · {}", w.notice))?;
        let other = s.other_index(w).context("peer")?;
        ensure!(
            s.columns == columns
                && s.second
                && w.tabs[other].path == peer
                && w.tabs[w.active].path == path
                && !w.sidebar
                && !w.compact_panel,
            "split {path}/{peer}"
        );
        ensure!(s.mirror().is_some() == (path == peer));
        Ok(())
    })?
}

pub(super) async fn visible_pair(view: &View, mode: &str, direction: &str, cx: &mut Cx) -> Result<()> {
    let mut last = None;
    let mut stable = 0;
    for _ in 0..55 {
        pause(cx, 50).await;
        let (keyboard, size, axis) = view.update_in(cx, |w, win, _| -> Result<_> {
            let split = w.split.as_ref().context("lost split")?;
            Ok((view::keyboard_area(win), split.size, split.axis()))
        })??;
        let geometry = (keyboard, size, axis, PAIR.get());
        if last == Some(geometry) {
            stable += 1
        } else {
            stable = 0
        }
        last = Some(geometry);
        if keyboard <= px(50.)
            && stable >= 10
            && let Some(across) = axis
            && let Some((a, b)) = PAIR.get()
        {
            if across {
                ensure!(
                    a.height == size.height
                        && b.height == size.height
                        && f32::from(a.width + b.width + px(16.) - size.width).abs() <= 0.5
                        && a.width >= px(230.)
                        && b.width >= px(230.),
                    "columns {geometry:?}"
                );
            } else {
                ensure!(
                    a.width == size.width
                        && b.width == size.width
                        && f32::from(a.height + b.height + px(16.) - size.height).abs() <= 0.5
                        && a.height >= px(168.)
                        && b.height >= px(168.),
                    "rows {geometry:?}"
                );
            }
            eprintln!(
                "ZED_ENTRY_PAIR_OK {mode} {direction} · {} · {a:?} · {b:?}",
                if across { "columns" } else { "rows" }
            );
            return Ok(());
        }
    }
    anyhow::bail!("hidden split {direction} {last:?}")
}

pub(super) async fn stable_list(view: &View, cx: &mut Cx) -> Result<usize> {
    let mut previous = None;
    let mut stable = 0;
    for _ in 0..55 {
        pause(cx, 50).await;
        let (keyboard, height, row) = view.update_in(cx, |w, win, _| -> Result<_> {
            let scroll = &w.file_scroll;
            let index = w.tree_index().context("missing selection")?;
            ensure!(
                scroll.bounds().bottom()
                    <= win.viewport_size().height - win.insets().safe_area.bottom + px(1.),
                "File list extends beyond the safe area: {:?} in {:?}",
                scroll.bounds(),
                win.viewport_size()
            );
            Ok((
                view::keyboard_area(win),
                scroll.bounds().size.height,
                // The first sample can precede layout when the panel has just opened.
                scroll
                    .bounds_for_item(w.tree_row(index))
                    .map_or(px(0.), |bounds| bounds.size.height),
            ))
        })??;
        if keyboard <= px(50.) && previous == Some(height) && row > px(0.) {
            stable += 1;
            if stable >= 8 {
                return Ok(((height / row).round() as usize / 2).max(1));
            }
        } else {
            stable = 0;
        }
        previous = Some(height);
    }
    anyhow::bail!("file list did not settle {previous:?}")
}

async fn scroll(view: &View, cx: &mut Cx) -> Result<()> {
    // Do not race a transient notice that resizes the file list.
    view.update_in(cx, |w, _, cx| {
        w.notice.clear();
        cx.notify();
    })?;
    select(view, "module-25.py", cx).await?;
    let original = view.read_with(cx, |w, _| w.tree_index())?.context("row")?;
    let step = stable_list(view, cx).await?;
    picker_keystroke(view, "pagedown", cx).await?;
    pause(cx, 160).await;
    let (position, bounds) = view.read_with(cx, |w, _| (w.tree_index(), w.file_scroll.bounds()))?;
    ensure!(
        position == Some(original + step),
        "page down {position:?} expected {original} + {step}, {bounds:?}"
    );
    key(view, "pageup", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tree_index())? == Some(original),
        "page up"
    );
    view.update_in(cx, |w, win, cx| {
        w.toggle_modal(modal::EditingMode::Vim, win, cx)
    })?;
    select(view, "module-25.py", cx).await?;
    let step = stable_list(view, cx).await?;
    picker_keystroke(view, "ctrl-d", cx).await?;
    pause(cx, 160).await;
    let (position, bounds) = view.read_with(cx, |w, _| (w.tree_index(), w.file_scroll.bounds()))?;
    ensure!(
        position == Some(original + step),
        "Vim Ctrl-D {position:?} expected {original} + {step}, {bounds:?}"
    );
    key(view, "ctrl-u", cx).await?;
    for (key_name, fraction) in [("t", 0.), ("z", 0.5), ("b", 1.)] {
        key(view, "z", cx).await?;
        key(view, key_name, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let scroll = &w.file_scroll;
            let index = w.tree_index().context("lost row")?;
            ensure!(index == original, "half page {index} vs {original}");
            let item = scroll
                .bounds_for_item(w.tree_row(index))
                .context("bounds")?;
            let actual = f32::from(item.top() + scroll.offset().y - scroll.bounds().top());
            let expected = f32::from(scroll.bounds().size.height - item.size.height) * fraction;
            ensure!(
                (actual - expected).abs() < 2.,
                "z{key_name} {actual} vs {expected}"
            );
            Ok(())
        })??;
    }
    Ok(())
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_ENTRY_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        if mode == "local" {
            w.execute(String::new(), Operation::List, win, cx);
        } else {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("SFTP")?
            };
            w.open_project(Project::Server(remote), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    let (main, _) = open(view, "main.py", |_, _, _| {}, cx).await?;
    let initial = view.read_with(cx, |w, _| w.tabs.len())?;
    for name in ["config.py", "service.py"] {
        select(view, name, cx).await?;
        key(view, "space", cx).await?;
        wait_for_storage(view, cx).await?;
        active(view, name, true, cx)?;
        ensure!(
            view.read_with(cx, |w, _| w.tabs.len() == initial + 1)?,
            "replace"
        );
    }
    let service = active(view, "service.py", true, cx)?;
    select(view, "bad.bin", cx).await?;
    dispatch(view, entry_rename::Open, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.error && !w.notice.is_empty())?,
        "bad bytes"
    );
    ensure!(active(view, "service.py", true, cx)? == service);
    select(view, "stale.py", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.open_tree_selection(Target::Down, win, cx);
        ensure!(w.busy);
        w.activate(0, win, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    ensure!(active(view, "main.py", false, cx)? == main.entity_id());
    ensure!(
        view.read_with(cx, |w, _| w.split.is_none() && w.tabs.len() == initial + 1)?,
        "stale"
    );
    select(view, "service.py", cx).await?;
    dispatch(view, OpenPermanent, cx).await?;
    ensure!(active(view, "service.py", false, cx)? == service);
    select(view, "config.py", cx).await?;
    key(view, "space", cx).await?;
    wait_for_storage(view, cx).await?;
    let config = active(view, "config.py", true, cx)?;
    view.update_in(cx, |w, win, cx| {
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_text("port = 9000\n", win, cx))
    })?;
    ensure!(active(view, "config.py", false, cx)? == config);
    select(view, "stale.py", cx).await?;
    key(view, "space", cx).await?;
    wait_for_storage(view, cx).await?;
    active(view, "stale.py", true, cx)?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs.len() == initial + 3)?,
        "preserved edited preview"
    );
    options(view, "guide.md", cx).await?;
    capture("eo", mode, id, "options", cx).await?;
    key(view, "escape", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tree_menu && !w.tree_open_menu)?,
        "return"
    );
    tap(view, "tree-open", cx).await?;
    tap(view, "tree-md", cx).await?;
    wait_for_storage(view, cx).await?;
    markdown_ready(view, cx).await?;
    capture("eo", mode, id, "markdown", cx).await?;
    let guide = active(view, "guide.md", false, cx)?;
    view.update_in(cx, |w, win, cx| {
        w.close_preview(win, cx);
        w.tabs[w.active].editor.update(cx, |e, cx| {
            e.set_text("# Brouillon non enregistré", win, cx)
        });
    })?;
    select(view, "guide.md", cx).await?;
    dispatch(view, OpenMarkdownPreview, cx).await?;
    markdown_ready(view, cx).await?;
    ensure!(active(view, "guide.md", false, cx)? == guide);
    select(view, "diagramme.svg", cx).await?;
    dispatch(view, OpenSvgPreview, cx).await?;
    let pixels = data_smoke::svg(view, Mode::Single, cx).await?;
    ensure!(!pixels.is_empty());
    capture("eo", mode, id, "svg", cx).await?;
    select(view, "main.py", cx).await?;
    dispatch(view, OpenSvgPreview, cx).await?;
    active(view, "diagramme.svg", false, cx)?;
    dispatch(view, OpenPermanent, cx).await?;
    select(view, "calcul.py", cx).await?;
    PAIR.set(None);
    dispatch(view, OpenSplitVertical, cx).await?;
    visible_pair(view, mode, "right", cx).await?;
    pair(view, "calcul.py", "main.py", true, cx)?;
    capture("eo", mode, id, "right", cx).await?;
    select(view, "config.py", cx).await?;
    PAIR.set(None);
    dispatch(view, OpenSplitHorizontal, cx).await?;
    visible_pair(view, mode, "down", cx).await?;
    pair(view, "config.py", "calcul.py", false, cx)?;
    ensure!(view.read_with(cx, |w, cx| w.tabs[w.active].dirty
        && w.tabs[w.active].editor.read(cx).text(cx) == "port = 9000\n")?);
    capture("eo", mode, id, "down", cx).await?;
    scroll(view, cx).await?;
    capture("eo", mode, id, "scroll", cx).await?;
    for (shortcut, name) in [
        ("v", "config.py"),
        ("o", "service.py"),
        ("t", "guide.md"),
        ("enter", "main.py"),
    ] {
        select(view, name, cx).await?;
        key(view, shortcut, cx).await?;
        wait_for_storage(view, cx).await?;
        active(view, name, false, cx)?;
        match shortcut {
            "v" => pair(view, name, name, true, cx)?,
            "o" => pair(view, name, "config.py", false, cx)?,
            _ => {}
        }
    }
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(w.tabs.iter().any(|t| t.editor.entity_id() == guide
            && t.dirty
            && t.editor.read(cx).text(cx).contains("Brouillon")));
        ensure!(w.tabs.iter().any(|t| t.editor.entity_id() == service));
        ensure!(
            w.tabs
                .iter()
                .any(|t| t.editor.entity_id() == config && t.dirty)
        );
        Ok(())
    })??;
    eprintln!(
        "ZED_TREE_OPEN_OK {mode} · touch · GPUI · preview · permanent · stale · failure · Markdown · SVG · split · mirror · Vim · half page · top center bottom · dirty"
    );
    Ok(())
}
