//! A chronological, virtualized transcript. Search and highlights use source byte
//! offsets, including when a Markdown answer renders a link as just its label.
use super::*;
use crate::buffer_find::Options;
use gpui::{ListAlignment, ListOffset, ListState};
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownOptions, MarkdownStyle};
use std::ops::Range;

pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("agent::ScrollOutputPageUp", "Agent · Page précédente"),
    ("agent::ScrollOutputPageDown", "Agent · Page suivante"),
    (
        "agent::ScrollOutputLineUp",
        "Agent · Monter de trois lignes",
    ),
    (
        "agent::ScrollOutputLineDown",
        "Agent · Descendre de trois lignes",
    ),
    ("agent::ScrollOutputToTop", "Agent · Début du fil"),
    ("agent::ScrollOutputToBottom", "Agent · Fin du fil"),
    (
        "agent::ScrollOutputToPreviousMessage",
        "Agent · Question précédente",
    ),
    (
        "agent::ScrollOutputToNextMessage",
        "Agent · Question suivante",
    ),
    ("agent::ToggleSearch", "Agent · Chercher dans le fil"),
    (
        "agent::DismissThreadSearch",
        "Agent · Fermer la recherche du fil",
    ),
    (
        "agent::SelectNextThreadMatch",
        "Agent · Résultat suivant dans le fil",
    ),
    (
        "agent::SelectPreviousThreadMatch",
        "Agent · Résultat précédent dans le fil",
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Question(usize),
    Answer,
    Tool {
        id: uuid::Uuid,
        expanded: Option<bool>,
    },
}
fn format_for(role: Role) -> MarkdownOptions {
    MarkdownOptions {
        parse_links_only: role != Role::Answer,
        ..Default::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Hit {
    row: usize,
    local: usize,
    start: usize,
}

pub(crate) struct Output {
    docs: Vec<Entity<Markdown>>,
    roles: Vec<Role>,
    pub(crate) list: ListState,
    pub(crate) field: Entity<Editor>,
    _subscription: gpui::Subscription,
    pub(crate) searching: bool,
    pub(crate) options: Options,
    pub(crate) error: Option<String>,
    task: Option<gpui::Task<()>>,
    hits: Vec<Hit>,
    active: usize,
    confirm_removal: Option<uuid::Uuid>,
    pub(crate) save_error: Option<String>,
}

impl agent::Thread {
    pub(crate) fn can_read(&self) -> bool {
        self.library.is_none()
            && self.profiles.is_none()
            && self.proposal.is_none()
            && self
                .pending
                .as_ref()
                .is_none_or(|p| !p.edit && p.permission.is_none())
            && (!self.record.turns.is_empty() || self.pending.is_some())
    }
    fn entries(&self) -> impl Iterator<Item = (Role, std::borrow::Cow<'_, str>)> {
        self.record
            .turns
            .iter()
            .map(|(q, a)| (q, a))
            .chain(self.pending.iter().map(|p| (&p.prompt, &p.preview)))
            .enumerate()
            .flat_map(|(turn, (q, a))| {
                let tools = self
                    .activity
                    .iter()
                    .chain(
                        self.record
                            .saved_tools
                            .iter()
                            .filter(|a| !self.activity.iter().any(|b| b.id == a.id)),
                    )
                    .filter(move |call| call.turn == turn)
                    .map(|call| {
                        (
                            Role::Tool {
                                id: call.id,
                                expanded: call.shared.as_ref().map(|_| call.open),
                            },
                            call.visible(),
                        )
                    });
                std::iter::once((Role::Question(turn), q.as_str().into()))
                    .chain(tools)
                    .chain(std::iter::once((Role::Answer, a.as_str().into())))
            })
    }

    pub(crate) fn toggle_result(&mut self, id: uuid::Uuid, was_open: bool, cx: &mut Cx) {
        let Some(access) = self
            .activity
            .iter_mut()
            .find(|call| call.id == id)
            .or_else(|| self.record.saved_tools.iter_mut().find(|a| a.id == id))
            .filter(|a| a.shared.is_some() && a.open == was_open)
        else {
            return;
        };
        access.open = !was_open;
        if let Some(o) = self.output.as_mut() {
            o.confirm_removal = None;
        }
        self.refresh_output(cx);
        cx.notify();
    }

    /// Keep a reader's place when more tokens arrive. Permission prompts and
    /// edit proposals always take precedence over an open search.
    pub(crate) fn refresh_output(&mut self, cx: &mut Cx) {
        let Some(mut out) = self.output.take() else {
            return;
        };
        if !self.can_read() {
            return;
        }
        let mut changed = false;
        let mut entries = self.entries();
        for (i, doc) in out.docs.iter().enumerate() {
            let Some((role, source)) = entries.next() else {
                return;
            };
            if doc.read(cx).source().as_ref() != source.as_ref() {
                out.roles[i] = role;
                out.list.remeasure_items(i..i + 1);
                doc.update(cx, |md, cx| {
                    md.clear_search_highlights(cx);
                    md.replace(source.into_owned(), cx);
                });
                changed = true;
            }
        }
        if entries.next().is_some() {
            return;
        }
        drop(entries);
        if changed && out.searching {
            out.scan(true, cx);
        }
        self.output = Some(out);
    }
}

impl Output {
    pub(crate) fn drop_saved_tool(&mut self, id: uuid::Uuid, cx: &mut Cx) {
        if let Some(i) = self
            .roles
            .iter()
            .position(|r| matches!(r,Role::Tool{id:k,..} if *k==id))
        {
            self.roles.remove(i);
            self.docs.remove(i);
            self.list.splice(i..i + 1, 0);
            self.scan(false, cx);
        }
    }

    pub(crate) fn position(&self) -> (usize, usize) {
        (
            if self.hits.is_empty() {
                0
            } else {
                self.active + 1
            },
            self.hits.len(),
        )
    }
    fn scan(&mut self, passive: bool, cx: &mut Cx) {
        self.task = None;
        self.error = None;
        if !passive {
            self.hits.clear();
            self.active = 0;
            for doc in &self.docs {
                doc.update(cx, |md, cx| md.clear_search_highlights(cx));
            }
        }
        let query = self.field.read(cx).text(cx);
        if !self.searching || query.is_empty() {
            return;
        }
        let options = self.options.clone();
        let sources: Vec<_> = self
            .docs
            .iter()
            .zip(self.roles.iter().copied())
            .map(|(d, role)| {
                let m = d.read(cx);
                (role, m.source().clone(), m.parsed_markdown_snapshot())
            })
            .collect();
        let field = self.field.entity_id();
        self.task = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_spawn(async move {
                    let pattern = options.pattern(&query)?;
                    let mut count = 0;
                    let mut rows = Vec::new();
                    for (role, s, parsed) in sources {
                        let mut matches = pattern.search_str(&s);
                        if !matches.is_empty() && role == Role::Answer {
                            let hidden = if parsed.source() == &s {
                                parsed.non_rendered_source_ranges()
                            } else {
                                markdown::parse_non_rendered_source_ranges(&s, format_for(role))
                            };
                            matches = markdown::filter_non_rendered_matches(matches, &hidden);
                        }
                        count += matches.len();
                        ensure!(count <= 50000, "Trop de résultats. Précisez le motif.");
                        rows.push(matches);
                    }
                    Ok::<_, anyhow::Error>(rows)
                })
                .await;
            let _ = view.update(cx, |w, cx| {
                let Some(out) = w
                    .tabs
                    .iter_mut()
                    .filter_map(|t| t.thread.output.as_mut())
                    .find(|o| o.field.entity_id() == field && o.searching)
                else {
                    return;
                };
                match result {
                    Ok(rows) => out.install(rows, passive, cx),
                    Err(e) => {
                        out.install(Vec::new(), false, cx);
                        out.error = Some(e.to_string());
                    }
                }
                out.task = None;
                cx.notify();
            });
        }));
    }

    fn install(&mut self, rows: Vec<Vec<Range<usize>>>, passive: bool, cx: &mut Cx) {
        let old = self.hits.get(self.active).copied();
        self.hits.clear();
        let mut ranges = rows.into_iter();
        for (row, doc) in self.docs.iter().enumerate() {
            let matches = ranges.next().unwrap_or_default();
            self.hits
                .extend(matches.iter().enumerate().map(|(local, m)| Hit {
                    row,
                    local,
                    start: m.start,
                }));
            doc.update(cx, |md, cx| md.set_search_highlights(matches, None, cx));
        }
        let index = old
            .and_then(|hit| self.hits.iter().position(|m| *m == hit))
            .unwrap_or(0);
        self.select(index, !passive, cx);
    }

    fn select(&mut self, index: usize, reveal: bool, cx: &mut Cx) {
        if let Some(old) = self.hits.get(self.active) {
            self.docs[old.row].update(cx, |m, cx| m.set_active_search_highlight(None, cx));
        }
        self.active = index;
        if let Some(hit) = self.hits.get(index) {
            self.docs[hit.row].update(cx, |m, cx| {
                m.set_active_search_highlight(Some(hit.local), cx);
                if reveal {
                    m.request_autoscroll_to_source_index(hit.start, cx);
                }
            });
            // The list caches bounds of previously measured offscreen rows.
            // Markdown can only reveal a source offset after its row is laid out.
            let viewport = self.list.viewport_bounds();
            if reveal
                && self
                    .list
                    .bounds_for_item(hit.row)
                    .is_none_or(|b| b.bottom() <= viewport.top() || b.top() >= viewport.bottom())
            {
                self.list.scroll_to(ListOffset {
                    item_ix: hit.row,
                    offset_in_item: px(0.),
                });
            }
        }
    }

    fn step(&mut self, previous: bool, cx: &mut Cx) {
        let n = self.hits.len();
        if n > 0 {
            self.select(
                (self.active + if previous { n - 1 } else { 1 }) % n,
                true,
                cx,
            );
        }
        cx.notify();
    }

    fn scroll(&self, key: &str, win: &Window) {
        let list = &self.list;
        let pos = list.logical_scroll_top();
        let page = list.viewport_bounds().size.height * 0.9;
        let line = win.line_height() * 3.;
        let jump = |item_ix| {
            list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            })
        };
        match key {
            "agent::ScrollOutputPageUp" => list.scroll_by(-page),
            "agent::ScrollOutputPageDown" => list.scroll_by(page),
            "agent::ScrollOutputLineUp" => list.scroll_by(-line),
            "agent::ScrollOutputLineDown" => list.scroll_by(line),
            "agent::ScrollOutputToTop" => jump(0),
            "agent::ScrollOutputToBottom" => list.scroll_to_end(),
            "agent::ScrollOutputToPreviousMessage" => {
                let previous = self
                    .roles
                    .iter()
                    .take(pos.item_ix)
                    .rposition(|r| matches!(r, Role::Question(_)));
                jump(previous.unwrap_or(0))
            }
            "agent::ScrollOutputToNextMessage" => {
                if let Some((next, _)) = self
                    .roles
                    .iter()
                    .enumerate()
                    .skip(pos.item_ix + 1)
                    .find(|(_, r)| matches!(r, Role::Question(_)))
                {
                    jump(next)
                } else {
                    list.scroll_to_end()
                }
            }
            _ => {}
        }
    }
}

impl Workspace {
    pub(crate) fn output_command(&mut self, key: &str, win: &mut Window, cx: &mut Cx) {
        if self.form.is_some() {
            return;
        }
        let Some(t) = self
            .tabs
            .get(self.active)
            .map(|t| &t.thread)
            .filter(|t| t.can_read())
        else {
            return;
        };
        let opening = t.output.is_none();
        if opening {
            if !key.starts_with("agent::ScrollOutput")
                && !matches!(key, "agent::ToggleSearch" | "results")
            {
                return;
            }
            let registry = self.preview.registry(cx);
            let (roles, docs): (Vec<_>, Vec<_>) = t
                .entries()
                .map(|(role, source)| {
                    let doc = cx.new(|cx| {
                        Markdown::new_with_options(
                            source.into_owned().into(),
                            Some(registry.clone()),
                            None,
                            format_for(role),
                            cx,
                        )
                    });
                    (role, doc)
                })
                .unzip();
            let list = ListState::new(docs.len(), ListAlignment::Top, px(240.));
            let field = cx.new(|cx| {
                let mut field = Editor::single_line(win, cx);
                field.set_placeholder_text("Chercher dans le fil", win, cx);
                field
            });
            let subscription =
                cx.subscribe_in(&field, win, |w, editor, event: &EditorEvent, _, cx| {
                    let Some(out) = w
                        .tabs
                        .get_mut(w.active)
                        .and_then(|t| t.thread.output.as_mut())
                        .filter(|o| o.searching && editor == &o.field)
                    else {
                        return;
                    };
                    match event {
                        EditorEvent::BufferEdited => {
                            out.scan(false, cx);
                            cx.notify();
                        }
                        EditorEvent::InputIgnored { text }
                            if matches!(text.as_ref(), "\n" | "\r") =>
                        {
                            out.step(false, cx)
                        }
                        _ => {}
                    }
                });
            let thread = &mut self.tabs[self.active].thread;
            thread.options = false;
            thread.output = Some(Output {
                docs,
                roles,
                list,
                field,
                _subscription: subscription,
                searching: false,
                options: Options::default(),
                error: None,
                task: None,
                hits: vec![],
                active: 0,
                confirm_removal: None,
                save_error: None,
            });
        }
        let t = &mut self.tabs[self.active].thread;
        let Some(o) = t.output.as_mut() else { return };
        self.panel = Panel::Agent;
        self.sidebar = true;
        self.compact_panel = true;
        match key {
            "results" => {
                if let Some(i) = o.roles.iter().position(|r| matches!(r, Role::Tool { .. })) {
                    o.list.scroll_to(ListOffset {
                        item_ix: i,
                        offset_in_item: px(0.),
                    });
                }
                self.show_review(win, cx);
            }
            "agent::DismissThreadSearch" if !o.searching => {
                t.output = None;
                self.show_review(win, cx);
            }
            "exit-output" => {
                t.output = None;
                self.show_review(win, cx);
            }
            "agent::ToggleSearch" | "search::FocusSearch" => {
                if !o.searching {
                    o.searching = true;
                    o.scan(false, cx);
                }
                win.focus(&o.field.focus_handle(cx), cx);
                win.request_virtual_keyboard();
            }
            "agent::DismissThreadSearch" => {
                o.searching = false;
                o.scan(false, cx);
                self.show_review(win, cx);
            }
            "agent::SelectNextThreadMatch" | "agent::SelectPreviousThreadMatch" => {
                o.step(key == "agent::SelectPreviousThreadMatch", cx);
                win.focus(&o.field.focus_handle(cx), cx);
            }
            "search::ToggleCaseSensitive" | "search::ToggleWholeWord" | "search::ToggleRegex" => {
                match key {
                    "search::ToggleCaseSensitive" => o.options.case ^= true,
                    "search::ToggleWholeWord" => o.options.word ^= true,
                    _ => o.options.regex ^= true,
                }
                o.scan(false, cx);
            }
            _ => {
                if opening && (key.ends_with("PageDown") || key.ends_with("LineDown")) {
                    let field = o.field.entity_id();
                    let page = key.ends_with("PageDown");
                    cx.on_next_frame(win, move |w, win, cx| {
                        if let Some(o) = w
                            .tabs
                            .get(w.active)
                            .and_then(|t| t.thread.output.as_ref())
                            .filter(|o| o.field.entity_id() == field)
                        {
                            o.scroll(
                                if page {
                                    "agent::ScrollOutputPageDown"
                                } else {
                                    "agent::ScrollOutputLineDown"
                                },
                                win,
                            );
                            cx.notify();
                        }
                    });
                } else {
                    o.scroll(key, win);
                }
                if !o.searching {
                    self.show_review(win, cx);
                }
            }
        }
        cx.notify();
    }
}

#[path = "saved_tools.rs"]
mod saved_tools;

pub(crate) fn disclosure(
    view: gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    expanded: Option<bool>,
) -> gpui::Div {
    let Some(open) = expanded else {
        return row()
            .size(px(44.))
            .flex_none()
            .justify_center()
            .child(icon("x_circle", ORANGE));
    };
    let toggle = div().flex_none().child(
        row()
            .id(gpui::SharedString::from(format!("access-{id}")))
            .size(px(44.))
            .justify_center()
            .rounded_md()
            .hover(|s| s.bg(rgb(SELECT)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |w, cx| {
                    if w.form.is_none()
                        && w.panel == Panel::Agent
                        && let Some(t) = w.tabs.get_mut(w.active)
                    {
                        t.thread.toggle_result(id, open, cx);
                    }
                });
            })
            .child(icon(
                if open {
                    "chevron_down"
                } else {
                    "chevron_right"
                },
                BLUE,
            )),
    );
    #[cfg(target_env = "sim")]
    let toggle = workspace_smoke::tool_card_smoke::locate(id, toggle);
    toggle
}

pub(crate) fn control(cx: &Cx, key: &'static str, glyph: &str, on: bool) -> gpui::Div {
    let b = div().flex_none().child(
        button(
            cx,
            key,
            glyph,
            "",
            if on { BLUE } else { TEXT },
            move |w, win, cx| w.output_command(key, win, cx),
        )
        .h(px(44.))
        .min_w(px(44.))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .when(on, |b| b.bg(rgb(SELECT))),
    );
    #[cfg(target_env = "sim")]
    let b = workspace_smoke::thread_search_smoke::locate(key, b);
    b
}

impl Output {
    pub(crate) fn panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        thread: &agent::Thread,
        cx: &Cx,
    ) -> gpui::Div {
        let button = |key, icon| control(cx, key, icon, false);
        let mut header = header
            .pl_0()
            .h(px(48.))
            .child(button("exit-output", "chevron_left"));
        let mut root = if self.searching {
            header = header
                .child(form_field(cx.theme()).child(self.field.clone()))
                .child(button("agent::DismissThreadSearch", "close"));
            let (ix, n) = self.position();
            let count = if self.task.is_some() {
                "…".to_string()
            } else {
                format!("{ix}/{n}")
            };
            let bar = row()
                .h(px(44.))
                .flex_none()
                .child(control(
                    cx,
                    "search::ToggleCaseSensitive",
                    "case_sensitive",
                    self.options.case,
                ))
                .child(control(
                    cx,
                    "search::ToggleWholeWord",
                    "whole_word",
                    self.options.word,
                ))
                .child(control(
                    cx,
                    "search::ToggleRegex",
                    "regex",
                    self.options.regex,
                ))
                .child(
                    label(count)
                        .text_center()
                        .text_color(rgb(MUTED))
                        .text_size(px(12.)),
                )
                .child(button("agent::SelectPreviousThreadMatch", "arrow_up"))
                .child(button("agent::SelectNextThreadMatch", "arrow_down"));
            panel.child(header).child(bar)
        } else {
            panel.child(
                header
                    .child(label("Conversation"))
                    .child(button("agent::ScrollOutputToPreviousMessage", "arrow_up"))
                    .child(button("agent::ScrollOutputToNextMessage", "arrow_down"))
                    .child(button("agent::ToggleSearch", "magnifying_glass")),
            )
        };
        if let Some(id) = thread.pending.as_ref().map(|p| p.id) {
            root = root.child(
                row()
                    .pl_3()
                    .flex_none()
                    .child(label("Réponse en cours…"))
                    .child(
                        super::button(
                            cx,
                            "stop-output",
                            "stop",
                            "Arrêter",
                            0xffb3ae,
                            move |w, _, cx| w.stop_agent(id, cx),
                        )
                        .h(px(44.)),
                    ),
            );
        }
        if let Some(error) = self.save_error.as_ref().or(self.error.as_ref()) {
            root = root.child(div().px_2().text_color(rgb(ORANGE)).child(error.clone()));
        }
        let actions = saved_tools::Actions::new(thread, self, cx);
        let docs = self.docs.clone();
        let roles = self.roles.clone();
        let view = cx.entity().downgrade();
        root.child(
            gpui::list(self.list.clone(), move |i, window, cx| {
                let role = roles[i];
                let style = MarkdownStyle::themed(MarkdownFont::Preview, window, cx);
                let caption = |s: String, color| {
                    div()
                        .text_size(px(12.))
                        .mb_1()
                        .text_color(rgb(color))
                        .child(s)
                };
                let row = div().w_full().min_w_0().px_3().py_2();
                let row = match role {
                    Role::Question(n) => row
                        .bg(rgb(TITLE))
                        .child(caption(format!("Vous · {}", n + 1), BLUE)),
                    Role::Answer => row.child(caption("Agent".into(), MUTED)),
                    Role::Tool { id, expanded } => row
                        .pl_0()
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .flex()
                        .items_start()
                        .child(disclosure(view.clone(), id, expanded))
                        .when(
                            expanded == Some(false) && actions.saved.contains(&id),
                            |r| r.child(div().pt_1().pr_1().child(icon("pin", GREEN))),
                        ),
                };
                let row = row.child(
                    div().min_w_0().flex_1().child(
                        MarkdownElement::new(docs[i].clone(), style)
                            .image_resolver(|_, _| None)
                            .on_url_click(move |href, _, cx| {
                                if !matches!(role, Role::Tool { .. })
                                    && (href.starts_with("https://") || href.starts_with("http://"))
                                {
                                    cx.open_url(&href)
                                }
                            }),
                    ),
                );
                match role {
                    Role::Tool {
                        id,
                        expanded: Some(true),
                    } => div()
                        .child(row)
                        .children(actions.controls(id))
                        .into_any_element(),
                    _ => row.into_any_element(),
                }
            })
            .flex_1()
            .min_h_0()
            .w_full(),
        )
    }
}
pub(crate) fn bind(cx: &mut App) {
    use zed_actions::agent::*;
    let panel = Some("DuoAgent && !DuoThreadSearch");
    let field = Some("DuoThreadSearch > Editor");
    cx.bind_keys([
        KeyBinding::new("cmd-f", ToggleSearch, panel),
        KeyBinding::new("cmd-f", search::FocusSearch, Some("DuoThreadSearch")),
        KeyBinding::new("cmd-g", SelectNextThreadMatch, Some("DuoThreadSearch")),
        KeyBinding::new(
            "cmd-shift-g",
            SelectPreviousThreadMatch,
            Some("DuoThreadSearch"),
        ),
        KeyBinding::new("escape", DismissThreadSearch, Some("DuoThreadSearch")),
        KeyBinding::new("cmd-f", search::FocusSearch, field),
        KeyBinding::new("cmd-g", SelectNextThreadMatch, field),
        KeyBinding::new("cmd-shift-g", SelectPreviousThreadMatch, field),
        KeyBinding::new("enter", SelectNextThreadMatch, field),
        KeyBinding::new("shift-enter", SelectPreviousThreadMatch, field),
        KeyBinding::new("escape", DismissThreadSearch, field),
        KeyBinding::new("escape", DismissThreadSearch, Some("DuoTranscript")),
        KeyBinding::new("cmd-alt-c", search::ToggleCaseSensitive, field),
        KeyBinding::new("cmd-alt-w", search::ToggleWholeWord, field),
        KeyBinding::new("cmd-alt-x", search::ToggleRegex, field),
        KeyBinding::new("pageup", ScrollOutputPageUp, panel),
        KeyBinding::new("ctrl-pageup", ScrollOutputPageUp, Some("DuoAgent")),
        KeyBinding::new("ctrl-pageup", ScrollOutputPageUp, field),
        KeyBinding::new("pagedown", ScrollOutputPageDown, panel),
        KeyBinding::new("ctrl-pagedown", ScrollOutputPageDown, Some("DuoAgent")),
        KeyBinding::new("ctrl-pagedown", ScrollOutputPageDown, field),
        KeyBinding::new("up", ScrollOutputLineUp, panel),
        KeyBinding::new("ctrl-alt-up", ScrollOutputLineUp, Some("DuoAgent")),
        KeyBinding::new("ctrl-alt-up", ScrollOutputLineUp, field),
        KeyBinding::new("down", ScrollOutputLineDown, panel),
        KeyBinding::new("ctrl-alt-down", ScrollOutputLineDown, Some("DuoAgent")),
        KeyBinding::new("ctrl-alt-down", ScrollOutputLineDown, field),
        KeyBinding::new("home", ScrollOutputToTop, panel),
        KeyBinding::new("ctrl-home", ScrollOutputToTop, Some("DuoAgent")),
        KeyBinding::new("ctrl-home", ScrollOutputToTop, field),
        KeyBinding::new("end", ScrollOutputToBottom, panel),
        KeyBinding::new("ctrl-end", ScrollOutputToBottom, Some("DuoAgent")),
        KeyBinding::new("ctrl-end", ScrollOutputToBottom, field),
        KeyBinding::new("shift-pageup", ScrollOutputToPreviousMessage, panel),
        KeyBinding::new(
            "ctrl-alt-pageup",
            ScrollOutputToPreviousMessage,
            Some("DuoAgent"),
        ),
        KeyBinding::new("ctrl-alt-pageup", ScrollOutputToPreviousMessage, field),
        KeyBinding::new("shift-pagedown", ScrollOutputToNextMessage, panel),
        KeyBinding::new(
            "ctrl-alt-pagedown",
            ScrollOutputToNextMessage,
            Some("DuoAgent"),
        ),
        KeyBinding::new("ctrl-alt-pagedown", ScrollOutputToNextMessage, field),
    ]);
}

pub(super) fn listen(p: gpui::Div, cx: &Cx, searching: bool) -> gpui::Div {
    macro_rules! command {
        ($name:ident) => {
            cx.listener(|w, _: &zed_actions::agent::$name, win, cx| {
                w.output_command(concat!("agent::", stringify!($name)), win, cx)
            })
        };
    }
    p.on_action(command!(ScrollOutputPageUp))
        .on_action(command!(ScrollOutputPageDown))
        .on_action(command!(ScrollOutputLineUp))
        .on_action(command!(ScrollOutputLineDown))
        .on_action(command!(ScrollOutputToTop))
        .on_action(command!(ScrollOutputToBottom))
        .on_action(command!(ScrollOutputToPreviousMessage))
        .on_action(command!(ScrollOutputToNextMessage))
        .on_action(command!(ToggleSearch))
        .on_action(command!(DismissThreadSearch))
        .on_action(command!(SelectNextThreadMatch))
        .on_action(command!(SelectPreviousThreadMatch))
        .when(searching, |p| {
            p.on_action(cx.listener(|w, _: &search::FocusSearch, win, cx| {
                w.output_command("search::FocusSearch", win, cx)
            }))
            .on_action(cx.listener(|w, _: &search::ToggleCaseSensitive, win, cx| {
                w.output_command("search::ToggleCaseSensitive", win, cx)
            }))
            .on_action(cx.listener(|w, _: &search::ToggleWholeWord, win, cx| {
                w.output_command("search::ToggleWholeWord", win, cx)
            }))
            .on_action(cx.listener(|w, _: &search::ToggleRegex, win, cx| {
                w.output_command("search::ToggleRegex", win, cx)
            }))
        })
}
