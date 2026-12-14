use super::*;
thread_local! {
 static OPEN:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
 static NEXT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(key: &str, row: gpui::Div) -> gpui::Div {
    let point = match key {
        "agent::ToggleSearch" => &OPEN,
        "agent::SelectNextThreadMatch" => &NEXT,
        _ => return row,
    };
    row.on_children_prepainted(move |bounds, _, _| point.set(bounds.first().map(|b| b.center())))
}

use super::semantic_smoke::pause;
use super::task_smoke::capture;
use gpui::{AsyncWindowContext, WeakEntity};
pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "sftp" {
                w.settings.servers.first().cloned().context("SFTP")?
            } else {
                storage::paired().context("Pair")?.server
            };
            w.open_project(Project::Server(remote), win, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.choose("thread.txt".into(), false, win, cx)
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs.get(w.active).is_some_and(|t| t.path == "thread.txt"),
            "file {}",
            w.notice
        );
        w.thread_command("thread-private", win, cx);
        let t = &mut w.tabs[w.active].thread;
        t.record.push(
            "thread.txt",
            "Où se trouve le cache du projet ?".into(),
            "Le **Cache** est dans le dossier `build`. Voir le [guide](https://example.org/cache)."
                .into(),
        );
        for n in 2..12 {
            t.record.push(
                "thread.txt",
                format!("Vérifie l’étape {n}."),
                format!("Étape {n} terminée. Les vérifications du projet sont passées."),
            );
        }
        t.record.push(
            "thread.txt",
            "Que fait le fichier cache.json ?".into(),
            format!(
                "{}\nLe cacheur écrit ici.\n\nDernier résultat · cache prêt.",
                (1..48)
                    .map(|k| format!("Ligne de sortie {k}"))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            ),
        );
        w.show_review(win, cx);
        Ok(())
    })??;
    macro_rules! key {
        ($k:expr) => {{
            if !dispatch_key(view, $k, cx).await? {
                let stack = view.update_in(cx, |_, win, _| win.context_stack())?;
                anyhow::bail!("Unbound {} {:?}", $k, stack);
            }
            pause(cx, 160).await;
        }};
    }
    macro_rules! query {
        ($q:expr) => {{
            view.update_in(cx, |w, win, cx| -> Result<()> {
                let o = w.tabs[w.active]
                    .thread
                    .output
                    .as_ref()
                    .context("no output")?;
                ensure!(
                    o.searching && o.field.focus_handle(cx).is_focused(win),
                    "lost search focus"
                );
                o.field.update(cx, |f, cx| f.set_text($q, win, cx));
                Ok(())
            })??;
            pause(cx, 250).await;
        }};
    }
    macro_rules! check {
        ($o:ident,$test:expr) => {{
            view.update_in(cx, |w, _, _| -> Result<()> {
                let $o = w.tabs[w.active]
                    .thread
                    .output
                    .as_ref()
                    .context(concat!("no output ", stringify!($test)))?;
                ensure!(
                    $test,
                    "{} · {:?} · {:?} · {:?} · {:?}",
                    stringify!($test),
                    $o.position(),
                    $o.options,
                    $o.error,
                    $o.list.logical_scroll_top()
                );
                Ok(())
            })??;
        }};
    }
    pause(cx, 280).await;
    tap_control(view, &OPEN, cx).await?;
    pause(cx, 220).await;
    query!("cache");
    check!(o, o.position() == (1, 5));
    capture("ts", mode, id, "query", cx).await?;
    tap_control(view, &NEXT, cx).await?;
    pause(cx, 180).await;
    check!(o, o.position() == (2, 5));
    key!("cmd-shift-g");
    check!(o, o.position() == (1, 5));
    key!("shift-enter");
    check!(
        o,
        o.position() == (5, 5)
            && o.list.logical_scroll_top().item_ix == 23
            && o.list.logical_scroll_top().offset_in_item > o.list.viewport_bounds().size.height
    );
    capture("ts", mode, id, "end", cx).await?;
    key!("enter");
    check!(
        o,
        o.position() == (1, 5) && o.list.logical_scroll_top().item_ix == 0
    );
    key!("cmd-alt-w");
    check!(o, o.options.word && o.position() == (1, 4));
    key!("cmd-alt-c");
    check!(o, o.options.case && o.position() == (1, 3));
    key!("cmd-alt-x");
    query!("[");
    check!(
        o,
        o.options.regex && o.error.is_some() && o.position() == (0, 0)
    );
    capture("ts", mode, id, "invalid", cx).await?;
    query!("Étape (10|11)");
    check!(o, o.error.is_none() && o.position() == (1, 2));
    key!("cmd-g");
    check!(
        o,
        o.position() == (2, 2)
            && o.list
                .bounds_for_item(21)
                .is_some_and(|b| b.top() >= o.list.viewport_bounds().top()
                    && b.bottom() <= o.list.viewport_bounds().bottom())
    );
    capture("ts", mode, id, "regex", cx).await?;
    key!("escape");
    check!(o, !o.searching && o.position() == (0, 0));
    key!("home");
    check!(o, o.list.logical_scroll_top().item_ix == 0);
    key!("down");
    check!(
        o,
        o.list.logical_scroll_top().offset_in_item > px(0.)
            || o.list.logical_scroll_top().item_ix > 0
    );
    key!("up");
    key!("pagedown");
    check!(o, o.list.logical_scroll_top().item_ix > 1);
    key!("pageup");
    key!("home");
    key!("shift-pagedown");
    check!(o, o.list.logical_scroll_top().item_ix == 2);
    key!("shift-pageup");
    check!(o, o.list.logical_scroll_top().item_ix == 0);
    key!("end");
    check!(o, o.list.logical_scroll_top().item_ix == 23);
    key!("cmd-f");
    check!(o, o.searching && o.position() == (1, 2));
    query!("inexistant");
    check!(o, o.position() == (0, 0) && o.error.is_none());
    key!("escape");
    key!("escape");
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(w.tabs[w.active].thread.output.is_none(), "back");
        w.present(Form::ActionFilter, win, cx);
        w.input
            .update(cx, |f, cx| f.set_text("agent::ToggleSearch", win, cx));
        let action = w
            .action_rows(cx)
            .into_iter()
            .find(|(_, a)| matches!(a, view::PanelAction::File("agent::ToggleSearch")))
            .context("search palette")?
            .1;
        w.command(action, win, cx);
        Ok(())
    })??;
    pause(cx, 220).await;
    query!("projet");
    check!(o, o.position() == (1, 11));
    key!("cmd-g");
    check!(o, o.position() == (2, 11));
    view.update_in(cx, |w, _, cx| {
        let t = &mut w.tabs[w.active].thread;
        t.record
            .turns
            .last_mut()
            .unwrap()
            .1
            .push_str(" Un autre projet.");
        t.refresh_output(cx);
        cx.notify();
    })?;
    pause(cx, 300).await;
    check!(
        o,
        o.position() == (2, 12) && o.list.logical_scroll_top().item_ix == 0
    );
    key!("escape");
    key!("escape");
    Ok(())
}
