use super::*;

impl editor::PairedHintProvider for Provider {
    fn hints(
        &self,
        buffer: &Entity<Buffer>,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<Vec<project::InlayHint>> {
        let pending = Pending::new(
            self,
            buffer,
            buffer.read(cx).text_snapshot().anchor_before(0usize),
            cx,
        );
        let snapshot = pending.snapshot.clone();
        cx.spawn_in(window, async move |_, cx| {
            if !manual {
                cx.background_executor()
                    .timer(Duration::from_millis(650))
                    .await;
            }
            pending
                .run(Method::InlayHint, cx, move |w, result, cx| {
                    let report = match result {
                        Ok(report) => report,
                        Err(error) => {
                            if manual {
                                w.message(error.to_string(), true, cx);
                            }
                            return Ok(Vec::new());
                        }
                    };
                    if report.hints.len() > 512 {
                        w.message("Trop d’indices pour ce fichier", true, cx);
                        return Ok(Vec::new());
                    }
                    let mut hints = Vec::new();
                    let mut partial = report.partial;
                    for item in report.hints {
                        if valid_hint(&item)
                            && let Ok(hint) = project::InlayHint::from_paired_lsp(
                                item,
                                &snapshot,
                                LanguageServerId(1),
                            )
                        {
                            hints.push(hint);
                        } else {
                            partial = true;
                        }
                    }
                    if manual && partial {
                        w.message("Certains indices sont indisponibles", false, cx);
                    } else if manual && hints.is_empty() {
                        w.message("Aucun indice dans ce fichier", false, cx);
                    }
                    Ok(hints)
                })
                .await
                .unwrap_or_default()
        })
    }
}

fn valid_hint(item: &lsp::InlayHint) -> bool {
    let lsp::InlayHintLabel::String(label) = &item.label else {
        return false;
    };
    !label.trim().is_empty()
        && label.len() <= 1024
        && !label.chars().any(char::is_control)
        && item
            .text_edits
            .as_ref()
            .is_none_or(|edits| (1..=32).contains(&edits.len()))
}

impl Workspace {
    pub(in crate::ios) fn accept_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() || self.navigation_server().is_none() {
            return;
        }
        self.focus(window, cx);
        let changed = self.tabs[self.active].editor.update(cx, |editor, cx| {
            let before = editor.inlay_hints_enabled() && editor.has_editable_paired_hint();
            editor.accept_inlay_hint(&actions::AcceptInlayHint, window, cx);
            before && !editor.has_editable_paired_hint()
        });
        if !changed {
            self.message("Sélectionnez un indice modifiable", false, cx);
        }
    }
}
