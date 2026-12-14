use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use project::project_settings::{GoToDiagnosticSeverity, GoToDiagnosticSeverityFilter};
use view::tree_navigation::{
    DIAGNOSTIC, GIT, SelectNextDiagnostic, SelectNextGitEntry, SelectPrevDiagnostic,
};

type View = WeakEntity<Workspace>;
const DRAFT: &str = "import os\nprix: int = \"texte\"\n";

async fn anchor(view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.panel = Panel::Files;
        w.sidebar = true;
        w.compact_panel = true;
        let i = w
            .entries
            .iter()
            .position(|e| e.name == "a.md")
            .with_context(|| format!("root · {} · {}", w.directory, w.notice))?;
        w.select_entry(i, false, win, cx);
        Ok(())
    })??;
    super::entry_open_smoke::stable_list(view, cx).await?;
    view.update(cx, |w, cx| {
        w.file_scroll.scroll_to_item(0);
        cx.notify();
    })?;
    pause(cx, 160).await;
    Ok(())
}

async fn selected(view: &View, path: &str, cx: &mut Cx) -> Result<()> {
    for _ in 0..250 {
        pause(cx, 80).await;
        if view.read_with(cx, |w, _| w.tree_nav.pending.is_none())? {
            break;
        }
    }
    pause(cx, 150).await;
    view.update_in(cx, |w, win, _| -> Result<()> {
        ensure!(
            w.tree_nav.pending.is_none()
                && !w.error
                && w.tree_selection.as_deref() == Some(path)
                && w.directory == parent(path)
                && w.tree_focus.is_focused(win),
            "expected {path} · {:?} · {} · {}",
            w.tree_selection,
            w.directory,
            w.notice
        );
        let i = w.selected_entry_index().context("missing selection")?;
        let item = w
            .file_scroll
            .bounds_for_item(w.tree_row(i))
            .context("missing row")?;
        let bounds = w.file_scroll.bounds();
        let offset = w.file_scroll.offset().y;
        ensure!(
            item.top() + offset >= bounds.top() && item.bottom() + offset <= bounds.bottom(),
            "row clipped {item:?} {bounds:?} {offset:?}"
        );
        Ok(())
    })?
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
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
    let (editor, _) = open(view, "app.py", |_, _, _| {}, cx).await?;
    view.update_in(cx, |_, win, cx| {
        editor.update(cx, |e, cx| e.set_text(DRAFT, win, cx))
    })?;
    anchor(view, cx).await?;
    let count = view.update_in(cx, |w, win, cx| -> Result<_> {
        ensure!(
            win.is_action_available_in(&SelectNextGitEntry, &w.tree_focus, cx) == (mode != "sftp"),
            "Git · {mode}"
        );
        ensure!(
            win.is_action_available_in(&SelectNextDiagnostic::default(), &w.tree_focus, cx)
                == (mode == "mac"),
            "Diagnostics · {mode}"
        );
        for (name, expected) in [(GIT, mode != "sftp"), (DIAGNOSTIC, mode == "mac")] {
            w.present(Form::ActionFilter, win, cx);
            w.input.update(cx, |e, cx| e.set_text(name, win, cx));
            let listed = w
                .action_rows(cx)
                .into_iter()
                .any(|(_, a)| matches!(a,view::PanelAction::File(key) if key==name));
            ensure!(listed == expected, "palette {mode} · {name}");
            w.dismiss(win, cx);
        }
        Ok(w.tabs.len())
    })??;
    if mode == "sftp" {
        eprintln!("ZED_TREE_NAV_OK sftp · hidden");
        return Ok(());
    }
    anchor(view, cx).await?;
    tap(view, "tree-navigate", cx).await?;
    let layout = view.update_in(cx, |w, win, _| {
        (
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win),
        )
    })?;
    eprintln!(
        "ZED_TREE_NAV_LAYOUT {mode} · {:?} · {:?} · wide={}",
        layout.0, layout.1, layout.2
    );
    capture("tn", mode, id, "menu", cx).await?;
    tap(view, "tree-git-next", cx).await?;
    selected(view, "assets/index.css", cx).await?;
    capture("tn", mode, id, "index", cx).await?;
    tap(view, "tree-git-next", cx).await?;
    selected(view, "src/work.css", cx).await?;
    capture("tn", mode, id, "working", cx).await?;
    tap(view, "tree-git-prev", cx).await?;
    selected(view, "assets/index.css", cx).await?;
    key(view, "escape", cx).await?;
    ensure!(!view.read_with(cx, |w, _| w.tree_nav.open)?, "escape");
    view.update_in(cx, |w, win, cx| {
        w.present(Form::ActionFilter, win, cx);
        w.command(view::PanelAction::File(GIT), win, cx);
    })?;
    selected(view, "src/work.css", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.toggle_modal(modal::EditingMode::Vim, win, cx);
        win.focus(&w.tree_focus, cx);
    })?;
    for (bracket, target) in [
        ("]", "z.md"),
        ("]", "src/work.css"),
        ("[", "assets/index.css"),
    ] {
        key(view, bracket, cx).await?;
        key(view, "c", cx).await?;
        selected(view, target, cx).await?;
    }
    if mode == "mac" {
        tap(view, "tree-navigate", cx).await?;
        tap(view, "tree-diag-prev", cx).await?;
        selected(view, "app.py", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.tree_nav.caption.as_deref()
                == Some("Erreur · 1/2")
                && w.notice.is_empty())?,
            "error level"
        );
        capture("tn", mode, id, "error", cx).await?;
        tap(view, "tree-diag-next", cx).await?;
        selected(view, "lib/unused.py", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.tree_nav.caption.as_deref()
                == Some("Avertissement · 2/2")
                && w.notice.is_empty())?,
            "warning level"
        );
        capture("tn", mode, id, "warning", cx).await?;
        for (bracket, target) in [("[", "app.py"), ("]", "lib/unused.py")] {
            key(view, bracket, cx).await?;
            key(view, "d", cx).await?;
            selected(view, target, cx).await?;
        }
        view.update_in(cx, |_, win, cx| {
            win.dispatch_action(
                Box::new(SelectPrevDiagnostic {
                    severity: GoToDiagnosticSeverityFilter::Only(GoToDiagnosticSeverity::Warning),
                }),
                cx,
            )
        })?;
        pause(cx, 250).await;
        for _ in 0..250 {
            if view.read_with(cx, |w, _| w.tree_nav.pending.is_none())? {
                break;
            }
            pause(cx, 80).await;
        }
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                w.notice.contains("Aucun autre")
                    && w.tree_selection.as_deref() == Some("lib/unused.py"),
                "severity · {}",
                w.notice
            );
            Ok(())
        })??;
    }
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("tab")?;
        ensure!(
            w.tabs.len() == count
                && tab.editor == editor
                && tab.dirty
                && editor.read(cx).text(cx) == DRAFT,
            "draft lost"
        );
        ensure!(win.viewport_size() == layout.0, "rotation");
        Ok(())
    })??;
    let proof = if mode == "mac" {
        " · draft · closed · severity"
    } else {
        ""
    };
    eprintln!(
        "ZED_TREE_NAV_OK {mode} · GPUI · touch · Vim · palette · index · working · boundary · tabs{proof}"
    );
    Ok(())
}
