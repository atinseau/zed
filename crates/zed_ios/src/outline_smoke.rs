use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use editor::{MultiBufferOffset, SelectionEffects, ToOffset, scroll::Autoscroll};
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use view::outline_panel::{self as panel, COMMANDS};

type View = WeakEntity<Workspace>;

fn cursor(w: &Workspace, cx: &App) -> usize {
    let editor = w.tabs[w.active].editor.read(cx);
    editor
        .selections
        .newest_anchor()
        .head()
        .to_offset(&editor.buffer().read(cx).read(cx))
        .0
}
async fn rows(view: &View, count: usize, cx: &mut Cx) -> Result<Vec<String>> {
    for _ in 0..80 {
        pause(cx, 50).await;
        let entries = view.read_with(cx, |w, _| w.outline.visible())?;
        if entries.len() == count {
            return Ok(entries);
        }
    }
    let entries = view.read_with(cx, |w, _| w.outline.visible())?;
    anyhow::bail!(
        "Plan attendu {count}, obtenu {} · {:?}",
        entries.len(),
        entries.get(..entries.len().min(5))
    )
}
async fn action(view: &View, action: impl gpui::Action, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.outline.focus.is_focused(win),
            "Plan sans focus · {}",
            action.name()
        );
        ensure!(
            win.is_action_available_in(&action, &w.outline.focus, cx),
            "indisponible {}",
            action.name()
        );
        win.dispatch_action(Box::new(action), cx);
        Ok(())
    })??;
    pause(cx, 165).await;
    Ok(())
}
async fn focus(view: &View, cx: &mut Cx) -> Result<()> {
    if !view.update_in(cx, |w, win, _| {
        w.panel == Panel::Outline && w.outline.focus.is_focused(win)
    })? {
        key(view, "cmd-shift-b", cx).await?;
    }
    ensure!(
        view.update_in(cx, |w, win, _| w.panel == Panel::Outline
            && w.outline.focus.is_focused(win))?,
        "⇧⌘B"
    );
    Ok(())
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_OUTLINE_LAYOUT {mode} · {:?} · {:?} · wide={}",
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
    let (other, _) = open(view, "autre.py", |_, _, _| {}, cx).await?;
    let (main, _) = open(view, "main.py", |_, _, _| {}, cx).await?;
    let original = main.read_with(cx, |e, cx| e.text(cx));
    let expected = original.find("def charger").context("source")?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        for (command, _, _) in COMMANDS {
            w.present(Form::ActionFilter, win, cx);
            w.input
                .update(cx, |field, cx| field.set_text(command, win, cx));
            ensure!(
                w.action_rows(cx)
                    .into_iter()
                    .any(|(_, a)| matches!(a,view::PanelAction::File(key) if key==command)),
                "Palette · {command}"
            );
            w.dismiss(win, cx);
        }
        w.sidebar = false;
        w.compact_panel = false;
        w.focus(win, cx);
        Ok(())
    })??;
    focus(view, cx).await?;
    let symbols = rows(view, 45, cx).await?;
    ensure!(
        symbols[0] == "class Cache" && symbols[1] == "def charger",
        "{:?}",
        &symbols[0..3]
    );
    pause(cx, 240).await;
    capture("ol", mode, id, "panel", cx).await?;
    let before = view.read_with(cx, cursor)?;
    tap(view, "outline-fold", cx).await?;
    rows(view, 43, cx).await?;
    ensure!(
        view.read_with(cx, cursor)? == before,
        "chevron a déplacé le curseur"
    );
    tap(view, "outline-folds", cx).await?;
    rows(view, 45, cx).await?;
    action(view, panel::CollapseAllEntries, cx).await?;
    rows(view, 42, cx).await?;
    capture("ol", mode, id, "folded", cx).await?;
    action(view, panel::ExpandAllEntries, cx).await?;
    tap(view, "outline-second", cx).await?;
    ensure!(
        view.read_with(cx, cursor)? == expected,
        "toucher de la méthode"
    );
    let saved = MultiBufferOffset(original.find("def enregistrer").context("enregistrer")? + 5);
    view.update_in(cx, |_, win, cx| {
        main.update(cx, |editor, cx| {
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()),
                win,
                cx,
                |selections| selections.select_ranges([saved..saved]),
            );
        })
    })?;
    pause(cx, 175).await;
    focus(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.outline.position())? == Some(2),
        "suivi du curseur"
    );
    action(view, panel::SelectParent, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.outline.position())? == Some(0),
        "parent"
    );
    key(view, "left", cx).await?;
    rows(view, 43, cx).await?;
    let prefix = "# Mise à jour 🦀\n";
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let doc = &w.tabs[w.active];
        doc.buffer
            .update(cx, |b, cx| b.edit([(0usize..0usize, prefix)], None, cx));
        let offset = cursor(w, cx);
        w.go_outline(w.active, 0, true, win, cx);
        ensure!(offset == cursor(w, cx), "navigation périmée");
        Ok(())
    })??;
    pause(cx, 280).await;
    rows(view, 43, cx).await?;
    key(view, "right", cx).await?;
    rows(view, 45, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.outline
            .field
            .update(cx, |e, cx| e.set_text("autre", win, cx));
    })?;
    pause(cx, 30).await;
    view.update_in(cx, |w, win, cx| {
        w.outline
            .field
            .update(cx, |e, cx| e.set_text("Cache chrg", win, cx))
    })?;
    let results = rows(view, 2, cx).await?;
    ensure!(
        results == symbols[..2] && view.read_with(cx, |w, _| w.outline.position())? == Some(1),
        "filtre {results:?}"
    );
    pause(cx, 220).await;
    capture("ol", mode, id, "filter", cx).await?;
    key(view, "space", cx).await?;
    ensure!(
        view.read_with(cx, cursor)? == expected + prefix.len(),
        "décalage UTF-8"
    );
    focus(view, cx).await?;
    key(view, "escape", cx).await?;
    rows(view, 45, cx).await?;
    tap(view, "outline-pin", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(w.outline.pinned == Some(main.entity_id()), "épinglage");
        let index = w
            .tabs
            .iter()
            .position(|tab| tab.editor == other)
            .context("autre")?;
        w.activate(index, win, cx);
        Ok(())
    })??;
    focus(view, cx).await?;
    rows(view, 45, cx).await?;
    pause(cx, 230).await;
    capture("ol", mode, id, "pin", cx).await?;
    action(view, panel::ToggleActiveEditorPin, cx).await?;
    ensure!(rows(view, 1, cx).await? == ["def autre"]);
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let index = w
            .tabs
            .iter()
            .position(|tab| tab.editor == main)
            .context("main")?;
        w.activate(index, win, cx);
        w.toggle_modal(modal::EditingMode::Vim, win, cx);
        Ok(())
    })??;
    focus(view, cx).await?;
    rows(view, 45, cx).await?;
    key(view, "home", cx).await?;
    key(view, "h", cx).await?;
    rows(view, 43, cx).await?;
    key(view, "l", cx).await?;
    rows(view, 45, cx).await?;
    key(view, "j", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.outline.position())? == Some(1),
        "Vim j"
    );
    key(view, "-", cx).await?;
    key(view, "ctrl-d", cx).await?;
    let step = view
        .read_with(cx, |w, _| w.outline.position())?
        .context("page")?;
    ensure!(step > 0 && step < 15, "Ctrl-D {step}");
    key(view, "ctrl-u", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.outline.position())? == Some(0),
        "Ctrl-U"
    );
    for _ in 0..(20 / step).max(1) {
        key(view, "ctrl-d", cx).await?;
    }
    for (chord, fraction) in [("t", 0.), ("z", 0.5), ("b", 1.)] {
        key(view, "z", cx).await?;
        key(view, chord, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let scroll = w.outline.scroll.0.borrow();
            let position = w.outline.position().context("sélection")?;
            let height = scroll.base_handle.bounds().size.height;
            let expected = (px(44.) * position as f32 - (height - px(44.)) * fraction)
                .clamp(px(0.), scroll.base_handle.max_offset().y);
            let actual = -scroll.base_handle.offset().y;
            ensure!(
                (actual - expected).abs() < px(2.),
                "alignement {chord} {actual:?} {expected:?}"
            );
            Ok(())
        })??;
    }
    capture("ol", mode, id, "scroll", cx).await?;
    key(view, "space", cx).await?;
    // In Vim outside an Editor, Space also starts chords such as Space f.
    // Wait for GPUI to resolve the prefix, keeping the desktop bindings intact.
    for _ in 0..30 {
        // In compact mode the editor returns to the dispatch tree on the next frame.
        if view.update_in(cx, |_, win, cx| {
            !win.has_pending_keystrokes()
                && win.is_action_available_in(&panel::Toggle, &main.focus_handle(cx), cx)
        })? {
            break;
        }
        pause(cx, 50).await;
    }
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].editor == main
                && main.focus_handle(cx).is_focused(win)
                && cursor(w, cx) > expected + prefix.len(),
            "focus éditeur · actif {} · compact {} · liste {} · sélection {:?} · curseur {}",
            w.tabs[w.active].editor == main,
            w.compact_panel,
            w.outline.focus.is_focused(win),
            w.outline.position(),
            cursor(w, cx)
        );
        ensure!(
            w.tabs[w.active].dirty && main.read(cx).text(cx) == format!("{prefix}{original}"),
            "brouillon modifié"
        );
        ensure!(other.read(cx).text(cx).contains("def autre"));
        ensure!(
            win.is_action_available_in(&panel::Toggle, &main.focus_handle(cx), cx),
            "panneau indisponible depuis l’éditeur"
        );
        win.dispatch_action(Box::new(panel::Toggle), cx);
        Ok(())
    })??;
    pause(cx, 230).await;
    ensure!(
        view.update_in(cx, |w, win, _| w.panel == Panel::Outline
            && if w.wide_layout(win) {
                !w.sidebar
            } else {
                w.compact_panel
            })?,
        "affichage du panneau"
    );
    eprintln!(
        "ZED_OUTLINE_OK {mode} · touch · GPUI · palette · draft · stale · pin · parent · collapse · filter · UTF-8 · Vim · half page · top center bottom"
    );
    Ok(())
}
