//! Keep the current patch and the file list on the same Git snapshot.
use super::*;
use crate::git_listing::Move;

#[derive(Default)]
pub(in crate::ios) struct Review {
    pub(in crate::ios) list: gpui::ScrollHandle,
    pub(in crate::ios) body: gpui::ScrollHandle,
    generation: u64,
}

fn range(page: &Comparison, selected: usize) -> std::ops::RangeInclusive<usize> {
    page.neighbors
        .iter()
        .fold(selected..=selected, |limits, (i, _)| {
            (*limits.start()).min(*i)..=(*limits.end()).max(*i)
        })
}

impl Review {
    pub(in crate::ios) fn received(&mut self, page: Option<&Comparison>) {
        self.generation = self.generation.wrapping_add(1);
        self.body = Default::default();
        self.list = Default::default();
        if let Some(page) = page
            && let Some(i) = page.selected()
        {
            self.align(page, i, true);
        }
    }

    fn align(&mut self, page: &Comparison, index: usize, jump: bool) {
        self.generation = self.generation.wrapping_add(1);
        self.list.scroll_to_item(index + 1);
        if jump {
            self.body
                .scroll_to_top_of_item(index - range(page, index).start());
        }
    }

    #[cfg(target_env = "sim")]
    pub(in crate::ios) fn top(&self, count: usize) -> usize {
        top_item(&self.body, count)
    }
}

fn top_item(scroll: &gpui::ScrollHandle, count: usize) -> usize {
    let y = scroll.bounds().top() - scroll.offset().y + px(1.);
    (1..count)
        .rev()
        .find(|&i| scroll.bounds_for_item(i).is_some_and(|b| b.top() <= y))
        .unwrap_or(0)
}

// A text hunk already has a file header in the UI. Keep meaningful metadata
// (mode changes, binary files and truncated output) even without a hunk.
fn review_patch(patch: &str) -> gpui::Div {
    if !patch.lines().any(|line| line.starts_with("@@ ")) {
        return changes(patch);
    }
    let mut body = div()
        .py_1()
        .bg(rgb(LINE))
        .font_family(".ZedMono")
        .text_size(px(13.));
    let mut header = true;
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            header = false;
        }
        if header
            && [
                "diff --git ",
                "index ",
                "--- ",
                "+++ ",
                "new file mode 100644",
                "deleted file mode 100644",
            ]
            .iter()
            .any(|key| line.starts_with(key))
        {
            continue;
        }
        let (fg, bg) = match line.as_bytes().first() {
            Some(b'+') => (GREEN, 0x23372f),
            Some(b'-') => (0xffb3ae, 0x402b32),
            Some(b'@') => (BLUE, 0x222b37),
            _ => (TEXT, LINE),
        };
        body = body.child(
            div()
                .px_3()
                .py_1()
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    body
}

pub(in crate::ios) fn listen(panel: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! navigate {
        ($name:ident, $direction:ident) => {
            cx.listener(|w, _: &git_panel::$name, _, cx| w.move_review(Move::$direction, cx))
        };
    }
    panel
        .on_action(cx.listener(|w, _: &ReviewDiff, win, cx| w.load_branch_context(false, win, cx)))
        .on_action(cx.listener(
            |w, action: &zed_actions::agent::ReviewBranchDiff, win, cx| {
                if let Err(error) = w.prepare_branch_review(action, win, cx) {
                    w.message(error.to_string(), true, cx);
                }
            },
        ))
        .on_action(navigate!(FirstEntry, First))
        .on_action(navigate!(LastEntry, Last))
        .on_action(navigate!(PreviousEntry, Previous))
        .on_action(navigate!(NextEntry, Next))
}

impl Workspace {
    pub(in crate::ios) fn split_review(
        &self,
        wide: bool,
    ) -> Option<(&Comparison, &source_control::Report)> {
        if !wide
            || !self.sidebar
            || self.panel != Panel::Git
            || self.form.is_some()
            || self.rename.is_some()
            || self.symbols.is_some()
        {
            return None;
        }
        let report = self.git_report.as_ref()?;
        let page = report.comparison.as_ref()?;
        page.patch.as_ref()?;
        page.selected()?;
        Some((page, report))
    }

    pub(in crate::ios) fn close_review(&mut self) {
        if let Some(page) = self.git_report.as_mut().and_then(|r| r.comparison.as_mut())
            && page.query.file.take().is_some()
        {
            page.patch = None;
            page.neighbors.clear();
            self.review.generation = self.review.generation.wrapping_add(1);
        }
    }

    fn move_review(&mut self, direction: Move, cx: &mut Cx) {
        let Some(page) = self.git_report.as_ref().and_then(|r| r.comparison.as_ref()) else {
            return;
        };
        let start = page.query.page * PAGE;
        let current = page.selected().map(|i| start + i);
        let target = match direction {
            Move::First => 0,
            Move::Last => page.total.saturating_sub(1),
            Move::Next => current.map_or(start, |n| n + 1),
            Move::Previous => current.map_or(start, |n| n.saturating_sub(1)),
            _ => return,
        };
        if target < page.total && Some(target) != current {
            self.select_review(target, true, cx);
        }
    }

    pub(super) fn select_review(&mut self, target: usize, jump: bool, cx: &mut Cx) {
        if self.busy || self.panel != Panel::Git || self.form.is_some() {
            return;
        }
        let Some(page) = self.git_report.as_mut().and_then(|r| r.comparison.as_mut()) else {
            return;
        };
        let index = target % PAGE;
        if page.query.page == target / PAGE && page.select_cached(index) {
            self.review.align(page, index, jump);
            cx.notify();
        } else if jump && target < page.total {
            let mut query = page.query.clone();
            query.page = target / PAGE;
            query.file = page
                .files
                .get(index)
                .filter(|_| query.page == page.query.page)
                .map(|file| file.path.clone());
            if query.file.is_none() {
                query.position = Some(index);
            }
            self.run_git(GitCommand::Compare(query), cx);
        }
    }

    pub(in crate::ios) fn review_body(
        &self,
        page: &Comparison,
        report: &source_control::Report,
        wide: bool,
        cx: &Cx,
    ) -> gpui::Div {
        let Some(selected) = page.selected() else {
            return div();
        };
        let number = page.query.page * PAGE + selected + 1;
        let mut header = row()
            .px_1()
            .flex_none()
            .h(px(44.))
            .child(
                button(
                    cx,
                    "review-back",
                    if wide { "close" } else { "arrow_left" },
                    if wide { "" } else { "Fichiers" },
                    BLUE,
                    |w, _, cx| {
                        if !w.busy {
                            w.close_review();
                            cx.notify();
                        }
                    },
                )
                .h(px(44.))
                .min_w(px(44.)),
            )
            .child(
                label(format!("{number} / {}", page.total))
                    .text_center()
                    .text_color(rgb(MUTED)),
            );
        for (next, glyph, disabled, direction) in [
            (false, "chevron_up", number == 1, Move::Previous),
            (true, "chevron_down", number == page.total, Move::Next),
        ] {
            let control = div().child(
                button(
                    cx,
                    if next {
                        "review-next"
                    } else {
                        "review-previous"
                    },
                    glyph,
                    "",
                    if disabled { MUTED } else { BLUE },
                    move |w, _, cx| {
                        if !disabled {
                            w.move_review(direction, cx)
                        }
                    },
                )
                .size(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let control = workspace_smoke::git_review_smoke::locate(control, next);
            header = header.child(control);
        }
        header = header.child(git_documents::open_button(cx, false));
        let mut view = div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .min_w_0()
            .bg(rgb(PANEL))
            .child(header);
        if !wide {
            view = view.child(self.review_caption(page, report, cx));
        }
        let owner = cx.weak_entity();
        let indices = range(page, selected);
        let start = *indices.start();
        let last = *indices.end();
        let generation = self.review.generation;
        let page_start = page.query.page * PAGE;
        let scroll = self.review.body.clone();
        let mut body = div()
            .on_children_prepainted(move |_, _, cx| {
                let top = start + top_item(&scroll, last - start + 1);
                if top == selected {
                    return;
                }
                let owner = owner.clone();
                cx.defer(move |cx| {
                    if let Err(error) = owner.update(cx, |w, cx| {
                        if generation == w.review.generation && !w.busy {
                            w.select_review(page_start + top, false, cx);
                        }
                    }) {
                        eprintln!("Git review: {error}");
                    }
                });
            })
            .id("compare-patch")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.review.body);
        for i in indices {
            let patch = if i == selected {
                page.patch.as_deref()
            } else {
                page.neighbors
                    .iter()
                    .find(|(j, _)| *j == i)
                    .map(|(_, text)| text.as_str())
            };
            let Some(patch) = patch else { continue };
            let file = &page.files[i];
            body = body.child(
                div()
                    .when(i == last, |d| d.min_h(gpui::relative(1.)))
                    .when(i == selected, |d| {
                        d.child(self.review_controls(page, report, &file.path, cx))
                    })
                    .when(i != selected, |d| {
                        d.child(
                            row()
                                .h(px(44.))
                                .gap_1()
                                .pl_3()
                                .child(icon("file", MUTED))
                                .child(label(file.path.clone()))
                                .id(("review-path", i))
                                .on_click(cx.listener(move |w, _, _, cx| {
                                    w.select_review(page_start + i, true, cx)
                                })),
                        )
                    })
                    .child(review_patch(patch)),
            );
        }
        view.child(body)
    }
}
