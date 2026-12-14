use super::*;
thread_local! {
 static DROPDOWN:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(in crate::ios) fn locate(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|bounds, _, _| DROPDOWN.set(bounds.first().map(|b| b.center())))
}
use super::semantic_smoke::pause;
use super::task_smoke::capture;
use agent_profiles::{Op, Picker};
use gpui::{AsyncWindowContext, WeakEntity};
pub(super) async fn run(
    view: &WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let resume = mode == "resume";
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
        w.choose("profile.py".into(), false, win, cx)
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(
            w.tabs.get(w.active).is_some_and(|t| t.path == "profile.py"),
            "file {}",
            w.notice
        );
        ensure!(
            w.settings.model() == "duo-profile-test"
                && w.settings.endpoint().starts_with("http://127.0.0.1:"),
            "missing local model"
        );
        w.thread_command("thread-new", win, cx);
        win.dismiss_virtual_keyboard();
        Ok(())
    })??;
    pause(cx, 450).await;
    macro_rules! key {
        ($s:literal) => {{
            picker_keystroke(view, $s, cx).await?;
            pause(cx, 220).await;
        }};
    }
    macro_rules! op {
        ($a:expr) => {{
            view.update_in(cx, |w, win, cx| w.profile_op($a, win, cx))?;
            pause(cx, 145).await;
        }};
    }
    macro_rules! check {
        ($w:ident,$v:expr) => {{
            view.read_with(cx, |$w, _| -> Result<()> {
                ensure!(
                    $v,
                    "{} · {} · {}",
                    stringify!($v),
                    $w.notice,
                    $w.tabs[$w.active].thread.error
                );
                Ok(())
            })??;
        }};
    }
    macro_rules! send {
        ($text:literal) => {{
            view.update(cx, |w, cx| w.ask_agent($text.into(), false, cx))??;
        }};
    }
    let scope = "a".repeat(64);
    let broken: Settings = serde_json::from_value(
        serde_json::json!({"agent_profiles":{(scope.clone()):{"profiles":"bad"}},"agent_model":"test"}),
    )?;
    let restricted = &broken.agent_profiles[&scope];
    ensure!(
        restricted.default_id() == "minimal"
            && broken.agent_model.as_deref() == Some("test")
            && !agent_profiles::permits(restricted.get("write").unwrap(), "edit_file")
    );
    if resume {
        let custom = view.read_with(cx, |w, _| w.agent_catalog().default_id().to_owned())?;
        check!(
            w,
            w.agent_catalog()
                .get(&custom)
                .is_some_and(|p| &*p.name == "Audit")
        );
        check!(w, w.profile_policy(true).is_err());
        op!(Op::Choose(custom.clone()));
        op!(Op::Manage(custom.clone()));
        op!(Op::Name(custom.clone(), false));
        view.update_in(cx, |w, win, cx| -> Result<()> {
            w.input.update(cx, |e, cx| e.set_text("Relecture", win, cx));
            w.apply(win, cx)
        })??;
        check!(
            w,
            w.agent_catalog()
                .get(&custom)
                .is_some_and(|p| &*p.name == "Relecture")
        );
        op!(Op::Remove(custom.clone(), false));
        op!(Op::Remove(custom.clone(), true));
        check!(
            w,
            w.agent_catalog().default_id() == "minimal" && w.agent_catalog().get(&custom).is_none()
        );
        check!(w, w.profile_policy(false).is_err());
        op!(Op::Choose("minimal".into()));
        check!(
            w,
            w.profile_policy(false)?.0 == "minimal" && !w.profile_policy(false)?.1.enabled()
        );
        return Ok(());
    }
    check!(
        w,
        w.profile_policy(true)?.0 == "write" && !w.profile_policy(false)?.1.enabled()
    );
    view.update_in(cx, |w, win, cx| -> Result<()> {
        for (command, query) in [
            ("agent-select-profile", "agent::ToggleProfileSelector"),
            ("agent-manage-profiles", "agent::ManageProfiles"),
        ] {
            w.present(Form::ActionFilter, win, cx);
            w.input
                .update(cx, |field, cx| field.set_text(query, win, cx));
            let action = w
                .action_rows(cx)
                .into_iter()
                .find(|(_, a)| matches!(a,view::PanelAction::File(key) if *key==command))
                .context("Agent action missing")?
                .1;
            w.command(action, win, cx);
            ensure!(w.tabs[w.active].thread.profiles.is_some(), "Palette");
            w.profile_op(Op::Close, win, cx)
        }
        Ok(())
    })??;
    pause(cx, 200).await;
    tap_control(view, &DROPDOWN, cx).await?;
    pause(cx, 250).await;
    check!(
        w,
        matches!(w.tabs[w.active].thread.profiles, Some(Picker::Select(0)))
    );
    capture("ap", mode, id, "select", cx).await?;
    key!("down");
    key!("down");
    key!("enter");
    check!(
        w,
        w.profile_policy(false)?.0 == "minimal" && !w.profile_policy(false)?.1.enabled()
    );
    view.update(cx, |w, cx| -> Result<()> {
        ensure!(w.ask_agent("Ne pas envoyer".into(), true, cx).is_err());
        ensure!(w.tabs[w.active].thread.pending.is_none());
        Ok(())
    })??;
    send!("minimal");
    wait_thread(view, cx).await?;
    key!("cmd-i");
    key!("up");
    key!("enter");
    wait_thread(view, cx).await?;
    check!(
        w,
        w.profile_policy(false)?.0 == "ask" && w.profile_policy(true).is_err()
    );
    send!("ask");
    wait_thread(view, cx).await?;
    let first = view.read_with(cx, |w, _| w.tabs[w.active].thread.record.id.clone())?;
    key!("cmd-alt-p");
    check!(
        w,
        matches!(&w.tabs[w.active].thread.profiles,Some(Picker::Manage{id,..}) if id=="ask")
    );
    op!(Op::Name("ask".into(), true));
    view.update_in(cx, |w, win, cx| -> Result<()> {
        ensure!(matches!(w.form, Some(Form::AgentProfile(..))), "duplicate");
        w.input.update(cx, |e, cx| e.set_text("Ask", win, cx));
        ensure!(w.apply(win, cx).is_err(), "duplicate name");
        w.input.update(cx, |e, cx| e.set_text("Audit", win, cx));
        w.apply(win, cx)
    })??;
    let custom = view
        .read_with(cx, |w, _| {
            w.agent_catalog().entries().get(3).map(|id| id.to_string())
        })?
        .context("missing copy")?;
    for name in ["read_file", "list_directory", "find_path"] {
        op!(Op::Tool(custom.clone(), name));
    }
    capture("ap", mode, id, "manage", cx).await?;
    op!(Op::Default(custom.clone()));
    key!("escape");
    key!("escape");
    view.update_in(cx, |w, win, cx| w.thread_command("thread-new", win, cx))?;
    check!(
        w,
        w.profile_policy(false)?.0 == custom && w.profile_policy(true).is_err()
    );
    op!(Op::Choose(custom.clone()));
    send!("forbidden");
    for _ in 0..140 {
        pause(cx, 50).await;
        if view.read_with(cx, |w, _| w.tabs[w.active].thread.pending.is_none())? {
            break;
        }
    }
    check!(
        w,
        w.tabs[w.active].thread.error.contains("read_file")
            && w.tabs[w.active].thread.activity.is_empty()
    );
    capture("ap", mode, id, "refused", cx).await?;
    send!("permitted");
    for _ in 0..140 {
        pause(cx, 50).await;
        if view.read_with(cx, |w, _| {
            w.tabs[w.active]
                .thread
                .pending
                .as_ref()
                .is_some_and(|p| p.permission.is_some())
        })? {
            break;
        }
    }
    check!(
        w,
        w.tabs[w.active]
            .thread
            .pending
            .as_ref()
            .is_some_and(|p| p.permission.is_some())
    );
    capture("ap", mode, id, "permission", cx).await?;
    op!(Op::Choose("write".into()));
    check!(w, w.profile_policy(false)?.0 == custom);
    key!("cmd-alt-z");
    wait_thread(view, cx).await?;
    check!(
        w,
        w.tabs[w.active]
            .thread
            .activity
            .iter()
            .any(|a| a.title.starts_with("Refusé") && a.shared.is_none())
    );

    view.update(cx, |w, cx| w.resume_thread(first, cx))?;
    wait_thread(view, cx).await?;
    check!(
        w,
        w.profile_policy(false)?.0 == "ask"
            && w.tabs[w.active].thread.record.turns.len() == 2
            && !w.tabs[w.active].thread.explore
    );
    view.update(cx, |w, _| -> Result<()> {
        let saved = w.settings.agent_model.replace("another-model".into());
        ensure!(
            w.agent_catalog().default_id() == "write" && w.agent_catalog().get(&custom).is_none()
        );
        w.settings.agent_model = saved;
        Ok(())
    })??;
    Ok(())
}
