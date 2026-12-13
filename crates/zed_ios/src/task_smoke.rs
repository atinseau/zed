use super::semantic_smoke::{open, pause, press};
use super::*;
use editor::ToOffset;
use gpui::{AsyncWindowContext, WeakEntity};
type View = WeakEntity<Workspace>;
type Cx = AsyncWindowContext;
type Point = std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>;
thread_local! {
    static CONFIRM:Point=const {std::cell::Cell::new(None)};
    static LOCATION:Point=const {std::cell::Cell::new(None)};
}
pub(in crate::ios) fn mark(row: gpui::Div, location: bool) -> gpui::Div {
    row.on_children_prepainted(move |children, _, _| {
        let position = children.last().map(|b| b.center());
        if location {
            LOCATION.set(position);
        } else {
            CONFIRM.set(position);
        }
    })
}
async fn wait(view: &View, cx: &mut Cx, ready: impl Fn(&Workspace) -> bool) -> Result<()> {
    for _ in 0..180 {
        pause(cx, 60).await;
        if view.read_with(cx, |w, _| ready(w))? {
            pause(cx, 170).await;
            return Ok(());
        }
    }
    anyhow::bail!(
        "Task timeout {:?}",
        view.read_with(cx, |w, _| (
            w.panel == Panel::Tasks,
            w.jobs.message.clone(),
            w.jobs.text.clone(),
            w.jobs.choices.len(),
            w.jobs.selected.is_some()
        ))?
    )
}
// Hold the current UI until simctl has actually written its screenshot.
// A fixed delay races the next tap on a busy host with multiple simulators.
pub(super) async fn capture(
    kind: &str,
    mode: &str,
    id: uuid::Uuid,
    name: &str,
    cx: &mut Cx,
) -> Result<()> {
    if mode != "mac" {
        return Ok(());
    }
    let path = storage::data().join(format!("qa-{kind}-{name}-{id}.ok"));
    storage::atomic(&path, b"ready")?;
    for _ in 0..200 {
        pause(cx, 50).await;
        if !path.try_exists()? {
            return Ok(());
        }
    }
    anyhow::bail!("Capture non confirmée {name}")
}

pub(super) async fn confirm(view: &View, cx: &mut Cx) -> Result<()> {
    let p = CONFIRM.take().context("missing task confirmation")?;
    press(view, p.x.into(), p.y.into(), cx).await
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
    let (source, _) = open(view, "source.py", |_, _, _| {}, cx).await?;
    view.update_in(cx, |_, window, cx| {
        source.update(cx, |e, cx| {
            if mode == "mac" {
                e.set_text("def extra():\n    return 42\n", window, cx);
            }
            e.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges([editor::MultiBufferOffset(4)..editor::MultiBufferOffset(9)])
            });
        });
    })?;
    pause(cx, 350).await;
    picker_keystroke(view, "cmd-shift-r", cx).await?;
    wait(view, cx, |w| w.panel == Panel::Tasks && w.jobs.id.is_none()).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let list = &w.jobs.choices;
        ensure!(list.len() == 3, "catalog {} {}", list.len(), w.jobs.message);
        ensure!(
            list[0].label == "Vérifier source.py" && list[2].label == "Symbole extra",
            "context {} {}",
            list[0].label,
            list[2].label
        );
        ensure!(list[0].disabled.is_some() == (mode != "mac"));
        Ok(())
    })??;
    capture("task", mode, id, "list", cx).await?;
    press(view, 108., 143., cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .jobs
            .selected
            .as_ref()
            .is_some_and(|c| c.label == "Vérifier source.py"))?,
        "task tap"
    );
    if mode != "mac" {
        view.update(cx, |w, cx| w.run_job(cx))?;
        ensure!(view.read_with(cx, |w, _| w.jobs.last.is_none() && w.jobs.id.is_none())?);
        return Ok(());
    }
    capture("task", mode, id, "confirm", cx).await?;
    confirm(view, cx).await?;
    wait(view, cx, |w| w.jobs.id.is_none() && w.jobs.last.is_some()).await?;
    capture("task", mode, id, "output", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.jobs.message == "Échec · code 7"
                && w.jobs.text.contains("source.py:1:5 Été 🍎")
                && w.jobs.text.contains("cible.py:2:3"),
            "first {} {:?}",
            w.jobs.message,
            w.jobs.text
        );
        Ok(())
    })??;
    let p = LOCATION.take().context("missing task location")?;
    press(view, p.x.into(), p.y.into(), cx).await?;
    wait_for_storage(view, cx).await?;
    pause(cx, 300).await;
    view.read_with(cx, |w, cx| -> Result<()> {
        let tab = &w.tabs[w.active];
        let editor = tab.editor.read(cx);
        let cursor = editor
            .selections
            .newest_anchor()
            .head()
            .to_offset(&editor.buffer().read(cx).read(cx))
            .0;
        ensure!(
            tab.path == "cible.py" && cursor == 6,
            "{} cursor {cursor}",
            tab.path
        );
        Ok(())
    })??;
    picker_keystroke(view, "cmd-alt-r", cx).await?;
    wait(view, cx, |w| w.jobs.selected.is_some()).await?;
    confirm(view, cx).await?;
    wait(view, cx, |w| {
        w.jobs.id.is_none() && w.jobs.message == "Terminée · code 0"
    })
    .await?;
    ensure!(view.read_with(cx, |w, _| w.jobs.text.contains("source.py:1:5 Été 🍎"))?);
    view.update_in(cx, |w, window, cx| {
        w.open_jobs(
            &zed_actions::Spawn::ByTag {
                task_tag: "watch".into(),
                reveal_target: None,
            },
            window,
            cx,
        )
    })?;
    wait(view, cx, |w| {
        w.jobs.id.is_none() && w.jobs.selected.is_some()
    })
    .await?;
    confirm(view, cx).await?;
    wait(view, cx, |w| {
        w.jobs.id.is_some() && w.jobs.text.contains("En attente")
    })
    .await?;
    capture("task", mode, id, "running", cx).await?;
    press(view, 329., 67., cx).await?;
    wait(view, cx, |w| {
        w.jobs.id.is_none() && w.jobs.message == "Tâche arrêtée"
    })
    .await?;
    Ok(())
}
