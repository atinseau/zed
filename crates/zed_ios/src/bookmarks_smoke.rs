use super::agent_diagnostics_smoke::tap;
use super::semantic_smoke::{open, pause};
use super::task_smoke::capture;
use super::*;
use editor::{MultiBufferOffset, SelectionEffects, ToOffset, scroll::Autoscroll};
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

async fn send(view: &View, action: impl gpui::Action, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.accepts_editor_commands(win, cx),
            "Focus · {} · {}",
            action.name(),
            w.notice
        );
        win.dispatch_action(Box::new(action), cx);
        Ok(())
    })??;
    pause(cx, 220).await;
    Ok(())
}
async fn marks(view: &View, count: usize, cx: &mut Cx) -> Result<()> {
    for _ in 0..100 {
        pause(cx, 60).await;
        if view.read_with(cx, |w, _| {
            w.symbols
                .as_ref()
                .is_some_and(|s| !s.pending && s.rows.len() == count)
        })? {
            return Ok(());
        }
    }
    let status = view.read_with(cx, |w, _| {
        format!(
            "{} · {:?}",
            w.notice,
            w.symbols.as_ref().map(|s| (&s.message, s.rows.len()))
        )
    })?;
    anyhow::bail!("Signets attendus {count} · {status}")
}
fn name(view: &View, initial: &str, next: &str, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::Bookmark(_))) && w.input.read(cx).text(cx) == initial,
            "Nom · {initial} · {}",
            w.notice
        );
        w.input.update(cx, |e, cx| e.set_text(next, win, cx));
        w.apply(win, cx)
    })?
}

pub(super) async fn run(view: &View, mode: &str, id: uuid::Uuid, cx: &mut Cx) -> Result<()> {
    view.update_in(cx, |w, win, cx| -> Result<()> {
        eprintln!(
            "ZED_BOOKMARKS_LAYOUT {mode} · {:?} · {:?} · wide={}",
            win.viewport_size(),
            win.insets().safe_area,
            w.wide_layout(win)
        );
        if mode == "local" {
            w.execute(String::new(), Operation::List, win, cx);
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

    use editor::actions::*;
    open(view, "autre.py", |_, _, _| {}, cx).await?;
    send(view, ToggleBookmark, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].marks.borrow().len() == 1,
            "Création · {}",
            w.notice
        );
        w.close(w.active, win, cx);
        Ok(())
    })??;
    let (main, _) = open(view, "main.py", |_, _, _| {}, cx).await?;
    let original = main.read_with(cx, |e, cx| e.text(cx));
    let a = original.find("    def charger").context("source")?;
    let b = original.find("    def enregistrer").context("source")?;
    let select = |pair: bool, cx: &mut Cx| -> Result<()> {
        view.update_in(cx, |w, win, cx| {
            let mut offsets = vec![a];
            if pair {
                offsets.push(b);
            }
            main.update(cx, |e, cx| {
                e.change_selections(
                    SelectionEffects::scroll(Autoscroll::center()),
                    win,
                    cx,
                    |s| {
                        s.select_ranges(
                            offsets
                                .into_iter()
                                .map(|n| MultiBufferOffset(n)..MultiBufferOffset(n)),
                        )
                    },
                )
            });
            w.focus(win, cx);
            win.dismiss_virtual_keyboard();
        })?;
        Ok(())
    };
    view.update_in(cx, |w, win, cx| -> Result<()> {
        for (command, _, _) in bookmarks::COMMANDS {
            w.present(Form::ActionFilter, win, cx);
            w.input.update(cx, |e, cx| e.set_text(command, win, cx));
            ensure!(
                w.action_rows(cx)
                    .into_iter()
                    .filter(|(_, a)| matches!(a,view::PanelAction::File(key) if *key==command))
                    .count()
                    == 1,
                "Palette · {command}"
            );
            w.dismiss(win, cx);
        }
        w.sidebar = false;
        w.compact_panel = false;
        Ok(())
    })??;
    select(false, cx)?;
    pause(cx, 240).await;
    send(view, ToggleBookmark, cx).await?;
    select(true, cx)?;
    send(view, ToggleBookmark, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].marks.borrow().len())? == 2,
        "Union"
    );
    send(view, ToggleBookmark, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs[w.active].marks.borrow().is_empty())?,
        "Retrait"
    );
    select(false, cx)?;
    send(view, ToggleBookmarkWithLabel, cx).await?;
    name(view, "", "Cache", cx)?;
    pause(cx, 220).await;
    send(view, EditBookmark, cx).await?;
    capture("bm", mode, id, "label", cx).await?;
    name(view, "Cache", "Réseau", cx)?;
    select(true, cx)?;
    pause(cx, 220).await;
    send(view, ToggleBookmark, cx).await?;
    select(false, cx)?;
    send(view, GoToPreviousBookmark, cx).await?;
    ensure!(view.read_with(cx, cursor)? == b, "Précédent");
    send(view, GoToNextBookmark, cx).await?;
    ensure!(view.read_with(cx, cursor)? == a, "Suivant");
    capture("bm", mode, id, "gutter", cx).await?;
    let prefix = "# 📱\n";
    view.update_in(cx, |w, _, cx| -> Result<()> {
        let scope = w
            .project
            .as_ref()
            .context("Projet")?
            .bookmark_scope(&w.settings)?;
        let saved = Settings::load()?;
        let files = saved.bookmarks.get(&scope).context("Persistance")?;
        ensure!(
            files.len() == 2
                && files
                    .get("main.py")
                    .and_then(|v| v.first())
                    .is_some_and(|s| s.label == "Réseau" && s.row == 1),
            "Disque"
        );
        w.tabs[w.active]
            .buffer
            .update(cx, |buf, cx| buf.edit([(0usize..0usize, prefix)], None, cx));
        Ok(())
    })??;
    pause(cx, 240).await;
    send(view, bookmarks::Toggle, cx).await?;
    marks(view, 3, cx).await?;
    capture("bm", mode, id, "list", cx).await?;
    tap(view, "marks-preview", cx).await?;
    view.update_in(cx, |w, win, cx| {
        w.input.update(cx, |e, cx| e.set_text("Réseau", win, cx))
    })?;
    marks(view, 1, cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w.symbols.as_ref().is_some_and(|s| s.rows[0]
            .line
            == 3
            && s.bookmarks.as_ref().is_some_and(
                |b| b.preview && b.viewer.as_ref().is_some_and(|v| v.read(cx).read_only(cx))
            )))?,
        "Ancre ou aperçu"
    );
    pause(cx, 240).await;
    capture("bm", mode, id, "preview", cx).await?;
    tap(view, "marks-first", cx).await?;
    ensure!(view.read_with(cx, cursor)? == a + prefix.len(), "Brouillon");
    send(view, ViewBookmarks, cx).await?;
    marks(view, 3, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.symbols.as_ref().is_some_and(|s| s.rows[0]
            .path
            .as_ref()
            == "autre.py"
            && s.bookmarks.as_ref().is_some_and(|b| b.preview)))?,
        "Extraits"
    );
    tap(view, "marks-first", cx).await?;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w.tabs[w.active].path == "autre.py"
            && w.tabs[w.active].marks.borrow().len() == 1
            && cursor(w, cx) == 0)?,
        "Réouverture"
    );
    capture("bm", mode, id, "jump", cx).await?;
    send(view, workspace::ClearBookmarks, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            matches!(w.form,Some(Form::Bookmark(ref p)) if p.clear),
            "Confirmation"
        );
        w.dismiss(win, cx);
        ensure!(w.tabs[w.active].marks.borrow().len() == 1, "Annulation");
        Ok(())
    })??;
    pause(cx, 240).await;
    send(view, workspace::ClearBookmarks, cx).await?;
    view.update_in(cx, |w, win, cx| w.apply(win, cx))??;
    pause(cx, 440).await;
    view.read_with(cx, |w, _| -> Result<()> {
        let scope = w
            .project
            .as_ref()
            .context("Projet")?
            .bookmark_scope(&w.settings)?;
        ensure!(
            w.tabs.iter().all(|d| d.marks.borrow().is_empty())
                && !Settings::load()?.bookmarks.contains_key(&scope),
            "Effacement"
        );
        Ok(())
    })??;
    eprintln!(
        "ZED_BOOKMARKS_OK {mode} · GPUI · palette · multiple · wrap · label · persisted · draft · UTF-8 · preview · closed · clear"
    );
    Ok(())
}
