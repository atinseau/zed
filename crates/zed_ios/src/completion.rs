use super::*;
use editor::{CompletionContext, CompletionProvider, actions};
use gpui::{Task, WeakEntity};
use language::{CharKind, CharScopeContext, CodeLabel, CodeLabelExt, LanguageServerId};
use project::{Completion, CompletionResponse, CompletionSource};
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

#[derive(Deserialize)]
struct Span {
    start: usize,
    end: usize,
    insert: bool,
}

#[derive(Deserialize)]
pub(super) struct Suggestion {
    item: lsp::CompletionItem,
    text: String,
    span: Option<Span>,
}

#[path = "fixes.rs"]
mod fixes;
#[path = "hints.rs"]
mod hints;
pub(super) use fixes::Fix;

struct Provider {
    offers: Rc<std::cell::RefCell<Option<fixes::Offers>>>,
    paired: bool,
    library: snippets::Library,
    local_only: Cell<bool>,
    workspace: WeakEntity<Workspace>,
    automatic: Cell<bool>,
    queue: Arc<futures::lock::Mutex<()>>,
}

pub(in crate::ios) fn attach(
    editor: &mut Editor,
    workspace: WeakEntity<Workspace>,
    paired: bool,
    library: snippets::Library,
) {
    let provider = Rc::new(Provider {
        paired,
        library,
        local_only: Cell::new(false),
        offers: Default::default(),
        workspace,
        automatic: Cell::new(false),
        queue: Default::default(),
    });
    if paired {
        editor.set_signature_help_provider(provider.clone());
        editor.set_on_demand_code_actions(provider.clone());
        editor.set_paired_hint_provider(provider.clone());
    }
    editor.set_completion_provider(Some(provider));
}

fn response(
    tab: &Document,
    offset: usize,
    report: Report,
    cx: &App,
) -> Result<Vec<CompletionResponse>> {
    ensure!(
        report.suggestions.len() <= 300 && server_name(&tab.path) == Some(&report.server),
        "Réponse de complétion inattendue"
    );
    let snapshot = tab.buffer.read(cx).snapshot();
    let source = snapshot.text();
    let (word, kind) = snapshot.surrounding_word(offset, Some(CharScopeContext::Completion));
    let mut completions = Vec::new();
    for Suggestion { item, text, span } in report.suggestions {
        ensure!(
            item.command.is_none()
                && item.additional_text_edits.is_none()
                && item.text_edit.is_none()
                && text.len() <= 8192
                && !text.is_empty(),
            "Cette suggestion contient une opération non prise en charge"
        );
        let span = span.unwrap_or_else(|| {
            if kind == Some(CharKind::Word) {
                Span {
                    start: word.start,
                    end: word.end,
                    insert: true,
                }
            } else {
                Span {
                    start: offset,
                    end: offset,
                    insert: false,
                }
            }
        });
        ensure!(
            span.start <= offset
                && offset <= span.end
                && source
                    .get(span.start..span.end)
                    .is_some_and(|s| !s.contains('\n')),
            "Plage de complétion invalide"
        );
        let start = snapshot.anchor_before(span.start);
        let insert_range = span.insert.then(|| start..snapshot.anchor_after(offset));
        let label = CodeLabel::fallback_for_completion(&item, tab.language.as_deref());
        completions.push(Completion {
            replace_range: start..snapshot.anchor_after(span.end),
            new_text: text,
            label,
            documentation: None,
            insert_text_mode: item.insert_text_mode,
            source: CompletionSource::Lsp {
                insert_range,
                server_id: LanguageServerId(1),
                lsp_completion: Box::new(item),
                lsp_defaults: None,
                resolved: true,
            },
            icon_path: None,
            icon_color: None,
            match_start: None,
            snippet_deduplication_key: None,
            confirm: None,
            group: None,
        });
    }
    if completions.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![CompletionResponse {
        completions,
        display_options: Default::default(),
        is_incomplete: report.partial,
    }])
}

fn completion_context(snapshot: &language::BufferSnapshot, offset: usize) -> (usize, bool) {
    let (word, kind) = snapshot.surrounding_word(offset, Some(CharScopeContext::Completion));
    let start = if kind == Some(CharKind::Word) {
        word.start
    } else {
        offset
    };
    let mut previous = snapshot.reversed_chars_at(start);
    let member = match previous.next() {
        Some('.') => true,
        Some(':') => previous.next() == Some(':'),
        _ => false,
    };
    (start, member)
}

impl CompletionProvider for Provider {
    fn is_completion_trigger(
        &self,
        buffer: &Entity<Buffer>,
        position: language::Anchor,
        text: &str,
        _: bool,
        cx: &mut Context<Editor>,
    ) -> bool {
        if text.chars().count() != 1 {
            return false;
        }
        let snapshot = buffer.read(cx).snapshot();
        let offset = language::ToOffset::to_offset(&position, &snapshot);
        let (start, trigger) = completion_context(&snapshot, offset);
        let remote = self.paired && trigger;
        let local = offset > start
            && offset - start <= 128
            && self.library.has_prefix(
                &snippets::scope(buffer.read(cx).language().map(|l| l.as_ref())),
                &snapshot.text_for_range(start..offset).collect::<String>(),
            );
        self.local_only.set(local && !remote);
        self.automatic.set(remote || local);
        remote || local
    }

    fn completions(
        &self,
        buffer: &Entity<Buffer>,
        position: language::Anchor,
        _: CompletionContext,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<Result<Vec<CompletionResponse>>> {
        let entries = self.library.entries(&snippets::scope(
            buffer.read(cx).language().map(|l| l.as_ref()),
        ));
        let templates = if entries.is_empty() {
            None
        } else {
            let classifier = buffer
                .read(cx)
                .snapshot()
                .char_classifier_at(position)
                .scope_context(Some(CharScopeContext::Completion));
            Some(editor::match_snippets(
                vec![entries],
                buffer,
                position,
                classifier,
                cx,
            ))
        };
        let local_only = self.local_only.replace(false);
        let pending = Pending::new(self, buffer, position, cx);
        let automatic = self.automatic.replace(false);
        let offset = pending.offset;
        let paired = self.paired;
        let member = if paired && templates.is_some() {
            let snapshot = buffer.read(cx).snapshot();
            let (start, member) = completion_context(&snapshot, offset);
            member.then_some((start, snapshot))
        } else {
            None
        };
        cx.spawn_in(window, async move |_, cx| {
            let local = if let Some(task) = templates {
                task.await.ok().and_then(|mut response| {
                    // Only offer snippets that matched the separator on member
                    // access. Leave Zed's word fallback available for empty replies.
                    if let Some((start, snapshot)) = member {
                        response.completions.retain(|c| {
                            language::ToOffset::to_offset(&c.replace_range.start, &snapshot) < start
                        });
                    }
                    (!response.completions.is_empty()).then_some(response)
                })
            } else {
                None
            };
            if !paired || local_only {
                return Ok(local.into_iter().collect());
            }
            if automatic {
                cx.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
            }
            pending
                .run(Method::Completion, cx, move |w, result, cx| {
                    let result =
                        result.and_then(|report| response(&w.tabs[w.active], offset, report, cx));
                    if let Some(local) = local {
                        let mut responses = result.unwrap_or_default();
                        responses.push(local);
                        return Ok(responses);
                    }
                    if !automatic {
                        match &result {
                            Err(error) => w.message(error.to_string(), true, cx),
                            Ok(items) if items.is_empty() => {
                                w.message("Aucune suggestion du serveur", false, cx)
                            }
                            _ => {}
                        }
                    }
                    result
                })
                .await
        })
    }
}

impl Workspace {
    pub(in crate::ios) fn show_completions(
        &mut self,
        words: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        if !words
            && self.local_tools_active()
            && self
                .tabs
                .get(self.active)
                .is_some_and(|tab| languages::is_html(tab.language_path()))
        {
            self.local_language_command("complete", window, cx);
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.editor.read(cx).read_only(cx) {
            self.message(storage::READ_ONLY, true, cx);
            return;
        }
        self.focus(window, cx);
        let words = words
            || (self.navigation_server().is_none()
                && self
                    .snippets
                    .entries(&snippets::scope(tab.language.as_deref()))
                    .is_empty());
        tab.editor.update(cx, |editor, cx| {
            if words {
                editor.show_word_completions(&actions::ShowWordCompletions, window, cx);
            } else {
                editor.show_completions(&actions::ShowCompletions, window, cx);
            }
        });
        cx.notify();
    }
}

// Both UI surfaces use the same draft snapshot, freshness checks and SSH permit.
struct Pending {
    owner: WeakEntity<Workspace>,
    queue: Arc<futures::lock::Mutex<()>>,
    buffer: Entity<Buffer>,
    snapshot: language::BufferSnapshot,
    offset: usize,
}
impl Pending {
    fn new(
        provider: &Provider,
        buffer: &Entity<Buffer>,
        position: language::Anchor,
        cx: &App,
    ) -> Self {
        let snapshot = buffer.read(cx).snapshot();
        let offset = language::ToOffset::to_offset(&position, &snapshot);
        Self {
            owner: provider.workspace.clone(),
            queue: provider.queue.clone(),
            buffer: buffer.clone(),
            snapshot,
            offset,
        }
    }
    async fn run<T: Default>(
        self,
        method: Method,
        cx: &mut gpui::AsyncWindowContext,
        apply: impl FnOnce(&mut Workspace, Result<Report>, &mut Context<Workspace>) -> Result<T>,
    ) -> Result<T> {
        let Self {
            owner,
            queue,
            buffer,
            snapshot,
            offset,
        } = self;
        let permit = queue.lock_owned().await;
        let current = |w: &Workspace, window: &mut Window, cx: &mut App| {
            (method == Method::InlayHint || (!w.busy && w.accepts_editor_commands(window, cx)))
                && w.tabs.get(w.active).is_some_and(|tab| {
                    tab.buffer == buffer
                        && tab.semantic_server().is_some()
                        && tab.buffer.read(cx).text_snapshot().version() == snapshot.version()
                        && (method == Method::InlayHint || cursor(tab, cx) == offset)
                        && tab
                            .editor
                            .update(cx, |e, cx| e.marked_text_range(window, cx))
                            .is_none()
                })
        };
        let Some((remote, request, inputs)) = owner.update_in(cx, |w, window, cx| {
            if !current(w, window, cx) {
                return None;
            }
            let Project::Server(remote) = w.project.as_ref()? else {
                return None;
            };
            let name = w.navigation_server()?;
            let tab = w.tabs.get(w.active)?;
            let request = Request {
                call_root: None,
                agent_excerpts: None,
                toolchain: toolchains::selection(&w.project, &w.settings, name),
                path: tab.path.clone(),
                offset,
                method,
                change: None,
                formatting: None,
                buffers: w
                    .tabs
                    .iter()
                    .filter(|tab| server_name(&tab.path) == Some(name))
                    .map(|tab| (tab.path.clone(), tab.editor.read(cx).text(cx)))
                    .collect(),
            };
            Some((
                remote.clone(),
                request,
                (
                    diagnostics::inputs(w, name, cx),
                    toolchains::selection(&w.project, &w.settings, name),
                ),
            ))
        })?
        else {
            return Ok(T::default());
        };
        // Keep the permit until the SSH operation exits, even if a newer
        // editor request cancels its waiter while the Mac is still busy.
        let result = cx
            .background_executor()
            .spawn(async move {
                let _permit = permit;
                storage::paired_request(&remote, ssh::PairedRequest::Navigation(request))
            })
            .await;
        owner.update_in(cx, |w, window, cx| {
            if !current(w, window, cx)
                || !w.navigation_server().is_some_and(|name| {
                    diagnostics::inputs(w, name, cx) == inputs.0
                        && toolchains::selection(&w.project, &w.settings, name) == inputs.1
                })
            {
                return Ok(T::default());
            }
            let result = result.and_then(|reply| {
                let Reply::Navigation(report) = reply else {
                    anyhow::bail!("Réponse du Mac inattendue")
                };

                ensure!(
                    server_name(&w.tabs[w.active].path) == Some(report.server.as_str()),
                    "Serveur de langage inattendu"
                );
                Ok(report)
            });
            apply(w, result, cx)
        })?
    }
}

impl editor::SignatureHelpProvider for Provider {
    fn signature_help(
        &self,
        buffer: &Entity<Buffer>,
        position: language::Anchor,
        automatic: bool,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<Option<Vec<project::lsp_command::SignatureHelp>>> {
        let pending = Pending::new(self, buffer, position, cx);
        cx.spawn_in(window, async move |_, cx| {
            if automatic {
                cx.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
            }
            pending
                .run(Method::SignatureHelp, cx, move |w, result, cx| {
                    let report = match result {
                        Ok(report) => report,
                        Err(error) => {
                            if !automatic {
                                w.message(error.to_string(), true, cx);
                            }
                            return Ok(None);
                        }
                    };
                    let help = report.signature_help.and_then(|help| {
                        project::lsp_command::SignatureHelp::new(help, None, None, cx)
                    });
                    if !automatic && help.is_none() {
                        w.message("Aucune signature à cette position", false, cx);
                    }
                    Ok(help.map(|help| vec![help]))
                })
                .await
                .ok()
                .flatten()
        })
    }
}

impl Workspace {
    pub(in crate::ios) fn toggle_signatures(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() || self.navigation_server().is_none() {
            return;
        }
        self.focus(window, cx);
        self.tabs[self.active].editor.update(cx, |e, cx| {
            e.toggle_auto_signature_help_menu(&editor::actions::ToggleAutoSignatureHelp, window, cx)
        });
        cx.notify();
    }
}
