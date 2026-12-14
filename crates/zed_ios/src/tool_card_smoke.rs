thread_local! {
    static TARGET:std::cell::Cell<Option<uuid::Uuid>>=const{std::cell::Cell::new(None)};
    static CARD:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(id: uuid::Uuid, row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(move |bounds, _, _| {
        if TARGET.get() == Some(id) {
            CARD.set(bounds.first().map(|b| b.center()));
        }
    })
}

use super::semantic_smoke::pause;
use super::task_smoke::capture;
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};

pub(super) async fn open(
    view: &WeakEntity<Workspace>,
    mode: &str,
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
    view.update_in(cx, |w, win, cx| w.choose("main.py".into(), false, win, cx))?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs.get(w.active).is_some_and(|t| t.path == "main.py")
                && w.settings.model() == "duo-card-test"
                && w.settings.endpoint().starts_with("http://127.0.0.1:"),
            "wrong fixture"
        );
        w.thread_command("thread-new", win, cx);
        w.show_review(win, cx);
        Ok(())
    })??;
    Ok(())
}

pub(super) async fn seed(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<uuid::Uuid> {
    view.update(cx, |w, cx| {
        w.ask_agent("Quel est le rôle du projet ?".into(), false, cx)
    })??;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| {
        w.toggle_exploration(cx);
        w.ask_agent("Vérifie les paramètres du service.".into(), false, cx)
    })??;
    let snapshot = open_tool_preview(view, cx).await?;
    ensure!(snapshot.contains("nébuleuse") && !snapshot.contains("modifié"));
    tap_control(view, &SHARE_TOOL, cx).await?;
    let denied = open_tool_preview(view, cx).await?;
    ensure!(denied.contains("invisible17"));
    permission_key(view, "cmd-alt-z", cx).await?;
    let hits = open_tool_preview(view, cx).await?;
    ensure!(hits.contains("solstice21"), "grep {hits}");
    permission_key(view, "cmd-y", cx).await?;
    wait_thread(view, cx).await?;
    let card = view.update_in(cx, |w, win, cx| -> Result<_> {
        let t = &w.tabs[w.active].thread;
        ensure!(t.activity.len() == 3 && t.activity.iter().all(|a| a.turn == 1 && !a.open));
        ensure!(
            t.activity[0].shared.as_ref() == Some(&snapshot)
                && t.activity[1].shared.is_none()
                && t.activity[2].shared.as_ref() == Some(&hits)
        );
        let store =
            crate::thread_store::Store::open(&thread_history::database(), w.agent_scope()?)?;
        let saved = store.get(&t.record.id)?;
        ensure!(saved.turns.len() == 2 && saved.turns == t.record.context());
        for hidden in ["nébuleuse", "invisible17", "solstice21", "read_file"] {
            ensure!(!format!("{saved:?}").contains(hidden));
            ensure!(
                store
                    .list(&crate::thread_store::Filter {
                        query: hidden.into(),
                        ..Default::default()
                    })?
                    .is_empty()
            );
        }
        let card = t.activity[0].id;
        TARGET.set(Some(card));
        w.output_command("agent::ToggleSearch", win, cx);
        Ok(card)
    })??;
    Ok(card)
}

pub(super) async fn toggle(
    view: &WeakEntity<Workspace>,
    card: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    TARGET.set(Some(card));
    CARD.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, &CARD, cx).await?;
    pause(cx, 300).await;
    Ok(())
}

pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    open(view, mode, cx).await?;
    let card = seed(view, cx).await?;
    macro_rules! query {
        ($q:literal) => {{
            view.update_in(cx, |w, win, cx| -> Result<()> {
                let out = w.tabs[w.active].thread.output.as_ref().context("reader")?;
                ensure!(out.field.focus_handle(cx).is_focused(win), "lost focus");
                out.field
                    .update(cx, |field, cx| field.set_text($q, win, cx));
                Ok(())
            })??;
            pause(cx, 300).await;
        }};
    }
    macro_rules! check {
        ($o:ident,$test:expr) => {{
            view.read_with(cx, |w, _| -> Result<()> {
                let $o = w.tabs[w.active]
                    .thread
                    .output
                    .as_ref()
                    .context("no output")?;
                ensure!(
                    $test,
                    "{} · {:?} · {:?}",
                    stringify!($test),
                    $o.position(),
                    $o.list.logical_scroll_top()
                );
                Ok(())
            })??;
        }};
    }
    macro_rules! key {
        ($k:expr) => {{
            picker_keystroke(view, $k, cx).await?;
            pause(cx, 200).await;
        }};
    }
    macro_rules! toggle {
        () => {{
            CARD.set(None);
            view.update(cx, |_, cx| cx.notify())?;
            tap_control(view, &CARD, cx).await?;
            pause(cx, 300).await;
        }};
    }
    pause(cx, 250).await;
    query!("read_file");
    check!(o, o.position() == (1, 2));
    key!("ctrl-home");
    key!("ctrl-alt-pagedown");
    check!(o, o.list.logical_scroll_top().item_ix == 2);
    capture("tc", mode, id, "closed", cx).await?;
    query!("nébuleuse");
    check!(o, o.position() == (0, 0));
    toggle!();
    check!(o, o.position() == (1, 1));
    capture("tc", mode, id, "open", cx).await?;
    view.update(cx, |w, cx| {
        let t = &mut w.tabs[w.active].thread;
        t.toggle_result(uuid::Uuid::new_v4(), true, cx);
        t.toggle_result(card, false, cx);
    })?;
    query!("modifié");
    check!(o, o.position() == (0, 0));
    query!("nébuleuse");
    check!(o, o.position() == (1, 1));
    toggle!();
    check!(o, o.position() == (0, 0));
    query!("invisible17");
    check!(o, o.position() == (0, 0));
    query!("Refusé");
    check!(o, o.position() == (1, 1));
    capture("tc", mode, id, "denied", cx).await?;
    query!("solstice21");
    check!(o, o.position() == (0, 0));
    view.update(cx, |w, cx| {
        let t = &mut w.tabs[w.active].thread;
        let denied = t.activity[1].id;
        t.toggle_result(denied, false, cx);
        TARGET.set(Some(t.activity[2].id));
    })?;
    query!("grep");
    check!(o, o.position() == (1, 1));
    toggle!();
    query!("solstice21");
    check!(o, o.position() == (1, 1));
    capture("tc", mode, id, "grep", cx).await?;
    query!("###");
    check!(o, o.position() == (0, 0));
    key!("escape");
    key!("end");
    check!(o, o.list.logical_scroll_top().item_ix > 2);
    key!("shift-pageup");
    check!(o, o.list.logical_scroll_top().item_ix == 2);
    key!("shift-pageup");
    check!(o, o.list.logical_scroll_top().item_ix == 0);
    key!("shift-pagedown");
    check!(o, o.list.logical_scroll_top().item_ix == 2);
    key!("escape");
    view.update(cx, |w, cx| -> Result<()> {
        let t = &w.tabs[w.active].thread;
        ensure!(t.activity[2].open && !t.activity[1].open);
        w.ask_agent("Résume en une phrase.".into(), false, cx)?;
        let t = &mut w.tabs[w.active].thread;
        t.toggle_result(card, false, cx);
        ensure!(t.output.is_none() && t.activity.is_empty() && t.links.is_empty());
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    TARGET.set(None);
    Ok(())
}
