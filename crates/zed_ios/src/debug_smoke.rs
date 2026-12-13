use super::semantic_smoke::{open, pause};
use super::task_smoke::{capture, confirm};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
type View = WeakEntity<Workspace>;
type Cx = AsyncWindowContext;

async fn wait(view: &View, cx: &mut Cx, ready: impl Fn(&debug::State) -> bool) -> Result<()> {
    for _ in 0..300 {
        pause(cx, 65).await;
        if view.read_with(cx, |w, _| ready(&w.debug))? {
            pause(cx, 160).await;
            return Ok(());
        }
        if view.read_with(cx, |w, _| w.debug.failed)? {
            break;
        }
    }
    anyhow::bail!(
        "LLDB timeout {:?}",
        view.read_with(cx, |w, _| (
            w.panel == Panel::Debug,
            w.debug.message.clone(),
            w.debug.epoch,
            w.debug.output.clone()
        ))?
    )
}
pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, window, cx| -> Result<()> {
        if mode != "local" {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("SFTP")?
            };
            w.open_project(Project::Server(remote), window, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    open(view, "demo.c", |_, _, _| {}, cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.jump(finder::Position::Cursor(11, 1), win, cx)
    })?;
    pause(cx, 250).await;
    picker_keystroke(view, "f9", cx).await?;
    picker_keystroke(view, "f4", cx).await?;
    wait(view, cx, |d| d.id.is_none() && d.choices.len() == 1).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let d = &w.debug;
        ensure!(
            w.panel == Panel::Debug
                && d.ready == (mode == "mac")
                && d.choices[0].name == "Calcul"
                && d.choices[0].launch.is_some(),
            "Invalid scenario {} {}",
            d.message,
            d.choices[0].detail
        );
        ensure!(
            d.points.get("demo.c").is_some_and(|p| p.contains(&11)),
            "F9 {:?}",
            d.points
        );
        Ok(())
    })??;
    if mode != "mac" {
        view.update_in(cx, |w, _, cx| {
            w.debug_start(0, cx);
            assert!(w.debug.tx.is_none())
        })?;
        return Ok(());
    }
    capture("debug", mode, id, "list", cx).await?;
    confirm(view, cx).await?;
    wait(view, cx, |d| {
        d.snapshot.as_ref().is_some_and(|s| {
            s.location()
                .is_some_and(|f| f.line == 11 && f.path == "demo.c")
                && s.variables
                    .iter()
                    .any(|v| v.name == "input" && v.value == "40")
        })
    })
    .await?;
    capture("debug", mode, id, "paused", cx).await?;
    picker_keystroke(view, "f11", cx).await?;
    wait(view, cx, |d| {
        d.snapshot
            .as_ref()
            .is_some_and(|s| s.frames[0].name == "plus" && s.frames[1].name == "main")
    })
    .await?;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(debugger::FocusFrames), cx)
    })?;
    wait(view, cx, |d| d.tab == debug::Tab::Stack).await?;
    capture("debug", mode, id, "stack", cx).await?;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(debugger::ToggleThreadPicker), cx)
    })?;
    wait(view, cx, |d| {
        d.tab == debug::Tab::Threads
            && d.snapshot
                .as_ref()
                .is_some_and(|s| s.threads.iter().any(|t| t.id == s.thread))
    })
    .await?;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(debugger::FocusVariables), cx)
    })?;
    wait(view, cx, |d| d.tab == debug::Tab::Locals).await?;
    picker_keystroke(view, "f10", cx).await?;
    wait(view, cx, |d| {
        d.epoch >= 3
            && d.snapshot.as_ref().is_some_and(|s| {
                s.variables
                    .iter()
                    .any(|v| v.name == "delta" && v.value == "2")
            })
    })
    .await?;
    picker_keystroke(view, "shift-f11", cx).await?;
    wait(view, cx, |d| d.epoch >= 4 && d.snapshot.is_some()).await?;
    if view.read_with(cx, |w, _| {
        w.debug.snapshot.as_ref().unwrap().frames[0].line == 11
    })? {
        picker_keystroke(view, "f10", cx).await?;
        wait(view, cx, |d| d.epoch >= 5 && d.snapshot.is_some()).await?;
    }
    wait(view, cx, |d| {
        d.snapshot.as_ref().is_some_and(|s| {
            s.variables
                .iter()
                .any(|v| v.name == "total" && v.value == "42")
        })
    })
    .await?;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(debugger::FocusBreakpointList), cx)
    })?;
    wait(view, cx, |d| d.tab == debug::Tab::Points).await?;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(debugger::ClearAllBreakpoints), cx)
    })?;
    wait(view, cx, |d| {
        d.points.is_empty() && d.message == "Points d’arrêt actualisés"
    })
    .await?;
    view.update_in(cx, |_, win, cx| {
        win.dispatch_action(Box::new(debugger::FocusConsole), cx)
    })?;
    wait(view, cx, |d| d.tab == debug::Tab::Console).await?;
    picker_keystroke(view, "f5", cx).await?;
    wait(view, cx, |d| {
        d.id.is_none() && d.message == "Terminé · code 0" && d.output.contains("Total = 42")
    })
    .await?;
    capture("debug", mode, id, "output", cx).await?;
    Ok(())
}
