use super::semantic_smoke::pause;
use super::task_smoke::{capture, confirm};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
use notebook::{Op, State};
use zed_actions::notebook as action;
type View = WeakEntity<Workspace>;
type Cx = AsyncWindowContext;
async fn wait(view: &View, cx: &mut Cx, ready: impl Fn(&State) -> bool) -> Result<()> {
    for _ in 0..250 {
        pause(cx, 65).await;
        if view.read_with(cx, |w, _| {
            w.tabs
                .get(w.active)
                .and_then(|t| t.notebook.as_ref())
                .is_some_and(&ready)
        })? {
            return Ok(());
        }
    }
    anyhow::bail!(
        "Notebook {:?}",
        view.read_with(cx, |w, _| (
            w.notice.clone(),
            w.tabs
                .get(w.active)
                .and_then(|t| t.notebook.as_ref())
                .map(|n| (
                    n.index,
                    n.status.clone(),
                    n.book.cells().len(),
                    n.edit.is_some()
                ))
        ))?
    )
}
async fn edit(view: &View, text: &'static str, cx: &mut Cx) -> Result<()> {
    picker_keystroke(view, "enter", cx).await?;
    pause(cx, 200).await;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        let n = w.tabs[w.active].notebook.as_ref().unwrap();
        let e = &n.edit.as_ref().context("cell editor")?.editor;
        ensure!(e.focus_handle(cx).contains_focused(win, cx), "Cell focus");
        e.update(cx, |ed, cx| ed.set_text(text, win, cx));
        Ok(())
    })??;
    pause(cx, 160).await;
    wait(view, cx, |n| {
        n.book.source(n.index).as_deref() == Some(text)
    })
    .await
}
pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("SFTP")?
            };
            w.open_project(Project::Server(remote), win, cx)
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    macro_rules! key {
        ($s:literal) => {{
            picker_keystroke(view, $s, cx).await?;
            pause(cx, 160).await;
        }};
    }
    macro_rules! action {
        ($a:ident) => {{
            view.update_in(cx, |_, win, cx| {
                win.dispatch_action(Box::new(action::$a), cx)
            })?;
            pause(cx, 200).await;
        }};
    }
    macro_rules! op {
        ($a:expr) => {{
            view.update_in(cx, |w, win, cx| w.notebook_op($a, win, cx))?;
            pause(cx, 180).await;
        }};
    }
    macro_rules! check {
        ($n:ident,$v:expr) => {{
            view.read_with(cx, |w, _| -> Result<()> {
                let t = w.tabs.get(w.active).context("tab")?;
                let $n = t.notebook.as_ref().context("notebook")?;
                ensure!(
                    $v,
                    "{} · i={} / {} · {} · {}",
                    stringify!($v),
                    $n.index,
                    $n.book.cells().len(),
                    $n.status,
                    w.notice
                );
                Ok(())
            })??;
        }};
    }
    macro_rules! open {
        () => {{
            view.update_in(cx, |w, win, cx| {
                w.choose("demo.ipynb".into(), false, win, cx)
            })?;
            wait_for_storage(view, cx).await?;
            pause(cx, 430).await;
            check!(n, !n.raw && n.book.cells().len() == 3);
        }};
    }
    open!();
    capture("nb", mode, id, "start", cx).await?;
    confirm(view, cx).await?;
    pause(cx, 220).await;
    check!(n, n.menu);
    capture("nb", mode, id, "menu", cx).await?;
    confirm(view, cx).await?;
    pause(cx, 200).await;
    op!(Op::Raw);
    action!(OpenNotebook);
    check!(n, !n.raw);
    key!("cmd-m");
    check!(n, n.index == 1 && n.book.cells().len() == 4);
    key!("alt-up");
    check!(n, n.index == 0 && n.book.cells()[0]["cell_type"] == "code");
    key!("alt-down");
    key!("backspace");
    key!("cmd-shift-m");
    check!(
        n,
        n.book.cells()[n.index]["cell_type"] == "markdown" && n.book.cells().len() == 4
    );
    key!("backspace");
    key!("cmd-z");
    check!(n, n.book.cells().len() == 4);
    key!("cmd-shift-z");
    check!(n, n.book.cells().len() == 3);
    key!("down");
    key!("up");
    key!("down");
    check!(n, n.index == 2);
    edit(view, "x + 2", cx).await?;
    capture("nb", mode, id, "edit", cx).await?;
    key!("escape");
    check!(n, n.edit.is_none());
    key!("cmd-shift-enter");
    if mode == "mac" {
        wait(view, cx, |n| !n.busy).await?;
        check!(
            n,
            n.book.cells()[2]["outputs"][0]["data"]["text/plain"] == "42"
        );
        capture("nb", mode, id, "result", cx).await?;
        action!(ClearOutputs);
        check!(n, n.book.cells()[2]["outputs"] == serde_json::json!([]));
        key!("shift-enter");
        wait(view, cx, |n| !n.busy).await?;
        check!(
            n,
            n.index == 3 && n.book.cells()[2]["outputs"][0]["data"]["text/plain"] == "42"
        );
        edit(view, "import time\ntime.sleep(60)", cx).await?;
        key!("escape");
        key!("cmd-enter");
        wait(view, cx, |n| n.status.starts_with("Calcul ·")).await?;
        key!("ctrl-c");
        wait(view, cx, |n| !n.busy).await?;
        check!(n, n.status.contains("interrompu"));
        edit(view, "import time\ntime.sleep(1.5)\nprint('ancien')", cx).await?;
        key!("escape");
        key!("cmd-enter");
        wait(view, cx, |n| n.running).await?;
        key!("backspace");
        wait(view, cx, |n| !n.busy).await?;
        check!(n, n.status.contains("ignorés") && n.book.cells().len() == 3);
        key!("cmd-m");
        edit(
            view,
            "from IPython.display import Image\nImage(filename='logo.png')",
            cx,
        )
        .await?;
        key!("cmd-enter");
        wait(view, cx, |n| !n.busy).await?;
        check!(n, n.image.is_some());
        capture("nb", mode, id, "png", cx).await?;
        key!("backspace");
        key!("cmd-shift-r");
        wait(view, cx, |n| !n.busy).await?;
        check!(n, n.status.contains("réinitialisé"));
        key!("cmd-enter");
        wait(view, cx, |n| !n.busy).await?;
        check!(n, n.book.cells()[2]["outputs"][0]["ename"] == "NameError");
        key!("cmd-shift-enter");
        wait(view, cx, |n| !n.busy).await?;
        op!(Op::Control("shutdown"));
        wait(view, cx, |n| n.id.is_none()).await?;
    } else {
        check!(n, n.id.is_none() && !n.busy);
        ensure!(view.read_with(cx, |w, _| w.error && w.notice.contains("Ce Mac"))?);
    }
    view.update_in(cx, |w, win, cx| w.save(win, cx))?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(!w.tabs[w.active].dirty, "save {}", w.notice);
        w.close(w.active, win, cx);
        Ok(())
    })??;
    pause(cx, 200).await;
    open!();
    check!(n, n.book.source(2).as_deref() == Some("x + 2"));
    if mode == "mac" {
        check!(
            n,
            n.book.cells()[2]["outputs"][0]["data"]["text/plain"] == "42"
        );
    }
    capture("nb", mode, id, "reopen", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.present(Form::File, win, cx);
        w.input
            .update(cx, |editor, cx| editor.set_text("nouveau.ipynb", win, cx));
        w.submit(win, cx);
    })?;
    wait_for_storage(view, cx).await?;
    pause(cx, 300).await;
    check!(
        n,
        n.book.cells().len() == 1 && n.book.source(0).as_deref() == Some("") && !n.raw
    );
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].path == "nouveau.ipynb"
            && !w.tabs[w.active].dirty)?
    );
    Ok(())
}
