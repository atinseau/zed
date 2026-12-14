use super::*;
use crate::agent_context::BranchAttachment;
use source_control::comparison::{Base, BranchPatch, Query};
use zed_actions::agent::ReviewBranchDiff;

pub(in crate::ios) const PROMPT: &str = "Please review this branch diff carefully. Point out any issues, potential bugs, or improvement opportunities you find.";

#[derive(PartialEq)]
struct Destination {
    scope: String,
    owner: gpui::EntityId,
    thread: String,
    revision: i64,
    input: Option<gpui::EntityId>,
}

fn read_patch(project: Project, selected: Option<(String, Query)>) -> Result<BranchPatch> {
    let (revision, query) = if let Some(selected) = selected {
        selected
    } else {
        let report = storage::git(
            &project,
            source_control::Request {
                command: GitCommand::Compare(Query {
                    base: Base::DefaultBranch,
                    ..Default::default()
                }),
                revision: String::new(),
            },
        )?;
        (
            report.revision,
            report
                .comparison
                .context("Branche par défaut indisponible")?
                .query,
        )
    };
    let expected = query.base.clone();
    let reply = storage::git(
        &project,
        source_control::Request {
            revision: revision.clone(),
            command: GitCommand::ReviewBranch(query),
        },
    )?;
    ensure!(
        revision == reply.revision,
        "Le dépôt a changé. Actualisez Git."
    );
    let patch = reply
        .branch_patch
        .context("Mettez à jour le compagnon Git du Mac.")?;
    if let Base::Branch { name, .. } = expected {
        ensure!(patch.base == name, "Branche inattendue");
    }
    Ok(patch)
}

impl Workspace {
    fn branch_destination(&self, attach: bool) -> Result<Destination> {
        let tab = self
            .tabs
            .get(self.active)
            .context("Ouvrez un fichier pour utiliser l’Agent.")?;
        let scope = self.agent_scope()?;
        if attach {
            ensure!(
                self.composer.as_ref().is_some_and(|s| s.picking
                    && !s.edit
                    && s.mentions.is_none()
                    && matches!(s.diagnostic_picker, diagnostic_context::Picker::Idle)),
                "Ouvrez le contexte d’une question."
            );
        } else {
            ensure!(self.form.is_none(), "Une saisie est déjà en cours.");
            tab.thread.can_replace()?;
            ensure!(
                tab.thread.record.turns.is_empty() || tab.thread.can_continue(),
                "Enregistrez le fil avant la revue."
            );
        }
        Ok(Destination {
            scope,
            owner: tab.editor.entity_id(),
            thread: tab.thread.record.id.clone(),
            revision: tab.thread.record.revision,
            input: attach.then(|| self.input.entity_id()),
        })
    }

    fn selected_branch(&self) -> Option<(String, Query)> {
        if self.panel != Panel::Git || !(self.sidebar || self.compact_panel) {
            return None;
        }
        let report = self.git_report.as_ref()?;
        let page = report.comparison.as_ref()?;
        matches!(page.query.base, Base::Branch { .. } | Base::DefaultBranch)
            .then(|| (report.revision.clone(), page.query.clone()))
    }

    pub(in crate::ios) fn load_branch_context(
        &mut self,
        attach: bool,
        win: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || !self.git_supported() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let selected = if attach {
            None
        } else {
            let Some(selection) = self.selected_branch() else {
                return self.message("Comparez d’abord une branche dans Git.", false, cx);
            };
            Some(selection)
        };
        let destination = match self.branch_destination(attach) {
            Ok(destination) => destination,
            Err(error) => return self.message(error.to_string(), true, cx),
        };
        self.busy = true;
        self.message("Lecture du diff de branche…", false, cx);
        let snapshot = selected
            .as_ref()
            .and_then(|(_, query)| query.snapshot.clone());
        let job = cx.background_spawn(async move { read_patch(project, selected) });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                w.busy = false;
                w.notice.clear();
                cx.notify();
                if w.branch_destination(attach).ok().as_ref() != Some(&destination)
                    || (!attach
                        && w.selected_branch().and_then(|(_, query)| query.snapshot) != snapshot)
                {
                    return;
                }
                let result = result.and_then(|patch| {
                    if !attach {
                        let action = ReviewBranchDiff {
                            base_ref: patch.base.into(),
                            diff_text: patch.text.into(),
                        };
                        return w.prepare_branch_review(&action, win, cx);
                    }
                    let patch = BranchAttachment::new(destination.scope, patch.base, patch.text)?;
                    let mut sources = w.active_sources(w.active);
                    sources.branch = Some(patch);
                    w.resolve_sources(w.active, false, &sources, cx)?;
                    let session = w.composer.as_mut().context("Saisie fermée")?;
                    session.sources = sources;
                    session.branch_collapsed = false;
                    let message = w.input.read(cx).text(cx);
                    if let Some(before) = message.trim_end().strip_suffix("@diff") {
                        w.input
                            .update(cx, |input, cx| input.set_text(before.to_owned(), win, cx));
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    w.message(error.to_string(), true, cx);
                }
            }) {
                eprintln!("Branch review dismissed: {error}");
            }
        })
        .detach();
    }

    pub(in crate::ios) fn prepare_branch_review(
        &mut self,
        action: &ReviewBranchDiff,
        win: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(!self.busy, "Une opération est en cours.");
        let destination = self.branch_destination(false)?;
        let patch = BranchAttachment::new(
            destination.scope,
            action.base_ref.to_string(),
            action.diff_text.to_string(),
        )?;
        let thread = &mut self.tabs[self.active].thread;
        let profile = thread.record.profile.clone();
        let thinking = thread.record.thinking;
        *thread = Default::default();
        thread.record.profile = profile;
        thread.record.thinking = thinking;
        self.menu_open = false;
        self.file_menu_open = false;
        self.show_review(win, cx);
        self.present(Form::Prompt(false), win, cx);
        let session = self.composer.as_mut().context("Saisie indisponible")?;
        session.sources = crate::agent_context::Sources {
            branch: Some(patch),
            ..Default::default()
        };
        self.input
            .update(cx, |input, cx| input.set_text(PROMPT, win, cx));
        self.open_context(false, win, cx);
        Ok(())
    }
}
