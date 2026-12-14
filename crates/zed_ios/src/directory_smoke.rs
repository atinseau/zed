use super::agent_diagnostics_smoke::tap;
use super::context_smoke::{CLEAR, key, send};
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

async fn wait(view: &View, cx: &mut Cx) -> Result<()> {
    for _ in 0..250 {
        pause(cx, 50).await;
        if view.read_with(cx, |w, _| {
            w.directory_picker().is_some_and(|p| p.loading.is_none())
        })? {
            pause(cx, 180).await;
            return Ok(());
        }
    }
    anyhow::bail!("Dossiers indisponibles")
}

async fn start(view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| w.present(Form::Prompt(false), win, cx))?;
    CLEAR.set(None);
    key(view, "ctrl-;", cx).await?;
    tap_control(view, &CLEAR, cx).await?;
    tap(view, "@Dossier", cx).await?;
    wait(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let picker = w.directory_picker().context("picker")?;
        ensure!(
            picker.children == [("src".into(), 2), ("src-other".into(), 1)],
            "index {:?} · {}",
            picker.children,
            picker.error
        );
        Ok(())
    })??;
    Ok(())
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-directory").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    let (editor, _) = semantic_smoke::open(
        view,
        "src/app.py",
        |e, win, cx| e.set_text("print('brouillon 🦀')\n", win, cx),
        cx,
    )
    .await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let index = w
            .tabs
            .iter()
            .position(|t| t.path == "main.py")
            .context("main")?;
        w.activate(index, win, cx);
        w.show_review(win, cx);
        win.dismiss_virtual_keyboard();
        eprintln!(
            "ZED_DIRECTORY_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        Ok(())
    })??;
    pause(cx, 400).await;
    start(view, cx).await?;
    capture("dc", mode, id, "folders", cx).await?;
    tap(view, "first-directory", cx).await?;
    tap(view, "Voir le contenu", cx).await?;
    wait(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let picker = w.directory_picker().context("preview")?;
        let source = picker
            .preview
            .as_ref()
            .with_context(|| format!("preview · {}", picker.error))?;
        ensure!(
            source.path == "src"
                && source
                    .files
                    .as_ref()
                    .is_some_and(|files| files.len() == 2 && files[0].text.contains("brouillon")),
            "snapshot {:?}",
            source.resource()
        );
        Ok(())
    })??;
    capture("dc", mode, id, "preview", cx).await?;
    tap(view, "Joindre la copie", cx).await?;
    capture("dc", mode, id, "attached", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let mut sources = w.active_sources(w.active);
        let (docs, targets) = w.resolve_sources(w.active, false, &sources, cx)?;
        ensure!(
            docs.is_empty() && targets.is_empty() && sources.directories.len() == 1,
            "read-only"
        );
        let mut edit = w.default_sources(w.active);
        edit.directories = sources.directories.clone();
        let (_, targets) = w.resolve_sources(w.active, true, &edit, cx)?;
        ensure!(
            targets == [w.tabs[w.active].editor.entity_id()],
            "edit target"
        );
        sources.directories[0].scope.push('!');
        ensure!(
            w.resolve_sources(w.active, false, &sources, cx).is_err(),
            "scope"
        );
        editor.update(cx, |e, cx| e.set_text("non approuvé", win, cx));
        Ok(())
    })??;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.input
            .update(cx, |e, cx| e.set_text("Explique ces fichiers.", win, cx));
        w.keep_draft(win, cx);
        w.present(Form::Prompt(false), win, cx);
    })?;
    pause(cx, 250).await;
    ensure!(
        view.read_with(cx, |w, _| w.active_sources(w.active).directories.len() == 1)?,
        "draft"
    );
    send(view, "Explique ces fichiers.", cx).await?;
    start(view, cx).await?;
    tap(view, "Voir le contenu", cx).await?;
    wait(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let picker = w.directory_picker().context("limit")?;
        ensure!(
            picker.preview.is_none() && picker.error.contains("32 Kio"),
            "limit · {}",
            picker.error
        );
        Ok(())
    })??;
    capture("dc", mode, id, "limit", cx).await?;
    tap(view, "first-directory", cx).await?;
    tap(view, "Chemin seul", cx).await?;
    tap(view, "remove-directory", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.active_sources(w.active).directories.is_empty())?,
        "remove"
    );
    view.update_in(cx, |w, win, cx| {
        w.load_directory(false, win, cx);
        w.close_directory(cx);
        w.load_directory(false, win, cx);
    })?;
    wait(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let field = &w.directory_picker().context("filter")?.field;
        win.focus(&field.focus_handle(cx), cx);
        field.update(cx, |e, cx| e.set_text("ÉQUI", win, cx));
        Ok(())
    })??;
    tap(view, "Chercher", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.directory_picker().is_some_and(
            |p| p.searching && p.children == [("src/équipe".into(), 1)]
        ))?,
        "search"
    );
    capture("dc", mode, id, "search", cx).await?;
    tap(view, "first-directory", cx).await?;
    tap(view, "Chemin seul", cx).await?;
    capture("dc", mode, id, "link", cx).await?;
    key(view, "enter", cx).await?;
    send(view, "Et ce chemin ?", cx).await?;
    eprintln!(
        "ZED_DIRECTORY_OK {mode} · touch · draft · nested · snapshot · limit · scope · cancel · remove · search · link · edit guard"
    );
    Ok(())
}
