//! Inline review for a single-file editor. Resolve only in the draft. Saving,
//! staging that exact file, and committing the merge are separate operations.
use super::*;
use editor::{ConflictsOurs, ConflictsTheirs, RowHighlightOptions, SelectionEffects};
use project::{ConflictSet, ConflictSetSnapshot};
use source_control::merge;

pub(in crate::ios) struct Review {
    regions: ConflictSetSnapshot,
    revision: usize,
    selected: usize,
    malformed: bool,
}
#[derive(Clone, Copy)]
enum Pick {
    Previous,
    Next,
    Ours,
    Theirs,
    Both,
    Base,
    Close,
}

fn clear(e: &mut Editor, cx: &mut Context<Editor>) {
    e.clear_row_highlights::<ConflictsOurs>();
    e.clear_row_highlights::<ConflictsTheirs>();
    cx.notify();
}

#[cfg(target_env = "sim")]
impl Review {
    pub(in crate::ios) fn cursor(&self) -> (usize, usize, bool) {
        (self.selected, self.regions.conflicts.len(), self.malformed)
    }
}

impl Document {
    pub(in crate::ios) fn refresh_conflicts(&mut self, cx: &mut Cx) {
        let snapshot = self.buffer.read(cx).snapshot();
        let regions = ConflictSet::parse(&snapshot);
        let count = regions.conflicts.len();
        // Zed can recover a nested or incomplete region for presentation.
        // Do not guess which markers to delete in an ambiguous draft.
        let markers = snapshot
            .text()
            .lines()
            .filter(|line| merge::has_markers(line))
            .count();
        let expected = regions
            .conflicts
            .iter()
            .map(|r| 3 + usize::from(r.base.is_some()))
            .sum::<usize>();
        let selected = self
            .conflicts
            .as_ref()
            .map_or(0, |r| r.selected)
            .min(count.saturating_sub(1));
        self.conflicts = Some(Review {
            regions,
            revision: self.editor.read(cx).buffer().read(cx).read(cx).edit_count(),
            selected,
            malformed: markers != expected || count > 512,
        });
        self.highlight_conflict(false, None, cx);
    }

    fn highlight_conflict(&self, jump: bool, window: Option<&mut Window>, cx: &mut Cx) {
        self.editor.update(cx, |e, cx| {
            clear(e, cx);
            let Some(state) = self.conflicts.as_ref().filter(|s| !s.malformed) else {
                return;
            };
            let Some(region) = state.regions.conflicts.get(state.selected) else {
                return;
            };
            let map = e.buffer().read(cx).snapshot(cx);
            let Some(outer) = map.buffer_anchor_range_to_anchor_range(region.range.clone()) else {
                return;
            };
            let Some(ours) = map.buffer_anchor_range_to_anchor_range(region.ours.clone()) else {
                return;
            };
            let Some(theirs) = map.buffer_anchor_range_to_anchor_range(region.theirs.clone())
            else {
                return;
            };
            let options = RowHighlightOptions {
                include_gutter: true,
                ..Default::default()
            };
            e.highlight_rows::<ConflictsOurs>(
                outer.start..ours.end,
                |cx| cx.theme().colors().version_control_conflict_marker_ours,
                options,
                cx,
            );
            e.highlight_rows::<ConflictsTheirs>(
                theirs.start..outer.end,
                |cx| cx.theme().colors().version_control_conflict_marker_theirs,
                options,
                cx,
            );
            if jump && let Some(window) = window {
                e.change_selections(
                    SelectionEffects::scroll(Autoscroll::center()),
                    window,
                    cx,
                    |s| s.select_anchor_ranges([outer.start..outer.start]),
                );
            }
        });
    }

    pub(in crate::ios) fn start_conflicts(&mut self, window: &mut Window, cx: &mut Cx) {
        self.refresh_conflicts(cx);
        self.highlight_conflict(true, Some(window), cx);
    }

    pub(in crate::ios) fn end_conflicts(&mut self, cx: &mut Cx) {
        if self.conflicts.take().is_some() {
            self.editor.update(cx, clear);
        }
    }
}

impl Workspace {
    fn choose_conflict(
        &mut self,
        expected: (gpui::EntityId, usize, usize),
        pick: Pick,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(state) = tab.conflicts.as_mut() else {
            return;
        };
        if expected != (tab.editor.entity_id(), state.revision, state.selected)
            || state.revision != tab.editor.read(cx).buffer().read(cx).read(cx).edit_count()
        {
            self.message("Le bloc a changé. Vérifiez le conflit.", true, cx);
            return;
        }
        let count = state.regions.conflicts.len();
        if matches!(pick, Pick::Close) {
            tab.end_conflicts(cx);
        } else if count > 0 && !state.malformed {
            if matches!(pick, Pick::Previous | Pick::Next) {
                state.selected = (state.selected
                    + if matches!(pick, Pick::Next) {
                        1
                    } else {
                        count - 1
                    })
                    % count;
            } else {
                let region = &state.regions.conflicts[state.selected];
                let kept = match pick {
                    Pick::Ours => vec![region.ours.clone()],
                    Pick::Theirs => vec![region.theirs.clone()],
                    Pick::Both => vec![region.ours.clone(), region.theirs.clone()],
                    Pick::Base => region.base.clone().into_iter().collect(),
                    _ => return,
                };
                if kept.is_empty() {
                    return;
                }
                let buffer = tab.buffer.clone();
                let changed = tab.editor.update(cx, |e, cx| {
                    if e.read_only(cx) || e.marked_text_range(window, cx).is_some() {
                        return false;
                    }
                    e.finalize_last_transaction(cx);
                    e.transact(window, cx, |_, _, cx| region.resolve(buffer, &kept, cx));
                    e.finalize_last_transaction(cx);
                    true
                });
                if !changed {
                    self.message(
                        "Terminez la saisie ou vérifiez l’accès au fichier.",
                        true,
                        cx,
                    );
                    return;
                }
                tab.refresh_conflicts(cx);
            }
            tab.highlight_conflict(true, Some(window), cx);
        }
        cx.notify();
    }

    pub(super) fn jump_conflict(&mut self, next: bool, window: &mut Window, cx: &mut Cx) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(state) = &tab.conflicts else { return };
        self.choose_conflict(
            (tab.editor.entity_id(), state.revision, state.selected),
            if next { Pick::Next } else { Pick::Previous },
            window,
            cx,
        );
    }

    pub(super) fn conflict_controls(
        &self,
        tab: &Document,
        available: gpui::Pixels,
        cx: &Cx,
    ) -> Option<gpui::Div> {
        let state = tab.conflicts.as_ref()?;
        let expected = (tab.editor.entity_id(), state.revision, state.selected);
        let control = |id: &'static str, glyph: &str, label: &'static str, color, pick| {
            button(cx, id, glyph, label, color, move |w, window, cx| {
                w.choose_conflict(expected, pick, window, cx)
            })
            .h(px(42.))
        };
        let count = state.regions.conflicts.len();
        let mut line = row()
            .bg(rgb(TITLE))
            .px_1()
            .h(px(43.))
            .flex_none()
            .justify_between();
        let mut group = div().flex().flex_col().flex_none();
        if state.malformed {
            line = line.child(label("Marqueurs à vérifier").text_color(rgb(ORANGE)));
        } else if let Some(region) = state.regions.conflicts.get(state.selected) {
            if count > 1 {
                line = line.child(control(
                    "previous-conflict",
                    "chevron_left",
                    "",
                    TEXT,
                    Pick::Previous,
                ))
            }
            line = line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.))
                    .child(format!(
                        "{}/{}  {} ↔ {}",
                        state.selected + 1,
                        count,
                        region.ours_branch_name,
                        region.theirs_branch_name
                    )),
            );
            if count > 1 {
                line = line.child(control(
                    "next-conflict",
                    "chevron_right",
                    "",
                    TEXT,
                    Pick::Next,
                ))
            }
            let mut choices = row()
                .bg(rgb(PANEL))
                .px_1()
                .h(px(43.))
                .flex_none()
                .justify_between();
            for (id, caption, color, pick) in [
                ("keep-ours", "Actuel", GREEN, Pick::Ours),
                ("keep-theirs", "Entrant", BLUE, Pick::Theirs),
                ("keep-both", "Les deux", TEXT, Pick::Both),
            ] {
                choices = choices.child(control(id, "", caption, color, pick));
            }
            if region.base.is_some() {
                choices = choices.child(control("keep-base", "", "Base", MUTED, Pick::Base));
            }
            if available < px(600.) {
                group = group.child(choices)
            } else {
                line = line.child(choices.gap_2());
            }
        } else {
            line = line.child(label("Sans marqueur").text_color(rgb(GREEN)));
            if tab.dirty {
                line = line.child(button(
                    cx,
                    "save-resolution",
                    "check",
                    "Enregistrer",
                    BLUE,
                    |w, window, cx| w.save(window, cx),
                ));
            } else if self.git_supported() {
                line = line.child(button(
                    cx,
                    "review-index",
                    "git_branch",
                    "Voir Git",
                    BLUE,
                    |w, window, cx| {
                        w.reveal_git(window, cx);
                        w.run_git(GitCommand::Status, cx)
                    },
                ));
            }
        }
        Some(group.child(line.child(control("close-conflict", "close", "", TEXT, Pick::Close))))
    }

    pub(super) fn open_conflict(&mut self, path: String, window: &mut Window, cx: &mut Cx) {
        if self.busy {
            return;
        }
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.activate(i, window, cx);
            self.tabs[i].start_conflicts(window, cx);
        } else {
            self.choose(path, false, window, cx);
        }
    }

    pub(super) fn prompt_commit(&mut self, window: &mut Window, cx: &mut Cx) {
        let Some(report) = &self.git_report else {
            return;
        };
        if report.files.iter().any(|f| f.kind == "!") {
            self.message("Résolvez les conflits avant le commit", true, cx);
            return;
        }
        if report.merge_head.is_some() {
            self.present(Form::Merge(report.revision.clone()), window, cx);
        } else if report.files.iter().any(|f| f.staged) {
            self.present(Form::Commit, window, cx);
        }
    }

    pub(super) fn stage_resolution(&mut self, path: &str, cx: &mut Cx) {
        let Some(tab) = self.tabs.iter().find(|t| t.path == path) else {
            return;
        };
        if tab.dirty || tab.editor.read(cx).read_only(cx) || merge::has_markers(&tab.base) {
            self.message(
                "Enregistrez le fichier sans marqueurs avant de l’indexer.",
                true,
                cx,
            );
            return;
        }
        self.run_git(
            GitCommand::Resolve {
                path: path.to_owned(),
                digest: merge::digest(&tab.base),
            },
            cx,
        )
    }
}
