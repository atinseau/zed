use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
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

use super::semantic_smoke::pause;
use entry_rename::DownloadFromRemote;
use std::sync::Arc;
use view::download::{COMMAND, Plan};

fn sheet(view: &View, cx: &mut Cx) -> Result<Arc<Plan>> {
    view.read_with(cx, |w, _| match &w.form {
        Some(Form::Download(p)) => Ok(p.clone()),
        _ => anyhow::bail!("Destination absente · {}", w.notice),
    })?
}
async fn browse(view: &View, child: Option<&str>, cx: &mut Cx) -> Result<()> {
    let p = sheet(view, cx)?;
    view.update_in(cx, |w, win, cx| {
        w.choose_download(
            p.source.clone(),
            Some((p, child.map(str::to_owned))),
            win,
            cx,
        )
    })?;
    wait_for_storage(view, cx).await?;
    pause(cx, 160).await;
    Ok(())
}
async fn close(view: &View, cx: &mut Cx) -> Result<()> {
    key(view, "escape", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.form.is_none())?, "Annuler");
    Ok(())
}
async fn ready(view: &View, name: &str, local: &str, cx: &mut Cx) -> Result<()> {
    select(view, name, cx).await?;
    dispatch(view, DownloadFromRemote, cx).await?;
    browse(view, Some(local), cx).await?;
    ensure!(sheet(view, cx)?.folder.path == local, "Projet local");
    Ok(())
}
async fn confirm(view: &View, error: bool, cx: &mut Cx) -> Result<()> {
    tap(view, "download-here", cx).await?;
    wait_for_storage(view, cx).await?;
    pause(cx, 180).await;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.error == error && matches!(w.form, Some(Form::Download(_))) == error,
            "Résultat attendu erreur={error} · {}",
            w.notice
        );
        ensure!(
            if error {
                w.notice.starts_with("Téléchargement impossible")
            } else {
                w.notice.starts_with("Sur mon iPhone")
            },
            "Avis · {}",
            w.notice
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

    let local = format!("QA-{id}");
    let root = storage::projects().join(&local);
    select(view, "Assets", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let remote = mode != "local";
        ensure!(
            win.is_action_available_in(&DownloadFromRemote, &w.tree_focus, cx) == remote,
            "Action · {mode}"
        );
        w.present(Form::ActionFilter, win, cx);
        w.input.update(cx, |e, cx| e.set_text(COMMAND, win, cx));
        let listed = w
            .action_rows(cx)
            .into_iter()
            .any(|(_, a)| matches!(a, view::PanelAction::File(COMMAND)));
        ensure!(listed == remote, "Palette · {mode}");
        w.dismiss(win, cx);
        Ok(())
    })??;
    if mode == "local" {
        eprintln!("ZED_DOWNLOAD_OK local · hidden");
        return Ok(());
    }
    select(view, "Assets", cx).await?;
    key(view, "shift-f10", cx).await?;
    // The first window size can still refer to the outside display at launch.
    // Sample the painted project menu, then keep the viewport stable for all shots.
    let layout = view.update_in(cx, |w, win, _| {
        (
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win),
        )
    })?;
    eprintln!(
        "ZED_DOWNLOAD_LAYOUT {mode} · {:?} · {:?} · wide={}",
        layout.0, layout.1, layout.2
    );
    capture("dl", mode, id, "menu", cx).await?;
    tap(view, "tree-download", cx).await?;
    wait_for_storage(view, cx).await?;
    ensure!(sheet(view, cx)?.folder.path.is_empty(), "Racine");
    capture("dl", mode, id, "projects", cx).await?;
    browse(view, Some(&local), cx).await?;
    browse(view, None, cx).await?;
    ensure!(sheet(view, cx)?.folder.path.is_empty(), "Retour");
    close(view, cx).await?;
    ensure!(!root.join("Assets").try_exists()?, "Annulation a écrit");
    ready(view, "Assets", &local, cx).await?;
    tap(view, "download-sources", cx).await?;
    wait_for_storage(view, cx).await?;
    ensure!(
        sheet(view, cx)?.folder.path == join(&local, "Sources"),
        "Sous-dossier"
    );
    capture("dl", mode, id, "folder", cx).await?;
    confirm(view, false, cx).await?;

    ready(view, "Assets", &local, cx).await?;
    browse(view, Some("Sources"), cx).await?;
    confirm(view, true, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.notice.contains(storage::NAME_TAKEN))?,
        "Conflit"
    );
    capture("dl", mode, id, "conflict", cx).await?;
    close(view, cx).await?;

    ready(view, "archive.bin", &local, cx).await?;
    confirm(view, true, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.notice.contains("16 Mio"))?,
        "Limite"
    );
    close(view, cx).await?;

    ready(view, "version.txt", &local, cx).await?;
    capture("dl", "mac", id, "external", cx).await?;
    confirm(view, true, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.notice.contains(storage::STALE_RENAME))?,
        "Source remplacée"
    );
    close(view, cx).await?;

    ready(view, "guide.md", &local, cx).await?;
    browse(view, Some("Original"), cx).await?;
    capture("dl", "mac", id, "replace", cx).await?;
    confirm(view, true, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.notice.contains("destination modifié"))?,
        "Destination remplacée"
    );
    close(view, cx).await?;

    select(view, "guide.md", cx).await?;
    dispatch(view, DownloadFromRemote, cx).await?;
    sheet(view, cx)?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.input
            .update(cx, |e, cx| e.set_text("../évasion", win, cx));
        ensure!(w.apply(win, cx).is_err(), "Nom de projet invalide");
        w.input
            .update(cx, |e, cx| e.set_text(format!("Copie-{id}"), win, cx));
        Ok(())
    })??;
    pause(cx, 200).await;
    capture("dl", mode, id, "new", cx).await?;
    confirm(view, false, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| matches!(w.project, Some(Project::Server(_)))
            && w.tree_selection.as_deref() == Some("guide.md"))?,
        "Session SSH perdue"
    );
    ensure!(
        view.update_in(cx, |w, win, _| (
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        ))? == layout,
        "Disposition modifiée pendant le téléchargement"
    );
    eprintln!(
        "ZED_DOWNLOAD_OK {mode} · GPUI · touch · palette · folder · cancel · conflict · stale source · stale destination · limit · new project"
    );
    Ok(())
}
