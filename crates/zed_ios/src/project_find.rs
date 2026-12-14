use super::*;
use crate::project_search::{Hit, Query, Report, hash};
use editor::{MultiBufferOffset, SelectionEffects};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub(super) struct Destination {
    pub path: String,
    pub hash: [u8; 32],
    pub range: std::ops::Range<usize>,
}

#[derive(Default)]
pub(super) struct State {
    pub query: Query,
    pub result: Option<Report>,
    pub pending: Option<Arc<AtomicBool>>,
    pub error: String,
    pub generation: usize,
    sources: BTreeMap<String, gpui::EntityId>,
    pub preparing: bool,
}

impl State {
    pub fn configure(&mut self, text: String, options: &workspace::DeploySearch) {
        self.cancel();
        self.result = None;
        self.error.clear();
        let query = &mut self.query;
        query.text = text;
        query.replacement = None;
        if let Some(value) = options.case_sensitive {
            query.case = value;
        }
        if let Some(value) = options.whole_word {
            query.word = value;
        }
        if let Some(value) = options.regex {
            query.regex = value;
        }
        if let Some(value) = options.include_ignored {
            query.ignored = value;
        }
        if options.included_files.is_some() || options.excluded_files.is_some() {
            let mut filters = Vec::new();
            if let Some(include) = &options.included_files {
                filters.push(include.clone());
            }
            if let Some(exclude) = &options.excluded_files {
                filters.extend(
                    exclude
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|pattern| format!("!{pattern}")),
                );
            }
            query.filters = filters.join(", ");
        }
    }

    pub fn cancel(&mut self) {
        self.preparing = false;
        if let Some(cancelled) = self.pending.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Workspace {
    pub(super) fn search_directory(
        &mut self,
        directory: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.project.is_none() || self.form.is_some() {
            return;
        }
        if let Err(e) = storage::validate(&directory) {
            return self.message(e.to_string(), true, cx);
        }
        self.reset_search_scope(directory);
        self.panel = Panel::Search;
        self.deploy_search(Default::default(), window, cx);
    }
    fn reset_search_scope(&mut self, directory: String) {
        let state = &mut self.project_find;
        state.cancel();
        state.generation = state.generation.wrapping_add(1);
        state.error.clear();
        state.result = None;
        state.sources.clear();
        state.query.replacement = None;
        state.query.filters.clear();
        state.query.directory = directory;
    }
    pub(super) fn clear_search_directory(&mut self, cx: &mut Context<Self>) {
        let query = &mut self.project_find.query;
        query.directory.clear();
        // Broadening a search must not implicitly broaden an active replacement preview.
        query.replacement = None;
        self.run_project_find(cx);
    }
    pub(super) fn open_project_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.deploy_search(Default::default(), window, cx);
    }

    pub(super) fn deploy_search(
        &mut self,
        options: workspace::DeploySearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.project.is_none() || self.form.is_some() {
            return;
        }
        if !self.project_find.query.directory.is_empty()
            && (self.panel != Panel::Search
                || options.included_files.is_some()
                || options.excluded_files.is_some())
        {
            self.reset_search_scope(String::new());
        }
        self.panel = Panel::Search;
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::ProjectFind(options), window, cx);
    }

    pub(super) fn run_project_find(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let state = &mut self.project_find;
        state.cancel();
        state.generation = state.generation.wrapping_add(1);
        state.error.clear();
        state.result = None;
        cx.notify();
        if state.query.text.is_empty() {
            return;
        }
        if matches!(project, Project::Server(_))
            && let Err(error) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
        {
            state.error = error.to_string();
            return;
        }
        let settings = matches!(project, Project::Server(_)).then(|| self.settings.snapshot());
        let query = state.query.clone();
        state.sources = self
            .tabs
            .iter()
            .filter(|tab| tab.draft_title.is_none())
            .map(|tab| (tab.path.clone(), tab.editor.entity_id()))
            .collect();
        let buffers = self
            .tabs
            .iter()
            .filter(|tab| tab.draft_title.is_none())
            .map(|tab| (tab.path.clone(), tab.editor.read(cx).text(cx)))
            .collect();
        let cancelled = Arc::new(AtomicBool::new(false));
        state.pending = Some(cancelled.clone());
        let token = cancelled.clone();
        let job = cx.background_spawn(async move {
            let mut plan = query.compile(buffers)?;
            plan.cancelled = token;
            let pin = match (&project, settings) {
                (Project::Server(server), Some(settings)) => storage::pin(server, &settings),
                _ => None,
            };
            let Reply::Matches(report) =
                storage::perform(&project, "", &Operation::Search(Arc::new(plan)), pin)?
            else {
                anyhow::bail!("Rouvrez le projet pour vérifier la connexion")
            };
            anyhow::Ok(report)
        });
        cx.spawn(async move |view, cx| {
            let answer = job.await;
            if let Err(error) = view.update(cx, |workspace, cx| {
                let state = &mut workspace.project_find;
                if !state
                    .pending
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancelled))
                {
                    return;
                }
                state.pending = None;
                match answer {
                    Ok(report) => state.result = Some(report),
                    Err(error) => state.error = error.to_string(),
                }
                cx.notify();
            }) {
                eprintln!("Project search: {error}");
            }
        })
        .detach();
    }

    pub(super) fn open_hit(
        &mut self,
        generation: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || generation != self.project_find.generation {
            return;
        }
        let Some(hit) = self
            .project_find
            .result
            .as_ref()
            .and_then(|report| report.hits.get(index))
            .cloned()
        else {
            return;
        };
        self.open_destination(
            Destination {
                path: hit.path,
                hash: hit.hash,
                range: hit.range,
            },
            window,
            cx,
        );
    }

    pub(super) fn open_destination(
        &mut self,
        hit: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_annotated_destination(hit, None, window, cx);
    }

    pub(super) fn open_annotated_destination(
        &mut self,
        hit: Destination,
        annotations: Option<Box<diagnostics::Pending>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == hit.path) {
            if index == self.active {
                self.record_location(cx);
            }
            self.activate(index, window, cx);
            self.reveal_hit(&hit, window, cx);
        } else if let Some(project) = self.project.clone() {
            self.start(
                project,
                hit.path.clone(),
                Operation::Read,
                Some(Completion::Reveal(hit, annotations)),
                window,
                cx,
            );
        }
    }

    pub(super) fn reveal_hit(
        &mut self,
        hit: &Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let content = tab.editor.read(cx).text(cx);
        if tab.path != hit.path
            || hash(&content) != hit.hash
            || content.get(hit.range.clone()).is_none()
        {
            self.message("Résultat périmé · Relancez la recherche", true, cx);
            return;
        }
        let range = MultiBufferOffset(hit.range.start)..MultiBufferOffset(hit.range.end);
        tab.editor.update(cx, |editor, cx| {
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center())
                    .from_search(true)
                    .unfold(),
                window,
                cx,
                |selections| selections.select_ranges([range]),
            );
        });
        self.notice.clear();
        self.error = false;
        cx.notify();
    }
}

pub(super) struct Target {
    path: String,
    original: Option<gpui::EntityId>,
    edits: Vec<Hit>,
    prepared: Option<PreparedText>,
}

impl Workspace {
    pub(super) fn replace_selected(
        &mut self,
        generation: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let state = &self.project_find;
        ensure!(
            !self.busy && state.pending.is_none() && generation == state.generation,
            "Recherche en cours ou périmée"
        );
        let result = state.result.as_ref().context("Relancez la recherche")?;
        let mut files = BTreeMap::<String, Vec<Hit>>::new();
        for hit in &result.hits {
            if hit.edit.as_ref().is_some_and(|edit| edit.selected) {
                files.entry(hit.path.clone()).or_default().push(hit.clone());
            }
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = self.stage_edits(files, &self.project_find.sources, cancelled.clone(), cx)?;
        let state = &mut self.project_find;
        state.pending = Some(cancelled.clone());
        state.preparing = true;
        state.error.clear();
        cx.spawn_in(window, async move |view, cx| {
            let targets = job.await;
            if let Err(error) = view.update_in(cx, |workspace, window, cx| {
                let state = &mut workspace.project_find;
                if !state
                    .pending
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancelled))
                {
                    return;
                }
                state.pending = None;
                state.preparing = false;
                if let Err(error) =
                    targets.and_then(|targets| workspace.apply_replacements(targets, window, cx))
                {
                    workspace.message(error.to_string(), true, cx);
                }
                cx.notify();
            }) {
                eprintln!("Project replace: {error}");
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }

    pub(super) fn stage_edits(
        &self,
        files: BTreeMap<String, Vec<Hit>>,
        sources: &BTreeMap<String, gpui::EntityId>,
        token: Arc<AtomicBool>,
        cx: &Context<Self>,
    ) -> Result<gpui::Task<Result<Vec<Target>>>> {
        let project = self.project.clone().context("Projet fermé")?;
        ensure!(!files.is_empty(), "Sélectionnez une occurrence");
        ensure!(
            files.len() <= MAX_RESTORED_TABS,
            "Sélectionnez au plus {MAX_RESTORED_TABS} fichiers par opération"
        );
        let mut targets = Vec::new();
        for (path, edits) in files {
            let original = self
                .tabs
                .iter()
                .find(|t| t.path == path)
                .map(|t| t.editor.entity_id());
            ensure!(
                sources.get(&path).is_none_or(|id| Some(*id) == original),
                "{path} a été fermé. Relancez la recherche."
            );
            targets.push(Target {
                path,
                edits,
                original,
                prepared: None,
            });
        }
        let settings = if matches!(project, Project::Server(_)) {
            self.settings.require_readable()?;
            self.profiles.require_key_ready()?;
            Some(self.settings.snapshot())
        } else {
            None
        };
        Ok(cx.background_spawn(async move {
            let pin = match (&project, settings) {
                (Project::Server(server), Some(settings)) => storage::pin(server, &settings),
                _ => None,
            };
            for target in &mut targets {
                ensure!(!token.load(Ordering::Relaxed), "Annulé");
                if target.original.is_some() {
                    continue;
                }
                let Reply::Document(text, parent, read_only) =
                    storage::perform(&project, &target.path, &Operation::Read, pin.clone())
                        .with_context(|| format!("Lecture impossible · {}", target.path))?
                else {
                    anyhow::bail!("Connexion non vérifiée");
                };
                ensure!(!read_only, "{} en lecture seule", target.path);
                prepare_document(&target.path, &Operation::Read);
                target.prepared = Some(PreparedText::from_file(text, parent, read_only));
            }
            anyhow::Ok(targets)
        }))
    }

    fn apply_replacements(
        &mut self,
        targets: Vec<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            self.form.is_none(),
            "Fermez le panneau pour appliquer les changements"
        );
        let count = self.apply_staged_edits(targets, window, cx)?.len();
        self.project_find.result = None;
        self.project_find.query.replacement = None;
        self.run_project_find(cx);
        self.message(
            format!("Brouillons modifiés · {count} · Annuler par fichier"),
            false,
            cx,
        );
        Ok(())
    }

    pub(super) fn apply_staged_edits(
        &mut self,
        targets: Vec<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<(gpui::EntityId, language::TransactionId)>> {
        ensure!(
            !self.busy && !self.local_format_pending(),
            "Opération en cours · Réessayez"
        );
        let mut fresh = Vec::new();
        let mut plan = Vec::new();
        // Keep new editors private until all open and unopened targets pass.
        for target in targets {
            let path = target.path;
            let existing = self.tabs.iter().find(|tab| tab.path == path);
            let buffer = match (target.original, existing, target.prepared) {
                (Some(id), Some(tab), None) if tab.editor.entity_id() == id => tab.editor.clone(),
                (None, None, Some(text)) => {
                    let tab = self.create_document(path.clone(), text, None, window, cx);
                    let buffer = tab.editor.clone();
                    fresh.push(tab);
                    buffer
                }
                _ => anyhow::bail!("{path} a été fermé ou rouvert. Relancez la recherche."),
            };
            buffer.update(cx, |editor, cx| {
                ensure!(
                    !editor.read_only(cx) && editor.marked_text_range(window, cx).is_none(),
                    "{path} protégé ou saisie en cours"
                );
                let text = editor.text(cx);
                let digest = hash(&text);
                let mut len = text.len();
                let mut end = 0;
                for hit in &target.edits {
                    ensure!(
                        hit.range.start >= end,
                        "Modifications incompatibles dans {path}"
                    );
                    end = hit.range.end;
                    let edit = hit.edit.as_ref().context("Aperçu absent")?;
                    ensure!(
                        digest == hit.hash
                            && text.get(hit.range.clone()) == Some(edit.before.as_str()),
                        "{path} a changé. Relancez la recherche."
                    );
                    len = len - hit.range.len() + edit.after.len();
                }
                ensure!(len as u64 <= storage::MAX, "{path} dépasserait 2 Mio");
                anyhow::Ok(())
            })?;
            plan.push((buffer, target.edits));
        }
        if self.tabs.is_empty() {
            self.active = 0;
        }
        for tab in &fresh {
            self.forget_closed(&tab.path);
        }
        self.tabs.extend(fresh);
        let mut transactions = Vec::new();
        for (buffer, hits) in plan {
            let edits = hits.into_iter().filter_map(|hit| {
                Some((
                    MultiBufferOffset(hit.range.start)..MultiBufferOffset(hit.range.end),
                    hit.edit?.after,
                ))
            });
            buffer.update(cx, |editor, cx| {
                editor.finalize_last_transaction(cx);
                if let Some(id) =
                    editor.transact(window, cx, |editor, _, cx| editor.edit(edits, cx))
                {
                    transactions.push((buffer.entity_id(), id));
                }
                editor.finalize_last_transaction(cx);
            });
        }
        self.remember(cx);
        Ok(transactions)
    }
}
