use super::semantic_smoke::{open, pause};
use super::task_smoke::{capture, confirm};
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
type View = WeakEntity<Workspace>;
type Cx = AsyncWindowContext;

async fn wait(view: &View, cx: &mut Cx, ready: impl Fn(&Workspace) -> bool) -> Result<()> {
    for _ in 0..250 {
        pause(cx, 60).await;
        if view.read_with(cx, |w, _| ready(w))? {
            pause(cx, 180).await;
            return Ok(());
        }
    }
    anyhow::bail!(
        "Python timeout {:?}",
        view.read_with(cx, |w, _| (
            w.panel == Panel::Environments,
            w.environments.message.clone(),
            w.environments.choices.clone(),
            w.python_environment(),
            w.jobs.message.clone(),
            w.jobs.text.clone()
        ))?
    )
}
async fn show(view: &View, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.compact_panel = false;
        w.sidebar = false;
        w.focus(win, cx);
        cx.notify()
    })?;
    pause(cx, 300).await;
    picker_keystroke(view, "ctrl-alt-p", cx).await?;
    wait(view, cx, |w| {
        w.panel == Panel::Environments && w.environments.pending.is_none()
    })
    .await
}
async fn diagnostics(view: &View, broken: bool, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.navigate_symbol(Method::Diagnostics, win, cx)
    })?;
    wait_symbols(view, cx, "").await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let panel = w.symbols.as_ref().context("Diagnostics")?;
        ensure!(
            panel.lookup.as_ref().is_some_and(|p| p.report.is_some()),
            "{}",
            panel.message
        );
        ensure!(
            panel
                .rows
                .iter()
                .any(|r| r.label.contains("reportAssignmentType"))
                == broken
                && !panel
                    .rows
                    .iter()
                    .any(|r| r.label.contains("reportMissingImports")),
            "Python diagnostics {:?}",
            panel.rows.iter().map(|r| &r.label).collect::<Vec<_>>()
        );
        Ok(())
    })??;
    if broken {
        capture("env", "mac", id, "diagnostics", cx).await?
    }
    view.update_in(cx, |w, win, cx| w.dismiss(win, cx))?;
    pause(cx, 250).await;
    Ok(())
}
async fn run_task(view: &View, expected: &str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| {
        w.open_jobs(
            &zed_actions::Spawn::ByName {
                task_name: "Mesurer avec Python".into(),
                reveal_target: None,
            },
            win,
            cx,
        )
    })?;
    wait(view, cx, |w| {
        w.jobs.id.is_none() && w.jobs.selected.is_some()
    })
    .await?;
    confirm(view, cx).await?;
    wait(view, cx, |w| w.jobs.id.is_none() && w.jobs.last.is_some()).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            !w.jobs.failed && w.jobs.text.trim() == expected,
            "{} {:?}",
            w.jobs.message,
            w.jobs.text
        );
        Ok(())
    })??;
    Ok(())
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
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
    open(view, "main.py", |_, _, _| {}, cx).await?;
    show(view, cx).await?;
    if mode == "resume" {
        wait(view, cx, |w| {
            w.python_environment()
                .is_some_and(|s| s.directory == "outils/texte")
                && w.environments.choices.len() == 2
        })
        .await?;
        run_task(view, "bleu", cx).await?;
        show(view, cx).await?;
        picker_keystroke(view, "backspace", cx).await?;
        wait(view, cx, |w| {
            w.python_environment().is_none()
                && w.jobs.last.is_none()
                && w.custom_environments().is_empty()
                && w.environments.choices.len() == 1
        })
        .await?;
        return Ok(());
    }
    if mode != "mac" {
        ensure!(view.read_with(cx, |w, _| !w.environments.available
            && w.environments.choices.is_empty()
            && w.python_environment().is_none())?);
        return Ok(());
    }
    wait(view, cx, |w| {
        w.environments.choices.len() == 1 && w.python_environment().is_none()
    })
    .await?;
    confirm(view, cx).await?;
    wait(view, cx, |w| {
        w.python_environment()
            .is_some_and(|s| s.directory == ".venv")
    })
    .await?;
    capture("env", mode, id, "number", cx).await?;
    diagnostics(view, false, id, cx).await?;
    run_task(view, "42", cx).await?;
    show(view, cx).await?;
    picker_keystroke(view, "cmd-shift-a", cx).await?;
    wait(view, cx, |w| matches!(w.form, Some(Form::AddToolchain))).await?;
    view.update_in(cx, |w, win, cx| {
        w.input
            .update(cx, |e, cx| e.set_text("outils/texte/bin/python", win, cx));
        w.submit(win, cx);
    })?;
    wait(view, cx, |w| {
        w.python_environment()
            .is_some_and(|s| s.directory == "outils/texte")
            && w.environments.choices.len() == 2
            && w.jobs.last.is_none()
    })
    .await?;
    capture("env", mode, id, "text", cx).await?;
    diagnostics(view, true, id, cx).await?;
    run_task(view, "bleu", cx).await?;
    capture("env", mode, id, "output", cx).await?;
    show(view, cx).await?;
    confirm(view, cx).await?;
    wait(view, cx, |w| {
        w.python_environment()
            .is_some_and(|s| s.directory == ".venv")
    })
    .await?;
    ensure!(
        view.read_with(cx, |w, cx| w.tabs[w.active]
            .buffer
            .read(cx)
            .buffer_diagnostics(None)
            .is_empty())?,
        "stale diagnostics"
    );
    diagnostics(view, false, id, cx).await?;
    show(view, cx).await?;
    picker_keystroke(view, "down", cx).await?;
    picker_keystroke(view, "enter", cx).await?;
    wait(view, cx, |w| {
        w.python_environment()
            .is_some_and(|s| s.directory == "outils/texte")
    })
    .await?;
    pause(cx, 450).await;
    Ok(())
}
