use super::agent_diagnostics_smoke::tap;
use super::context_smoke::key;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use editor::ToOffset;
use gpui::{AsyncWindowContext as Cx, WeakEntity};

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
async fn expect(view: &View, method: Method, names: &[&str], cx: &mut Cx) -> Result<()> {
    for _ in 0..320 {
        pause(cx, 50).await;
        if view.read_with(cx, |w, _| w.symbols.as_ref().is_some_and(|s| !s.pending))? {
            break;
        }
    }
    view.read_with(cx, |w, _| -> Result<()> {
        let picker = w.symbols.as_ref().context("hiérarchie absente")?;
        let labels = picker
            .rows
            .iter()
            .map(|r| r.label.as_ref())
            .collect::<Vec<&str>>();
        ensure!(
            !picker.pending
                && picker.message.is_empty()
                && picker
                    .lookup
                    .as_ref()
                    .is_some_and(|l| l.method == method && l.report.is_some())
                && labels == names,
            "{} · {:?} · {} · en attente {}",
            method.caption(),
            labels,
            picker.message,
            picker.pending
        );
        Ok(())
    })??;
    pause(cx, 160).await;
    Ok(())
}

fn place(editor: &mut Editor, win: &mut Window, cx: &mut Context<Editor>) {
    let text = editor.text(cx);
    if let Some(at) = text.find("function ").map(|i| i + 10) {
        let at = text[..at].encode_utf16().count();
        editor.set_selected_text_range(at..at, win, cx);
    }
}

async fn chord(view: &View, second: &'static str, cx: &mut Cx) -> Result<()> {
    picker_keystroke(view, "cmd-k", cx).await?;
    picker_keystroke(view, second, cx).await?;
    pause(cx, 190).await;
    Ok(())
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_CALLS_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        if mode == "local" {
            w.execute(String::new(), Operation::List, win, cx)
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
    let (main, _) = open(view, "service.ts", place, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        for method in [Method::IncomingCalls, Method::OutgoingCalls] {
            w.present(Form::ActionFilter, win, cx);
            w.input
                .update(cx, |e, cx| e.set_text(method.command(), win, cx));
            let found = w
                .action_rows(cx)
                .iter()
                .any(|(_, a)| matches!(a,view::PanelAction::File(key) if *key==method.command()));
            ensure!(
                found == (mode == "mac"),
                "palette {} · {mode}",
                method.caption()
            );
            w.dismiss(win, cx);
        }
        w.sidebar = false;
        w.compact_panel = false;
        w.focus(win, cx);
        Ok(())
    })??;
    pause(cx, 180).await;
    ensure!(
        view.update_in(cx, |w, win, cx| w.accepts_editor_commands(win, cx))?,
        "éditeur masqué"
    );
    if mode != "mac" {
        view.update_in(cx, |_, win, cx| {
            win.dispatch_action(Box::new(zed_actions::ShowIncomingCalls), cx)
        })?;
        pause(cx, 240).await;
        ensure!(view.read_with(cx, |w, _| w.symbols.is_none()
            && w.navigation_server().is_none())?);
        eprintln!("ZED_CALLS_OK {mode} · unpaired · no request");
        return Ok(());
    }
    let incoming = Method::IncomingCalls;
    let outgoing = Method::OutgoingCalls;
    chord(view, "cmd-h", cx).await?;
    expect(view, incoming, &["facture · 2 appels", "solde"], cx).await?;
    capture("ch", mode, id, "incoming", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.input.update(cx, |e, cx| e.set_text("facture", win, cx))
    })?;
    pause(cx, 190).await;
    expect(view, incoming, &["facture · 2 appels"], cx).await?;
    chord(view, "right", cx).await?;
    expect(view, incoming, &["panier"], cx).await?;
    capture("ch", mode, id, "child", cx).await?;
    tap(view, "calls-reverse", cx).await?;
    expect(view, outgoing, &["total · 2 appels"], cx).await?;
    capture("ch", mode, id, "outgoing", cx).await?;
    tap(view, "calls-child", cx).await?;
    expect(view, outgoing, &[], cx).await?;
    tap(view, "calls-back", cx).await?;
    expect(view, outgoing, &["total · 2 appels"], cx).await?;
    chord(view, "cmd-h", cx).await?;
    expect(view, incoming, &["panier"], cx).await?;
    chord(view, "left", cx).await?;
    expect(view, incoming, &["facture · 2 appels"], cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w.input.read(cx).text(cx) == "facture")?,
        "filtre perdu"
    );
    PAIR.set(None);
    key(view, "cmd-enter", cx).await?;
    wait_for_storage(view, cx).await?;
    let client = view.read_with(cx, |w, cx| -> Result<_> {
        let tab = w.tabs.get(w.active).context("destination")?;
        ensure!(
            w.symbols.is_none()
                && tab.path == "client.ts"
                && w.split
                    .as_ref()
                    .is_some_and(|s| s.other == main.entity_id()),
            "volet · {} · {}",
            tab.path,
            w.notice
        );
        ensure!(
            tab.editor.read(cx).text(cx).find("total(10)") == Some(cursor(w, cx)),
            "site UTF-8"
        );
        Ok(tab.editor.clone())
    })??;
    super::entry_open_smoke::visible_pair(view, mode, "calls", cx).await?;
    capture("ch", mode, id, "split", cx).await?;
    let original = client.read_with(cx, |e, cx| e.text(cx));
    let draft = format!("// Brouillon 🦀\n{original}").replace("total(20)", "0");
    view.update_in(cx, |_, win, cx| {
        client.update(cx, |e, cx| {
            e.set_text(draft.clone(), win, cx);
            place(e, win, cx)
        });
        win.focus(&client.focus_handle(cx), cx);
    })?;
    pause(cx, 240).await;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(zed_actions::ShowOutgoingCalls), cx)
    })?;
    expect(view, outgoing, &["total"], cx).await?;
    capture("ch", mode, id, "draft", cx).await?;
    key(view, "enter", cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w.symbols.is_none()
            && w.tabs[w.active].editor == client
            && Some(cursor(w, cx)) == draft.find("total(10)")
            && w.tabs[w.active].dirty)?,
        "site du brouillon"
    );
    view.update_in(cx, |_, win, cx| {
        client.update(cx, |editor, cx| place(editor, win, cx));
        win.focus(&client.focus_handle(cx), cx);
    })?;
    pause(cx, 180).await;
    view.update_in(cx, |w, win, cx| {
        w.navigate_symbol(outgoing, win, cx);
        client.update(cx, |e, cx| {
            e.set_text(format!("// changement\n{draft}"), win, cx)
        })
    })?;
    for _ in 0..320 {
        pause(cx, 50).await;
        if view.read_with(cx, |w, _| w.symbols.as_ref().is_some_and(|s| !s.pending))? {
            break;
        }
    }
    ensure!(
        view.read_with(cx, |w, _| w
            .symbols
            .as_ref()
            .is_some_and(|s| s.message.contains("modifié") && s.rows.is_empty()))?,
        "réponse périmée"
    );
    key(view, "escape", cx).await?;
    eprintln!(
        "ZED_CALLS_OK mac · GPUI · touch · palette · two sites · child · reverse · parent · filter · adjacent · draft · stale · UTF-8"
    );
    Ok(())
}
