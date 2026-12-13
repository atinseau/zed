use super::*;
use project::{CodeAction, LspAction, ProjectTransaction};
use std::ops::Range;

#[derive(Deserialize)]
pub(in crate::ios::semantic) struct Fix {
    title: String,
    edits: Vec<Edit>,
}

#[derive(Deserialize)]
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

pub(super) struct Offers {
    snapshot: language::BufferSnapshot,
    inputs: BTreeMap<String, [u8; 32]>,
    offset: usize,
    choices: Vec<(CodeAction, Vec<Edit>)>,
}

impl Fix {
    fn valid(&self, source: &str) -> bool {
        !self.title.trim().is_empty()
            && self.title.len() <= 1024
            && !self.title.chars().any(char::is_control)
            && (1..=100).contains(&self.edits.len())
            && self
                .edits
                .windows(2)
                .all(|p| p[0].end <= p[1].start && p[0].start < p[1].start)
            && self.edits.iter().all(|edit| {
                edit.text.len() <= 65536
                    && !edit.text.contains(['\0', '\r'])
                    && source
                        .get(edit.start..edit.end)
                        .is_some_and(|old| old.len() <= 65536 && old != edit.text)
            })
    }
}

impl editor::CodeActionProvider for Provider {
    fn id(&self) -> Arc<str> {
        "paired-mac".into()
    }

    fn code_actions(
        &self,
        buffer: &Entity<Buffer>,
        range: Range<language::Anchor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let pending = Pending::new(self, buffer, range.start, cx);
        let offset = pending.offset;
        let snapshot = pending.snapshot.clone();
        let offers = self.offers.clone();
        offers.borrow_mut().take();
        window.spawn(cx, async move |cx| {
            pending
                .run(Method::CodeAction, cx, move |w, result, cx| {
                    let report = match result {
                        Ok(report) => report,
                        Err(error) => {
                            w.message(error.to_string(), true, cx);
                            return Ok(vec![]);
                        }
                    };
                    let source = snapshot.text();
                    if report.fixes.len() > 40 || report.fixes.iter().any(|fix| !fix.valid(&source))
                    {
                        w.message("Corrections invalides. Aucun changement.", true, cx);
                        return Ok(vec![]);
                    }
                    if report.fixes.is_empty() {
                        w.message(
                            if report.partial {
                                "Aucune correction compatible avec ce brouillon"
                            } else {
                                "Aucune correction à cet endroit"
                            },
                            false,
                            cx,
                        );
                        return Ok(vec![]);
                    }
                    let inputs = diagnostics::inputs(w, &report.server, cx);
                    let choices: Vec<_> = report
                        .fixes
                        .into_iter()
                        .map(|fix| {
                            let action = CodeAction {
                                range: range.clone(),
                                server_id: LanguageServerId(1),
                                resolved: true,
                                lsp_action: LspAction::Action(Box::new(lsp::CodeAction {
                                    title: fix.title,
                                    data: Some(serde_json::Value::String(
                                        uuid::Uuid::new_v4().to_string(),
                                    )),
                                    ..Default::default()
                                })),
                            };
                            (action, fix.edits)
                        })
                        .collect();
                    let items = choices.iter().map(|(action, _)| action.clone()).collect();
                    *offers.borrow_mut() = Some(Offers {
                        snapshot,
                        inputs,
                        offset,
                        choices,
                    });
                    Ok(items)
                })
                .await
        })
    }

    fn apply_code_action(
        &self,
        buffer: Entity<Buffer>,
        action: CodeAction,
        _push_to_history: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<ProjectTransaction>> {
        let owner = self.workspace.clone();
        let offers = self.offers.borrow_mut().take();
        window.spawn(cx, async move |cx| {
            owner.update_in(cx, |w, window, cx| {
                let apply = || -> Result<()> {
                    let offer = offers.context("Correction expirée")?;
                    let (_, edits) = offer
                        .choices
                        .into_iter()
                        .find(|(candidate, _)| *candidate == action)
                        .context("Correction inconnue")?;
                    let tab = w.tabs.get(w.active).context("Fichier fermé")?;
                    ensure!(
                        !w.busy
                            && w.accepts_editor_commands(window, cx)
                            && tab.buffer == buffer
                            && buffer.read(cx).text_snapshot().version()
                                == offer.snapshot.version()
                            && cursor(tab, cx) == offer.offset
                            && w.navigation_server()
                                .is_some_and(
                                    |server| diagnostics::inputs(w, server, cx) == offer.inputs
                                ),
                        "Le contexte a changé. Relancez les corrections."
                    );
                    tab.editor.update(cx, |editor, cx| {
                        ensure!(
                            !editor.read_only(cx) && editor.marked_text_range(window, cx).is_none(),
                            "Saisie en cours ou fichier protégé"
                        );
                        let edits = edits.iter().map(|e| {
                            (
                                editor::MultiBufferOffset(e.start)
                                    ..editor::MultiBufferOffset(e.end),
                                e.text.as_str(),
                            )
                        });
                        editor.finalize_last_transaction(cx);
                        editor.transact(window, cx, |editor, _, cx| editor.edit(edits, cx));
                        editor.finalize_last_transaction(cx);
                        Ok(())
                    })
                };
                match apply() {
                    Ok(()) => w.message("Brouillon corrigé · ⌘Z pour annuler", false, cx),
                    Err(err) => w.message(err.to_string(), true, cx),
                }
            })?;
            Ok(ProjectTransaction::default())
        })
    }
}
