use super::*;
use std::ops::Range;

#[derive(Serialize)]
pub(super) struct Options {
    #[serde(flatten)]
    options: lsp::FormattingOptions,
    ranges: Vec<Range<usize>>,
}

#[derive(Deserialize)]
pub(super) struct Output {
    hash: [u8; 32],
    text: String,
}

pub(in crate::ios) enum After {
    Manual,
    Save(Option<tab_session::Batch>),
    All,
}

fn selections(tab: &Document, cx: &App) -> Vec<Range<usize>> {
    let editor = tab.editor.read(cx);
    let buffer = editor.buffer().read(cx).read(cx);
    editor
        .selections
        .disjoint_anchors()
        .iter()
        .map(|s| s.start.to_offset(&buffer).0..s.end.to_offset(&buffer).0)
        .collect()
}

fn editable(tab: &Document, window: &mut Window, cx: &mut App) -> Result<()> {
    ensure!(!tab.editor.read(cx).read_only(cx), storage::READ_ONLY);
    ensure!(
        !matches!(tab.line_endings, LineEndings::Mixed),
        "Fins de ligne mixtes · Enregistrez une copie en LF"
    );
    ensure!(
        tab.editor
            .update(cx, |field, cx| field.marked_text_range(window, cx))
            .is_none(),
        "Saisie en cours · {}",
        tab.path
    );
    Ok(())
}

fn formatted(remote: &Remote, request: Request) -> Result<String> {
    let server = server_name(&request.path).context("Langage non pris en charge")?;
    let hash = crate::project_search::hash(&request.buffers[&request.path]);
    let Reply::Navigation(report) =
        storage::paired_request(remote, ssh::PairedRequest::Navigation(request))?
    else {
        anyhow::bail!("Réponse de formatage inattendue");
    };
    ensure!(
        report.server == server && !report.partial,
        "Formatage incomplet"
    );
    let result = report.formatted.context("Aucun résultat de formatage")?;
    ensure!(
        result.hash == hash && !result.text.contains('\r'),
        "Réponse de formatage invalide"
    );
    storage::validate_text(result.text.as_bytes())?;
    Ok(result.text)
}

impl Workspace {
    pub(in crate::ios) fn format_documents(
        &mut self,
        method: Method,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.begin_format(method, after, window, cx) {
            self.message(format!("{error:#}"), true, cx);
        }
    }

    fn begin_format(
        &mut self,
        method: Method,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.busy && !self.local_format_pending() && self.form.is_none(),
            "Terminez l’opération en cours avant de formater"
        );
        let Some(Project::Server(remote)) = self
            .project
            .clone()
            .filter(|p| matches!(p, Project::Server(r) if r.is_paired()))
        else {
            anyhow::bail!("Ouvrez un fichier compatible sur Ce Mac");
        };
        self.settings.require_readable()?;
        self.profiles.require_key_ready()?;
        let active = self
            .tabs
            .get(self.active)
            .context("Aucun fichier ouvert")?
            .editor
            .entity_id();
        let all = matches!(after, After::All);
        let selection = method == Method::RangeFormatting;
        let mut requests = Vec::new();
        let mut targets = Vec::new();
        // Keep versions for every tab that Save All might write, even unformatted ones.
        let mut versions = Vec::new();
        for (index, tab) in self.tabs.iter().enumerate() {
            if !all && self.active != index {
                continue;
            }
            let buffer = tab.buffer.read(cx);
            let dirty = buffer.is_dirty();
            versions.push((
                index,
                tab.editor.entity_id(),
                tab.path.clone(),
                buffer.text_snapshot(),
                tab.format_on_save,
            ));
            if all && !dirty {
                continue;
            }
            editable(tab, window, cx)?;
            if all && !tab.format_on_save {
                continue;
            }
            let server = tab
                .semantic_server()
                .context("Aucun formateur pour ce langage")?;
            ensure!(
                !selection || server != "rust-analyzer",
                "rustfmt ne prend pas en charge les sélections"
            );
            let ranges = if selection {
                selections(tab, cx)
            } else {
                Vec::new()
            };
            ensure!(ranges.len() <= 64, "Sélectionnez 64 plages au maximum");
            let settings =
                language::language_settings::LanguageSettings::for_buffer(tab.buffer.read(cx), cx);
            let options = project::lsp_command::lsp_formatting_options(&settings);
            let source = tab.editor.read(cx).text(cx);
            storage::validate_text(source.as_bytes())?;
            requests.push(Request {
                call_root: None,
                agent_excerpts: None,
                toolchain: toolchains::selection(&self.project, &self.settings, server),
                method,
                path: tab.path.clone(),
                offset: 0,
                change: None,
                formatting: Some(Options {
                    options,
                    ranges: ranges.clone(),
                }),
                buffers: BTreeMap::from([(tab.path.clone(), source)]),
            });
            targets.push((index, tab.buffer.clone(), ranges));
        }
        ensure!(!targets.is_empty(), "Aucun fichier à formater");
        self.busy = true;
        // The busy indicator already lives in the header. Keep the viewport
        // stable when a format succeeds and the edits are visible in place.
        self.notice.clear();
        cx.notify();
        let project = self.project.clone();
        let job = cx.background_spawn(async move {
            requests
                .into_iter()
                .map(|request| {
                    let path = request.path.clone();
                    formatted(&remote, request).with_context(|| path)
                })
                .collect::<Result<Vec<_>>>()
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let outputs = job.await?;
                let mut diffs = Vec::new();
                for ((index, buffer, ranges), text) in targets.into_iter().zip(outputs) {
                    let size_crlf = text.len() + text.bytes().filter(|&b| b == b'\n').count();
                    let diff = buffer
                        .read_with(cx, |buffer, cx| buffer.diff(text, cx))
                        .await;
                    diffs.push((index, ranges, diff, size_crlf));
                }
                Ok::<_, anyhow::Error>(diffs)
            }
            .await;
            let _ = view.update_in(cx, |w, window, cx| {
                w.busy = false;
                cx.notify();
                let apply = || -> Result<()> {
                    let diffs = result?;
                    let stale = "Fichier modifié pendant le formatage · Réessayez";
                    ensure!(
                        w.project == project
                            && w.form.is_none()
                            && w.tabs
                                .get(w.active)
                                .is_some_and(|t| t.editor.entity_id() == active)
                            && (!all || w.tabs.len() == versions.len()),
                        stale
                    );
                    for (index, id, path, snapshot, enabled) in &versions {
                        let tab = w.tabs.get(*index).context(stale)?;
                        ensure!(
                            tab.editor.entity_id() == *id
                                && tab.path == *path
                                && tab.format_on_save == *enabled
                                && tab.buffer.read(cx).text_snapshot().version()
                                    == snapshot.version(),
                            stale
                        );
                        if !all || tab.buffer.read(cx).is_dirty() {
                            editable(tab, window, cx)?;
                        }
                    }
                    for (index, ranges, diff, size_crlf) in &diffs {
                        let tab = &w.tabs[*index];
                        ensure!(
                            !selection || selections(tab, cx) == *ranges,
                            "Sélection modifiée · Réessayez"
                        );
                        ensure!(
                            &diff.base_version == tab.buffer.read(cx).text_snapshot().version(),
                            stale
                        );
                        if matches!(tab.line_endings, LineEndings::CrLf) {
                            ensure!(
                                *size_crlf as u64 <= storage::MAX,
                                "Résultat de formatage trop volumineux"
                            );
                        }
                    }
                    let mut changed = false;
                    for (index, _, diff, _) in diffs {
                        if diff.edits.is_empty() {
                            continue;
                        }
                        let tab = &w.tabs[index];
                        tab.editor.update(cx, |editor, cx| {
                            editor.finalize_last_transaction(cx);
                            editor.transact(window, cx, |_, _, cx| {
                                tab.buffer.update(cx, |b, cx| {
                                    b.edit(diff.edits, None, cx);
                                });
                            });
                            editor.finalize_last_transaction(cx);
                        });
                        changed = true;
                    }
                    match after {
                        After::Manual if changed => (),
                        After::Manual => w.message("Déjà formaté", false, cx),
                        After::Save(close) => w.save_unformatted(close, window, cx),
                        After::All => w.start_batch(window, cx)?,
                    }
                    Ok(())
                };
                if let Err(error) = apply() {
                    w.message(format!("{error:#}"), true, cx);
                }
            });
        })
        .detach();
        Ok(())
    }
}
