use super::market_update_smoke::{pause, shot, tap};
use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
type View = WeakEntity<Workspace>;
const BEFORE: &str = "[package]\nname=\"duo\" # 🦀\nversion=\"1.0.0\"\n";
const AFTER: &str = "[package]\nname = \"duo\"      # 🦀\nversion = \"1.0.0\"\n";
const FIRST: &str = "name = \"🦀\"\n";
const INVALID: &str = "name = \"🦀\"\nname = \"doublon\"\n";

async fn command(view: &View, key: &'static str, cx: &mut Cx) -> Result<()> {
    let generation = view.update(cx, |w, cx| {
        w.file_menu_open = true;
        w.submenu = view::panes::Menu::File;
        cx.notify();
        w.language_generation
    })?;
    pause(cx, 190).await;
    tap(view, key, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.language_generation != generation,
            "Action {key} non déclenchée · {}",
            w.notice
        );
        Ok(())
    })??;
    for _ in 0..150 {
        if view.read_with(cx, |w, _| {
            !w.file_menu_open && w.language_progress().is_none()
        })? {
            return Ok(());
        }
        pause(cx, 20).await;
    }
    anyhow::bail!("Menu TOML · {key}");
}

pub(super) async fn run(phase: &str, view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.open_document("Cargo.toml".into(), BEFORE.into(), win, cx);
    })?;
    if phase == "install" {
        view.update_in(cx, |w, win, cx| {
            w.open_extensions(
                &zed_actions::Extensions {
                    category_filter: Some(zed_actions::ExtensionCategoryFilter::Languages),
                    id: Some("toml".into()),
                },
                win,
                cx,
            );
        })?;
        wait_for_market(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(w.tabs[w.active].language.is_none());
            ensure!(
                w.market
                    .items
                    .iter()
                    .any(|item| item.id.as_ref() == "toml" && market::supported(item)),
                "TOML absent"
            );
            Ok(())
        })??;
        tap(view, "toml-install", cx).await?;
        view.update(cx, |w, cx| {
            w.market.expanded = Some("toml".into());
            cx.notify();
        })?;
        shot(cx, "installed").await;
        view.update_in(cx, |w, win, cx| w.toggle(Panel::Extensions, win, cx))?;
    }
    pause(cx, 300).await;
    view.read_with(cx, |w, cx| -> Result<()> {
        let support = w
            .market
            .toml
            .as_ref()
            .with_context(|| format!("Taplo absent · {:?}", w.market.warnings))?;
        ensure!(w.market.installed["toml"].version == "1.1.0" && support.formatter);
        let languages = w.market.languages();
        for path in [
            "x/Cargo.lock",
            "infra/Pipfile",
            "project/uv.lock",
            "config.toml",
        ] {
            ensure!(
                languages
                    .prepare(path)?
                    .is_some_and(|l| l.id() == support.language.id()),
                "{path}"
            );
        }
        ensure!(languages.prepare("other.lock")?.is_none());
        let tab = &w.tabs[w.active];
        ensure!(
            tab.language
                .as_ref()
                .is_some_and(|l| l.id() == support.language.id()),
            "Langage de l’onglet"
        );
        let snapshot = tab.buffer.read(cx).snapshot();
        let outline = snapshot.outline_items_as_offsets_containing(0..snapshot.len(), true, None);
        ensure!(
            outline.iter().any(|s| s.text.contains("package")),
            "Plan TOML"
        );
        Ok(())
    })??;
    eprintln!(
        "ZED_TOML_WASM_OK {phase} · 1.1.0 · Taplo · Cargo.lock · Pipfile · uv.lock · outline"
    );
    if phase == "restart" {
        view.update(cx, |w, cx| w.remove_extension("toml", cx))??;
        wait_for_market(view, cx).await?;
        view.read_with(cx, |w, cx| -> Result<()> {
            let tab = &w.tabs[w.active];
            ensure!(
                w.market.toml.is_none()
                    && tab.language.is_none()
                    && tab.editor.read(cx).text(cx) == BEFORE
            );
            Ok(())
        })??;
        eprintln!("ZED_TOML_OK restart · cached · remove · open buffer preserved");
        return Ok(());
    }
    command(view, "toml-format", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let editor = w.tabs[w.active].editor.clone();
        let actual = editor.read(cx).text(cx);
        ensure!(actual == AFTER, "Taplo · {actual:?} · {}", w.notice);
        editor.update(cx, |e, cx| e.undo(&editor::actions::Undo, win, cx));
        ensure!(editor.read(cx).text(cx) == BEFORE, "Annulation");
        editor.update(cx, |e, cx| e.redo(&editor::actions::Redo, win, cx));
        ensure!(editor.read(cx).text(cx) == AFTER, "Rétablissement");
        Ok(())
    })??;
    shot(cx, "formatted").await;
    view.update_in(cx, |w, win, cx| {
        w.open_document("config.toml".into(), INVALID.into(), win, cx)
    })?;
    command(view, "toml-check", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.language_items.len() == 1 && w.language_items[0].label.contains("name"),
            "Diagnostic Taplo"
        );
        Ok(())
    })??;
    shot(cx, "problem").await;
    tap(view, "toml-problem", cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let editor = w.tabs[w.active].editor.clone();
        let start = FIRST.encode_utf16().count();
        let selected = editor
            .update(cx, |e, cx| e.selected_text_range(false, win, cx))
            .map(|s| s.range);
        ensure!(
            selected == Some(start..start + 4) && w.language_items.is_empty(),
            "Sélection {selected:?}"
        );
        Ok(())
    })??;
    command(view, "toml-format", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].editor.read(cx).text(cx) == INVALID && w.language_items.len() == 1,
            "Formatage invalide"
        );
        Ok(())
    })??;
    eprintln!(
        "ZED_TOML_OK install · live activation · touch format · undo · redo · diagnostic · UTF16 · invalid unchanged"
    );
    Ok(())
}
