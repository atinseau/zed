use super::*;
use git::blame::BlameEntry;
use gpui::{AnyElement, Pixels, Task, WeakEntity};
use source_control::blame::Source;
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

#[derive(Default)]
pub(super) struct State {
    pub gutter: bool,
    pub inline: bool,
    pub detail: Rc<RefCell<Option<BlameEntry>>>,
    source: Option<Arc<Source>>,
    pending: Option<Task<()>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Gutter,
    Inline,
    Inspect,
    Commit,
    Refresh,
}

struct Renderer {
    owner: WeakEntity<Workspace>,
    editor: gpui::EntityId,
    detail: Rc<RefCell<Option<BlameEntry>>>,
}

impl Renderer {
    fn control(
        &self,
        base: gpui::Div,
        id: impl Into<gpui::ElementId>,
        entry: &BlameEntry,
    ) -> AnyElement {
        let owner = self.owner.clone();
        let editor = self.editor;
        let sha = entry.sha.to_string();
        base.id(id)
            .hover(|d| d.bg(rgb(0x36475d)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let _ = owner.update(cx, |w, cx| {
                    if w.tabs
                        .get(w.active)
                        .is_some_and(|t| t.editor.entity_id() == editor)
                    {
                        w.show_blame_commit(sha.clone(), window, cx);
                    }
                });
            })
            .into_any_element()
    }
}

fn color(entry: &BlameEntry) -> u32 {
    [0x82b9f4, 0x9ac989, 0xe5ab72, 0xc9a4ff, 0xe68c9e, 0x71d2ce][u32::from(entry.sha) as usize % 6]
}

fn byline(entry: &BlameEntry) -> String {
    let date = entry
        .author_time
        .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map(|t| t.format("%d/%m/%Y").to_string())
        .unwrap_or_default();
    format!("{} · {}", entry.author.as_deref().unwrap_or("—"), date)
}

fn caption(entry: &BlameEntry) -> String {
    format!(
        "{} · {}",
        byline(entry),
        entry.summary.as_deref().unwrap_or_default()
    )
}

impl editor::BufferBlameRenderer for Renderer {
    fn gutter_width(&self) -> Pixels {
        px(92.)
    }

    fn gutter(
        &self,
        row: u32,
        entry: Option<BlameEntry>,
        height: Pixels,
        continuation: bool,
    ) -> AnyElement {
        let base = div()
            .flex()
            .items_center()
            .gap_1()
            .h(height)
            .w(self.gutter_width())
            .pr_1()
            .text_size(px(10.))
            .overflow_hidden();
        let Some(entry) = entry else {
            return base.text_color(rgb(0x939aac)).child("—").into_any_element();
        };
        let base = base.border_l_2().pl_1().border_color(rgb(color(&entry)));
        if continuation {
            return self.control(base, ("git-author", row as usize), &entry);
        }
        let base = base
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(color(&entry)))
                    .child(entry.sha.to_string()[..6].to_owned()),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(0xacb5c5))
                    .child(entry.author.clone().unwrap_or_default()),
            );
        #[cfg(target_env = "sim")]
        let base = workspace_smoke::locate_blame(base, row);
        self.control(base, ("git-author", row as usize), &entry)
    }

    fn inline_overflow(&self, entry: Option<&BlameEntry>, window: &mut Window) {
        let mut detail = self.detail.borrow_mut();
        if detail.as_ref().map(|e| e.sha) != entry.map(|e| e.sha) {
            *detail = entry.cloned();
            let owner = self.owner.clone();
            window.on_next_frame(move |_, cx| {
                let _ = owner.update(cx, |_, cx| cx.notify());
            });
        }
    }

    fn inline(&self, entry: &BlameEntry) -> AnyElement {
        let base = div()
            .text_size(px(11.))
            .text_color(rgb(color(entry)))
            .whitespace_nowrap()
            .child(caption(entry));
        self.control(base, "git-inline", entry)
    }
}

fn entries(source: &Source, draft: &str) -> Result<Vec<BlameEntry>> {
    source
        .map(draft)?
        .into_iter()
        .map(|span| {
            let commit = source.commits.get(span.commit).context("Commit inconnu")?;
            Ok(BlameEntry {
                sha: commit.sha.parse()?,
                range: span.start as u32..span.end as u32,
                original_line_number: span.original as u32,
                author: Some(commit.author.clone()),
                author_mail: None,
                author_time: Some(commit.time),
                author_tz: None,
                committer_name: None,
                committer_email: None,
                committer_time: None,
                committer_tz: None,
                summary: Some(commit.summary.clone()),
                previous: None,
                filename: span.file,
                boundary: span.boundary,
            })
        })
        .collect()
}

impl Workspace {
    pub(super) fn blame_footer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let state = &self.tabs.get(self.active)?.blame;
        if !state.inline {
            return None;
        }
        let detail = state.detail.borrow();
        let entry = detail.as_ref()?;
        let sha = entry.sha.to_string();
        Some(
            div()
                .id("blame-footer")
                .flex()
                .flex_none()
                .items_center()
                .h(px(44.))
                .gap_2()
                .px_3()
                .bg(rgb(0x252930))
                .text_size(px(12.))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(color(entry)))
                        .child(sha[..7].to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .text_color(rgb(0xacb5c5))
                                .child(byline(entry)),
                        )
                        .child(
                            div()
                                .truncate()
                                .child(entry.summary.clone().unwrap_or_default()),
                        ),
                )
                .child("›")
                .on_click(
                    cx.listener(move |w, _, window, cx| {
                        w.show_blame_commit(sha.clone(), window, cx)
                    }),
                )
                .into_any_element(),
        )
    }

    fn show_blame_commit(&mut self, sha: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.git_supported() {
            return;
        }
        self.reveal_git(window, cx);
        self.run_git(GitCommand::BlameCommit(sha), cx);
    }

    pub(super) fn invalidate_blame(&mut self, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            tab.blame = State::default();
            tab.editor.update(cx, |e, cx| e.clear_buffer_blame(cx));
        }
    }

    pub(super) fn remap_blame(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor == *editor && tab.blame.source.is_some())
        else {
            return;
        };
        self.schedule_blame(index, None, true, window, cx);
    }

    pub(super) fn blame_action(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.git_supported() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let state = &mut tab.blame;
        match action {
            Action::Gutter => state.gutter = !state.gutter,
            Action::Inline => state.inline = !state.inline,
            Action::Refresh => state.source = None,
            _ => {}
        }
        if !state.inline && !state.gutter && !matches!(action, Action::Inspect | Action::Commit) {
            *state = State::default();
            tab.editor.update(cx, |e, cx| e.clear_buffer_blame(cx));
            cx.notify();
            return;
        }
        if state.source.is_none() {
            self.message("Attribution Git…", false, cx);
        }
        self.schedule_blame(self.active, Some(action), false, window, cx);
    }

    fn schedule_blame(
        &mut self,
        index: usize,
        action: Option<Action>,
        debounce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let tab = &mut self.tabs[index];
        let path = tab.path.clone();
        let editor = tab.editor.clone();
        let cached = tab.blame.source.clone();
        tab.blame.pending = Some(cx.spawn_in(window, async move |owner, cx| {
            let fetched: Result<Arc<Source>> = if let Some(source) = cached {
                if debounce {
                    cx.background_executor()
                        .timer(Duration::from_millis(280))
                        .await;
                }
                Ok(source)
            } else {
                cx.background_executor()
                    .spawn(async move {
                        let report = storage::git(
                            &project,
                            source_control::Request {
                                command: GitCommand::Blame(path.clone()),
                                revision: String::new(),
                            },
                        )?;
                        let source = report
                            .attribution
                            .context("Attribution absente. Actualisez le service Git.")?;
                        ensure!(source.path == path, "Chemin d’attribution inattendu");
                        Ok(Arc::new(source))
                    })
                    .await
            };
            let result = async {
                let source = fetched?;
                let (version, text) = owner.read_with(cx, |w, cx| -> Result<_> {
                    let tab = w
                        .tabs
                        .iter()
                        .find(|t| t.editor == editor)
                        .context("Onglet fermé")?;
                    let buffer = tab.buffer.read(cx);
                    ensure!(buffer.len() <= 512 * 1024, "Attribution limitée à 512 Kio");
                    Ok((
                        buffer.text_snapshot().version().clone(),
                        tab.editor.read(cx).text(cx),
                    ))
                })??;
                let data = source.clone();
                let rows = cx
                    .background_executor()
                    .spawn(async move { entries(&data, &text) })
                    .await?;
                Ok::<_, anyhow::Error>((source, version, rows))
            }
            .await;
            let _ = owner.update_in(cx, |w, window, cx| {
                let Some(i) = w.tabs.iter().position(|t| t.editor == editor) else {
                    return;
                };
                let active = i == w.active;
                let outcome = (|| -> Result<_> {
                    let (source, version, rows) = result?;
                    let tab = &mut w.tabs[i];
                    tab.blame.source = Some(source);
                    if *tab.buffer.read(cx).text_snapshot().version() != version {
                        w.schedule_blame(i, action, true, window, cx);
                        return Ok(None);
                    }
                    let state = &tab.blame;
                    let transient = !state.gutter && !state.inline;
                    let renderer = Rc::new(Renderer {
                        owner: cx.weak_entity(),
                        editor: editor.entity_id(),
                        detail: state.detail.clone(),
                    });
                    let at_cursor = editor.update(cx, |e, cx| -> Result<_> {
                        e.set_buffer_blame(rows, renderer, state.gutter, state.inline, window, cx)?;
                        let current = e.buffer_blame_at_cursor(cx);
                        if transient {
                            e.clear_buffer_blame(cx);
                        }
                        Ok(current)
                    })?;
                    if transient {
                        tab.blame.source = None;
                    }
                    Ok(Some(at_cursor))
                })();
                match outcome {
                    Ok(Some(entry)) if active && action.is_some() => {
                        w.notice.clear();
                        if matches!(action, Some(Action::Inspect | Action::Commit)) {
                            if let Some(entry) = entry {
                                if action == Some(Action::Inspect) {
                                    w.message(
                                        format!(
                                            "{} · {}",
                                            entry
                                                .sha
                                                .to_string()
                                                .chars()
                                                .take(8)
                                                .collect::<String>(),
                                            caption(&entry)
                                        ),
                                        false,
                                        cx,
                                    );
                                } else {
                                    w.show_blame_commit(entry.sha.to_string(), window, cx);
                                }
                            } else {
                                w.message("Ligne sans commit", false, cx);
                            }
                        }
                    }
                    Err(error) => {
                        w.tabs[i].blame.source = None;
                        w.tabs[i].blame.gutter = false;
                        w.tabs[i].blame.inline = false;
                        editor.update(cx, |e, cx| e.clear_buffer_blame(cx));
                        if active {
                            w.message(format!("Git · {error:#}"), true, cx);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
