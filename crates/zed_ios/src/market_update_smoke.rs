use super::*;
use gpui::{AsyncWindowContext as Cx, WeakEntity};
use theme::ActiveTheme;
type View = WeakEntity<Workspace>;
const THEME: &str = "Catppuccin Mocha";
const PACK: &str = "python-snippets";

thread_local! {
    static TARGET:std::cell::Cell<&'static str>=const{std::cell::Cell::new("")};
    static POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(row: gpui::Div, key: &'static str) -> gpui::Div {
    row.on_children_prepainted(move |b, _, _| {
        if TARGET.get() == key {
            let item = if key == "menu" { b.get(2) } else { b.first() };
            POINT.set(item.map(|b| b.center()));
        }
    })
}
async fn pause(cx: &mut Cx, ms: u64) {
    cx.background_executor()
        .timer(std::time::Duration::from_millis(ms))
        .await;
}
async fn shot(cx: &mut Cx, name: &str) {
    pause(cx, 370).await;
    eprintln!("ZED_EXTENSION_SHOT {name}");
    pause(cx, 1800).await;
}
async fn tap(view: &View, key: &'static str, cx: &mut Cx) -> Result<()> {
    TARGET.set(key);
    POINT.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    for _ in 0..100 {
        if POINT.get().is_some() {
            break;
        }
        pause(cx, 20).await;
    }
    TARGET.set("");
    let point = POINT
        .get()
        .with_context(|| format!("Contrôle absent · {key}"))?;
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, win, cx| {
        win.on_next_frame(move |win, cx| {
            workspace_smoke::tap(point, win, cx);
            assert!(tx.send(()).is_ok());
        });
        cx.notify();
    })?;
    rx.await?;
    pause(cx, 170).await;
    wait_for_market(view, cx).await
}
fn validate(w: &Workspace, cx: &App, updated: bool) -> Result<()> {
    let theme = w.market.installed.get("catppuccin").context("Catppuccin")?;
    let pack = w.market.installed.get(PACK).context("Python Snippets")?;
    ensure!(
        cx.theme().name.as_ref() == THEME && theme.variants.contains(&cx.theme().name),
        "Thème actif"
    );
    ensure!(
        std::sync::Arc::ptr_eq(&theme::ThemeRegistry::global(cx).get(THEME)?, &cx.theme()),
        "Thème périmé"
    );
    ensure!(
        !pack.enabled && !pack.snippets.is_empty() && !w.snippets.has_prefix("python", "ifm"),
        "Extraits inactifs"
    );
    for (now, before) in [(&theme.version, "0.2.26"), (&pack.version, "0.1.1")] {
        ensure!(
            if updated {
                semver::Version::parse(now)? > semver::Version::parse(before)?
            } else {
                now == before
            },
            "Version {now}"
        );
    }
    ensure!(
        w.market.installed.len() == 2 && w.market.warnings.is_empty(),
        "{:?}",
        w.market.warnings
    );
    Ok(())
}
pub(super) async fn run(phase: &str, view: &View, cx: &mut Cx) -> Result<()> {
    let uuid = uuid::Uuid::parse_str(&std::env::var("ZED_MARKET_CACHE_ID")?)?;
    let root = market::directory();
    ensure!(root == storage::data().join(format!("qa-extensions-{uuid}")));
    let archive = root.join("python-snippets.inactive");
    ensure!(archive.is_file() && !root.join("python-snippets.tgz").exists());
    let restarted = phase == "restart";
    view.update_in(cx, |w, win, cx| -> Result<()> {
        validate(w, cx, restarted)?;
        w.open_extensions(
            &zed_actions::Extensions {
                category_filter: Some(zed_actions::ExtensionCategoryFilter::Themes),
                id: None,
            },
            win,
            cx,
        );
        Ok(())
    })??;
    wait_for_market(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.market.items.iter().any(|i| i.id.as_ref() == "catppuccin"),
            "Catalogue"
        );
        Ok(())
    })??;
    if restarted {
        view.update_in(cx, |w, win, cx| {
            w.open_extensions(
                &zed_actions::Extensions {
                    category_filter: Some(zed_actions::ExtensionCategoryFilter::Snippets),
                    id: Some(PACK.into()),
                },
                win,
                cx,
            )
        })?;
        wait_for_market(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                w.market.expanded.as_deref() == Some(PACK)
                    && w.market.items.iter().any(|i| i.id.as_ref() == PACK)
                    && w.market.items.iter().all(market::has_snippets),
                "Filtre par catégorie et identifiant"
            );
            Ok(())
        })??;
        view.update_in(cx,|w,win,cx|->Result<()>{
            let original=cx.read_from_clipboard();
            w.command(view::PanelAction::File("zed::CopyInstalledExtensionsIntoClipboard"),win,cx);
            let text=cx.read_from_clipboard().and_then(|item|item.text());
            cx.write_to_clipboard(original.unwrap_or_else(||ClipboardItem::new_string(String::new())));
            let t=w.market.installed.get("catppuccin").context("theme")?;
            let p=w.market.installed.get(PACK).context("pack")?;
            ensure!(text==Some(format!("Installed extensions (2):\n- Catppuccin (catppuccin) v{}\n- Python Snippets (python-snippets) v{}",t.version,p.version)),"Copie");
            w.check_updates(cx);
            Ok(())
        })??;
        wait_for_market(view, cx).await?;
        view.update(cx, |w, cx| -> Result<()> {
            ensure!(
                w.market.updates.is_empty() && w.market.update_status.contains("à jour"),
                "{}",
                w.market.update_status
            );
            w.toggle_snippet_pack(PACK, cx)
        })??;
        wait_for_market(view, cx).await?;
        view.update(cx, |w, cx| -> Result<()> {
            ensure!(w.snippets.has_prefix("python", "ifm"), "Réactivation");
            w.toggle_snippet_pack(PACK, cx)
        })??;
        wait_for_market(view, cx).await?;
        let saved = std::fs::read(&archive)?;
        storage::atomic(&archive, b"broken")?;
        view.update_in(cx, |w, win, cx| {
            w.command(view::PanelAction::File("zed::ReloadExtensions"), win, cx)
        })?;
        wait_for_market(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                w.market.warnings.contains_key("archive/python-snippets")
                    && w.market.installed.contains_key(PACK),
                "Dernière version valide"
            );
            Ok(())
        })??;
        std::fs::remove_file(&archive)?;
        view.update(cx, |w, cx| w.reload_extensions(cx))?;
        wait_for_market(view, cx).await?;
        ensure!(!view.read_with(cx, |w, _| w.market.installed.contains_key(PACK))?);
        storage::atomic(&archive, &saved)?;
        view.update(cx, |w, cx| w.reload_extensions(cx))?;
        wait_for_market(view, cx).await?;
        view.read_with(cx, |w, cx| validate(w, cx, true))??;
        eprintln!(
            "ZED_EXTENSION_RESTART_OK cache · current · category · id · reactivate · clipboard · reload · corrupt · missing · repair"
        );
        return Ok(());
    }
    tap(view, "menu", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.market.management)?, "Menu");
    if phase == "single" {
        shot(cx, "menu").await;
    }
    tap(view, "check", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.market.updates.len() == 2,
            "{} · {}",
            w.market.update_status,
            w.market.status
        );
        Ok(())
    })??;
    if phase == "single" {
        shot(cx, "updates").await;
        tap(view, "one", cx).await?;
        view.update(cx, |w, cx| -> Result<()> {
            ensure!(w.market.updates.len() == 1 && w.market.updates.contains_key(PACK));
            w.upgrade_extensions(Some(PACK), cx);
            Ok(())
        })??;
        wait_for_market(view, cx).await?;
        shot(cx, "done").await;
    } else {
        ensure!(phase == "batch");
        let saved = std::fs::read(&archive)?;
        storage::atomic(&archive, b"changed")?;
        let error = tap(view, "all", cx).await.expect_err("stale package");
        ensure!(
            error.to_string().contains("archive a changé")
                && std::fs::read(&archive)? == b"changed",
            "{error}"
        );
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(w.market.updates.len() == 1 && w.market.updates.contains_key(PACK));
            Ok(())
        })??;
        storage::atomic(&archive, &saved)?;
        view.update(cx, |w, cx| w.upgrade_extensions(None, cx))?;
        wait_for_market(view, cx).await?;
    }
    view.read_with(cx, |w, cx| -> Result<()> {
        validate(w, cx, true)?;
        ensure!(w.market.updates.is_empty());
        for (id, entry) in &w.market.installed {
            eprintln!("ZED_EXTENSION_VERSION {id} {}", entry.version);
        }
        Ok(())
    })??;
    eprintln!("ZED_EXTENSION_UPGRADE_OK {phase} · touch · active theme · inactive pack");
    Ok(())
}
