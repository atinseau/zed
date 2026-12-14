use super::context_smoke::{CLEAR, key, send};
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use diagnostic_context::Picker;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use uuid::Uuid;
type View = WeakEntity<Workspace>;

thread_local! {
    static POINTS:std::cell::RefCell<std::collections::BTreeMap<&'static str,gpui::Point<gpui::Pixels>>>=const{std::cell::RefCell::new(std::collections::BTreeMap::new())};
    static TARGET:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(title: &'static str, button: gpui::Div) -> gpui::Div {
    button.on_children_prepainted(move |b, _, _| {
        if let Some(bounds) = b.first() {
            POINTS.with_borrow_mut(|m| m.insert(title, bounds.center()));
        }
    })
}
pub(super) async fn tap(view: &View, title: &'static str, cx: &mut Cx) -> Result<()> {
    pause(cx, 220).await;
    TARGET.set(Some(
        POINTS.with_borrow_mut(|m| m.remove(title)).context(title)?,
    ));
    tap_control(view, &TARGET, cx).await?;
    pause(cx, 210).await;
    Ok(())
}
async fn open(view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| w.present(Form::Prompt(false), win, cx))?;
    CLEAR.set(None);
    key(view, "ctrl-;", cx).await?;
    tap_control(view, &CLEAR, cx).await?;
    tap(view, "@Diagnostics", cx).await?;
    for _ in 0..220 {
        if view.read_with(cx, |w, _| -> Result<bool> {
            match &w.composer.as_ref().context("session")?.diagnostic_picker {
                Picker::Loading(_) => Ok(false),
                Picker::Idle => anyhow::bail!("menu inactif"),
                Picker::Error(e) => anyhow::bail!("{e}"),
                Picker::Choices { set, .. } => {
                    ensure!(
                        set.counts() == (1, 1) && !set.partial,
                        "{:?} partial={}",
                        set.counts(),
                        set.partial
                    );
                    Ok(true)
                }
            }
        })?? {
            return Ok(());
        }
        pause(cx, 100).await;
    }
    anyhow::bail!("timeout")
}

pub(super) async fn run(view: &View, stage: &str, id: Uuid, cx: &mut Cx) -> Result<()> {
    let mode = stage.strip_suffix("-mentions").context("phase")?;
    tool_card_smoke::open(view, mode, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_AGENT_DIAGNOSTICS_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        ensure!(w.has_diagnostic_context() == (mode == "mac"));
        w.compact_panel = false;
        w.tabs[w.active].editor.update(cx, |e, cx| {
            e.set_text(
                "# privé\n# devis 🦀\n# quantité\nprix: int = 'texte'\n# euros\n# fin\n# secret\n",
                win,
                cx,
            )
        });
        Ok(())
    })??;
    if mode != "mac" {
        use crate::agent_context::{DiagnosticSet, Levels};
        let mut set = DiagnosticSet::default();
        for (path, toml, text) in [
            ("config.toml", true, "name = \"🦀\"\nname = \"duplicata\"\n"),
            ("index.html", false, "<!-- 🦀 -->\n<div>"),
        ] {
            diagnostic_context::check_local(&mut set, path.into(), toml, text.into())?;
            ensure!(
                set.issues
                    .last()
                    .is_some_and(|i| i.path == path && i.line == 2)
            );
        }
        let text = set.attachment(Levels::Errors)?.text;
        ensure!(text.contains("duplicata\"\n// error: ") && text.contains("<div>\n// error: "));
        eprintln!("ZED_AGENT_LOCAL_EXCERPTS_OK {mode} · Taplo · HTML · UTF-16");
        return Ok(());
    }
    for (title, name, prompt) in [
        ("Erreurs", "errors", "Explique les erreurs."),
        ("Avertissements", "warnings", "Et les avertissements ?"),
        ("Les deux", "both", "Résume les deux."),
    ] {
        open(view, cx).await?;
        if name == "errors" {
            pause(cx, 250).await;
            capture("ad", mode, id, "levels", cx).await?;
        }
        tap(view, title, cx).await?;
        capture("ad", mode, id, name, cx).await?;
        tap(view, "Joindre", cx).await?;
        view.read_with(cx, |w, cx| -> Result<()> {
            let sources = w.active_sources(w.active);
            ensure!(
                sources.diagnostics.is_some() && sources.files.is_empty(),
                "attachment"
            );
            ensure!(w.resolve_sources(w.active, true, &sources, cx).is_err());
            let mut large = w.default_sources(w.active);
            large.diagnostics = sources.diagnostics;
            large.diagnostics.as_mut().context("missing")?.text =
                "x".repeat(crate::agent_review::MAX_BYTES);
            ensure!(w.resolve_sources(w.active, false, &large, cx).is_err());
            Ok(())
        })??;
        key(view, "escape", cx).await?;
        if name == "errors" {
            view.update_in(cx, |w, win, cx| {
                w.input.update(cx, |e, cx| e.set_text(prompt, win, cx));
                w.keep_draft(win, cx);
                w.present(Form::Prompt(false), win, cx);
            })?;
        }
        send(view, prompt, cx).await?;
    }
    open(view, cx).await?;
    tap(view, "Les deux", cx).await?;
    tap(view, "Joindre", cx).await?;
    key(view, "escape", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_text("prix = 42", win, cx));
        w.input.update(cx, |e, cx| e.set_text("Bloqué", win, cx));
        let error = w.apply(win, cx).err().context("stale send")?;
        ensure!(
            error.to_string().contains("actualisez les diagnostics")
                && w.tabs[w.active].thread.pending.is_none(),
            "{error}"
        );
        w.open_context(false, win, cx);
        Ok(())
    })??;
    pause(cx, 300).await;
    capture("ad", mode, id, "stale", cx).await?;
    tap(view, "Retirer", cx).await?;
    key(view, "escape", cx).await?;
    send(view, "Sans contexte.", cx).await?;
    eprintln!(
        "ZED_AGENT_DIAGNOSTICS_UI_OK mac · levels · touch · draft · edit guard · stale · detach"
    );
    Ok(())
}
