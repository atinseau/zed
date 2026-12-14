use super::agent_diagnostics_smoke::tap;
use super::context_smoke::{CLEAR, key, send};
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

const DRAFT: &str = "# private 🦀\nclass Cart:\n    def price(self):\n        return 'café 🦀'\n\n    def secret(self):\n        return 'no'\n";

async fn wait(view: &View, cx: &mut Cx) -> Result<()> {
    for _ in 0..400 {
        pause(cx, 50).await;
        if view.read_with(cx, |w, _| -> Result<_> {
            let picker = w.symbol_picker().context("missing symbol menu")?;
            ensure!(picker.error.is_empty(), "{}", picker.error);
            Ok(!picker.loading && picker.index.is_some())
        })?? {
            pause(cx, 200).await;
            return Ok(());
        }
    }
    anyhow::bail!("Délai de recherche dépassé")
}

async fn query(view: &View, text: &'static str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let picker = w.symbol_picker().context("missing filter")?;
        picker.field.update(cx, |e, cx| e.set_text(text, win, cx));
        Ok(())
    })??;
    pause(cx, 120).await;
    wait(view, cx).await
}

async fn choose(view: &View, path: &str, cx: &mut Cx) -> Result<()> {
    let moves = view.read_with(cx, |w, _| -> Result<_> {
        let picker = w.symbol_picker().context("missing selection")?;
        let index = picker.index.as_ref().context("missing index")?;
        ensure!(picker.rows.len() == 2, "homonyms · {:?}", picker.rows);
        picker
            .rows
            .iter()
            .position(|&id| index.path(id) == Some(path))
            .context("missing path")
    })??;
    for _ in 0..moves {
        key(view, "down", cx).await?;
    }
    tap(view, "selected-symbol", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let picker = w.symbol_picker().context("picker closed")?;
        let preview = picker
            .preview
            .as_ref()
            .with_context(|| format!("no preview · {}", picker.error))?;
        ensure!(
            preview.path == path && preview.name == "price",
            "identity · {}",
            preview.resource()
        );
        Ok(())
    })??;
    Ok(())
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-symbols").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_text(DRAFT, win, cx));
        w.present(Form::Prompt(false), win, cx);
        eprintln!(
            "ZED_SYMBOL_CONTEXT_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
    })?;
    key(view, "ctrl-;", cx).await?;
    tap(view, "@Symbole", cx).await?;
    wait(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let picker = w.symbol_picker().context("symbols")?;
        let index = picker.index.as_ref().context("index")?;
        ensure!(
            picker.rows.len() > symbol_context::PAGE,
            "short list {}",
            picker.rows.len()
        );
        ensure!(
            picker
                .rows
                .iter()
                .all(|&id| matches!(index.path(id), Some("main.py" | "lib/prix.py" | "lots.py"))),
            "excluded path"
        );
        Ok(())
    })??;
    capture("smx", mode, id, "list", cx).await?;
    key(view, "pagedown", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .symbol_picker()
            .is_some_and(|p| p.selected == symbol_context::PAGE))?,
        "pagination"
    );
    query(view, "missingName", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .symbol_picker()
            .is_some_and(|p| p.rows.is_empty()))?,
        "empty results"
    );
    query(view, "price", cx).await?;
    capture("smx", mode, id, "search", cx).await?;
    choose(view, "main.py", cx).await?;
    capture("smx", mode, id, "preview", cx).await?;
    key(view, "escape", cx).await?;
    key(view, "enter", cx).await?;
    tap(view, "Extrait seul", cx).await?;
    capture("smx", mode, id, "only", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let mut sources = w.active_sources(w.active);
        ensure!(
            sources.symbols.len() == 1 && !sources.history && sources.files.is_empty(),
            "only"
        );
        let (docs, targets) = w.resolve_sources(w.active, false, &sources, cx)?;
        ensure!(docs.is_empty() && targets.is_empty(), "no target");
        let mut edit = w.default_sources(w.active);
        edit.symbols = sources.symbols.clone();
        let (_, targets) = w.resolve_sources(w.active, true, &edit, cx)?;
        ensure!(
            targets == [w.tabs[w.active].editor.entity_id()],
            "edit scope"
        );
        sources.symbols[0].scope.push('!');
        ensure!(
            w.resolve_sources(w.active, false, &sources, cx).is_err(),
            "scope"
        );
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_text("private change", win, cx));
        Ok(())
    })??;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.input
            .update(cx, |e, cx| e.set_text("Explique la méthode.", win, cx));
        w.keep_draft(win, cx);
        w.present(Form::Prompt(false), win, cx);
    })?;
    pause(cx, 240).await;
    send(view, "Explique la méthode.", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_text(DRAFT, win, cx));
        w.present(Form::Prompt(false), win, cx);
    })?;
    CLEAR.set(None);
    key(view, "ctrl-;", cx).await?;
    tap_control(view, &CLEAR, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.show_symbol_context(win, cx);
        w.symbol_context_key("escape", win, cx);
        w.show_symbol_context(win, cx);
    })?;
    wait(view, cx).await?;
    query(view, "price", cx).await?;
    choose(view, "lib/prix.py", cx).await?;
    capture("smx", mode, id, "closed", cx).await?;
    tap(view, "Ajouter au contexte", cx).await?;
    tap(view, "remove-symbol", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.active_sources(w.active).symbols.is_empty())?,
        "remove"
    );
    for path in ["lib/prix.py", "main.py", "main.py"] {
        tap(view, "@Symbole", cx).await?;
        wait(view, cx).await?;
        query(view, "price", cx).await?;
        choose(view, path, cx).await?;
        tap(view, "Ajouter au contexte", cx).await?;
    }
    view.read_with(cx, |w, _| -> Result<()> {
        let sources = w.active_sources(w.active);
        ensure!(
            sources.symbols.len() == 2 && sources.history && sources.files.is_empty(),
            "dedup"
        );
        ensure!(
            !w.tabs.iter().any(|t| t.path == "lib/prix.py"),
            "closed file opened"
        );
        Ok(())
    })??;
    capture("smx", mode, id, "multiple", cx).await?;
    key(view, "escape", cx).await?;
    send(view, "Compare les deux.", cx).await?;
    eprintln!(
        "ZED_SYMBOL_CONTEXT_OK {mode} · touch · GPUI · paging · search · homonyms · nested · closed · snapshot · draft · scope · cancel · remove · dedup · edit guard"
    );
    Ok(())
}
