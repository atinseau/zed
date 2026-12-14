use super::semantic_smoke::{open, pause};
use super::task_smoke::{capture, confirm};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
use zed_actions::repl as action;
type View = WeakEntity<Workspace>;
type Cx = AsyncWindowContext;

async fn wait(view: &View, cx: &mut Cx, ready: impl Fn(&repl::State) -> bool) -> Result<()> {
    for _ in 0..340 {
        pause(cx, 65).await;
        if view.read_with(cx, |w, _| ready(&w.repl))? {
            pause(cx, 200).await;
            return Ok(());
        }
        if view.read_with(cx, |w, _| w.repl.failed && !w.repl.busy)? {
            break;
        }
    }
    anyhow::bail!(
        "Jupyter {:?}",
        view.read_with(cx, |w, _| (
            w.repl.message.clone(),
            w.repl
                .history
                .front()
                .map(|c| (c.line, c.text.clone(), c.block.is_some()))
        ))?
    )
}
async fn at(view: &View, line: u32, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.jump(finder::Position::Cursor(line, 1), win, cx)
    })?;
    pause(cx, 140).await;
    picker_keystroke(view, "ctrl-alt-enter", cx).await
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
    let (editor, _) = open(view, "notes.py", |_, _, _| {}, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.jump(finder::Position::Lines(1, 2), win, cx)
    })?;
    pause(cx, 200).await;
    picker_keystroke(view, "ctrl-shift-enter", cx).await?;
    if mode != "mac" {
        wait(view, cx, |r| r.id.is_none() && r.failed && !r.busy).await?;
        return Ok(());
    }
    wait(view, cx, |r| {
        !r.busy
            && r.history
                .front()
                .is_some_and(|c| c.text == "été\n" && c.block.is_some())
    })
    .await?;
    ensure!(
        view.read_with(cx, |w, cx| w.debug_line(cx).unwrap().1 == 3)?,
        "selection advance"
    );
    confirm(view, cx).await?;
    wait(view, cx, |r| {
        !r.busy && r.history.front().is_some_and(|c| c.line == 3)
    })
    .await?;
    ensure!(
        view.read_with(cx, |w, cx| w.debug_line(cx).unwrap().1 == 5)?,
        "cell advance"
    );
    picker_keystroke(view, "ctrl-alt-enter", cx).await?;
    wait(view, cx, |r| {
        !r.busy
            && r.history
                .front()
                .is_some_and(|c| c.text == "42\n" && c.block.is_some())
    })
    .await?;
    ensure!(
        view.read_with(cx, |w, cx| w.debug_line(cx).unwrap().1 == 5)?,
        "in place"
    );
    capture("repl", mode, id, "result", cx).await?;
    view.update_in(cx, |w, win, cx| w.toggle(Panel::Repl, win, cx))?;
    pause(cx, 400).await;
    capture("repl", mode, id, "inline", cx).await?;
    macro_rules! action {
        ($a:ident) => {{
            view.update_in(cx, |_, win, cx| {
                win.dispatch_action(Box::new(action::$a), cx)
            })?;
            pause(cx, 240).await;
        }};
    }
    action!(Sessions);
    ensure!(
        view.read_with(cx, |w, _| w.panel == Panel::Repl
            && (w.compact_panel || w.sidebar))?,
        "sessions"
    );
    action!(ClearCurrentOutput);
    ensure!(
        view.read_with(cx, |w, _| w.repl.history.len() == 2)?,
        "clear current"
    );
    at(view, 7, cx).await?;
    wait(view, cx, |r| r.running).await?;
    action!(Interrupt);
    wait(view, cx, |r| {
        !r.busy
            && r.history
                .front()
                .is_some_and(|c| c.text.contains("KeyboardInterrupt"))
    })
    .await?;
    capture("repl", mode, id, "interrupt", cx).await?;
    at(view, 10, cx).await?;
    wait(view, cx, |r| {
        !r.busy && r.history.front().is_some_and(|c| c.text == "40\n")
    })
    .await?;
    at(view, 16, cx).await?;
    wait(view, cx, |r| {
        !r.busy
            && r.history
                .front()
                .is_some_and(|c| c.image.is_some() && c.block.is_some())
    })
    .await?;
    capture("repl", mode, id, "image", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.toggle(Panel::Repl, win, cx);
        w.jump(finder::Position::Cursor(18, 1), win, cx)
    })?;
    pause(cx, 480).await;
    capture("repl", mode, id, "png", cx).await?;
    at(view, 12, cx).await?;
    wait(view, cx, |r| r.running).await?;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |ed, cx| {
            let text = ed.text(cx).replace("ancien", "modifié");
            ed.set_text(text, window, cx);
        })
    })?;
    wait(view, cx, |r| {
        !r.busy
            && r.history
                .front()
                .is_some_and(|c| c.text == "ancien\n" && c.block.is_none())
    })
    .await?;
    action!(ClearOutputs);
    ensure!(
        view.read_with(cx, |w, _| w.repl.history.is_empty())?,
        "clear"
    );
    action!(Restart);
    wait(view, cx, |r| !r.active && !r.busy).await?;
    at(view, 10, cx).await?;
    wait(view, cx, |r| {
        !r.busy
            && r.history
                .front()
                .is_some_and(|c| c.text.contains("NameError"))
    })
    .await?;
    capture("repl", mode, id, "restart", cx).await?;
    action!(Shutdown);
    wait(view, cx, |r| r.id.is_none() && !r.active && !r.busy).await
}
