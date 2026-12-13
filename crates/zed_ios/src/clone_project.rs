use super::*;
use source_control::clone::Progress;
use std::sync::Arc;

pub(super) fn suggestion(url: &str) -> &str {
    let path = leaf(url.trim_end_matches('/'));
    let name = path.strip_suffix(".git").unwrap_or(path);
    if storage::valid(name) && !name.starts_with('.') {
        name
    } else {
        "projet"
    }
}

impl Workspace {
    pub(super) fn begin_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.can_switch() {
            self.message(e.to_string(), true, cx);
            return;
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.present(Form::CloneUrl, window, cx);
    }

    pub(super) fn run_clone(
        &mut self,
        url: String,
        name: String,
        auth: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.can_switch()?;
        ensure!(
            auth.is_empty()
                || (auth.len() <= 4096
                    && auth
                        .split_once(':')
                        .is_some_and(|(user, secret)| !user.is_empty() && !secret.is_empty())),
            "Utilisez identifiant:jeton ou laissez le champ vide"
        );
        self.dismiss(window, cx);
        self.busy = true;
        let progress = Arc::new(Progress::default());
        self.cloning = Some(progress.clone());
        self.message(progress.label(), false, cx);
        let state = progress.clone();
        let job = cx.background_spawn(async move {
            let result = storage::clone_project(&name, &url, &auth, &state);
            (name, url, result)
        });
        let timer = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                if !view
                    .update(cx, |w, cx| {
                        let Some(state) = &w.cloning else {
                            return false;
                        };
                        let text = state.label();
                        if w.notice != text {
                            w.message(text, false, cx);
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        });
        cx.spawn_in(window, async move |view, cx| {
            let (name, url, result) = job.await;
            drop(timer);
            let _ = view.update_in(cx, |w, window, cx| {
                w.cloning = None;
                w.busy = false;
                w.notice.clear();
                if let Err(error) = result {
                    if progress.cancelled() {
                        w.message("Clonage annulé", false, cx);
                    } else {
                        if w.form.is_none() && w.can_switch().is_ok() {
                            w.present(Form::CloneConfirm(url, name), window, cx);
                        }
                        w.message(error.to_string(), true, cx);
                    }
                    return;
                }
                w.refresh_projects(cx);
                if w.can_switch().is_err() || w.form.is_some() {
                    w.message(format!("Projet prêt dans Projets · {name}"), false, cx);
                } else {
                    w.open_project(Project::local(name), window, cx);
                }
            });
        })
        .detach();
        Ok(())
    }
}
