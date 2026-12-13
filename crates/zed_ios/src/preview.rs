use super::*;
#[path = "embedded_preview.rs"]
pub(in crate::ios) mod embedded;
use editor::{MultiBufferOffset, SelectionEffects, ToOffset};
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownOptions, MarkdownStyle};
use markdown_preview as action;
use std::{cell::OnceCell, ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ios) enum Mode {
    Single,
    Side,
    Follow,
}

#[derive(Default)]
pub(in crate::ios) struct State {
    registry: OnceCell<Arc<language::LanguageRegistry>>,
    pub(in crate::ios) view: Option<Preview>,
    pub(in crate::ios) embedded: Option<embedded::Embedded>,
}

pub(in crate::ios) struct Preview {
    pub(in crate::ios) id: gpui::EntityId,
    pub(in crate::ios) markdown: Entity<Markdown>,
    pub(in crate::ios) mode: Mode,
    pub(in crate::ios) scroll: gpui::ScrollHandle,
    pub(in crate::ios) focus: gpui::FocusHandle,
    pub(in crate::ios) viewport: gpui::Size<gpui::Pixels>,
    _observer: gpui::Subscription,
}

impl State {
    pub(in crate::ios) fn registry(&self, cx: &App) -> Arc<language::LanguageRegistry> {
        self.registry
            .get_or_init(|| languages::markdown_registry(cx))
            .clone()
    }
    pub(in crate::ios) fn set_theme(&self, theme: Arc<theme::Theme>) {
        if let Some(registry) = self.registry.get() {
            registry.set_theme(theme);
        }
    }
    pub(in crate::ios) fn single_focus(&self, tab: &Document) -> Option<&gpui::FocusHandle> {
        self.view
            .as_ref()
            .filter(|v| v.id == tab.editor.entity_id() && v.mode == Mode::Single)
            .map(|v| &v.focus)
            .or_else(|| {
                self.embedded
                    .as_ref()
                    .filter(|v| v.id == tab.editor.entity_id() && v.mode == Mode::Single)
                    .map(|v| &v.focus)
            })
    }
    pub(in crate::ios) fn hide_single(&mut self) {
        if self
            .embedded
            .as_ref()
            .is_some_and(|v| v.mode == Mode::Single)
        {
            self.embedded = None;
        }
        if self.view.as_ref().is_some_and(|v| v.mode == Mode::Single) {
            self.view = None;
        }
    }
}

fn caret(editor: &Editor, cx: &App) -> usize {
    let snapshot = editor.buffer().read(cx).read(cx);
    editor
        .selections
        .newest_anchor()
        .head()
        .to_offset(&snapshot)
        .0
}

impl Workspace {
    pub(super) fn markdown_active(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| languages::markdown(&t.path))
    }
    fn current_preview(&self) -> Option<&Preview> {
        let tab = self.tabs.get(self.active)?;
        self.preview
            .view
            .as_ref()
            .filter(|v| v.id == tab.editor.entity_id() && languages::markdown(&tab.path))
    }
    fn attach_preview(&mut self, mode: Mode, heading: &str, cx: &mut Cx) {
        let tab = &self.tabs[self.active];
        let id = tab.editor.entity_id();
        let cursor = caret(tab.editor.read(cx), cx);
        let source = tab.editor.read(cx).text(cx);
        let registry = self.preview.registry(cx);
        let markdown = cx.new(|cx| {
            Markdown::new_with_options(
                source.into(),
                Some(registry),
                None,
                MarkdownOptions {
                    parse_html: true,
                    parse_heading_slugs: true,
                    render_metadata_blocks: true,
                    render_mermaid_diagrams: true,
                    ..Default::default()
                },
                cx,
            )
        });
        let observer = cx.observe(&markdown, move |w, markdown, cx| {
            if let Some(tab) = w
                .tabs
                .get(w.active)
                .filter(|tab| tab.editor.entity_id() == id)
                && !markdown.read(cx).is_parsing()
            {
                let index = caret(tab.editor.read(cx), cx);
                markdown.update(cx, |m, cx| {
                    m.set_active_root_for_source_index(Some(index), cx)
                });
            }
            cx.notify();
        });
        markdown.update(cx, |m, cx| {
            if !heading.is_empty() {
                m.scroll_to_heading_when_parsed(heading.to_string().into(), cx);
            } else if cursor > 0 {
                m.request_autoscroll_to_source_index(cursor, cx);
            }
        });
        self.preview.embedded = None;
        self.preview.view = Some(Preview {
            id,
            markdown,
            mode,
            focus: cx.focus_handle(),
            scroll: gpui::ScrollHandle::new(),
            viewport: Default::default(),
            _observer: observer,
        });
    }
    pub(in crate::ios) fn open_markdown(
        &mut self,
        mode: Mode,
        heading: &str,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.form.is_some() || self.busy || !self.markdown_active() {
            return;
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.compact_panel = false;
        self.attach_preview(mode, heading, cx);
        if let Some(view) = self.current_preview() {
            window.focus(&view.focus, cx);
            window.dismiss_virtual_keyboard();
        }
        cx.notify();
    }
    pub(super) fn reconcile_markdown(&mut self, _window: &mut Window, cx: &mut Cx) {
        let Some(view) = self.preview.view.as_ref() else {
            return;
        };
        if self.current_preview().is_some() {
            return;
        }
        if view.mode == Mode::Follow && self.markdown_active() {
            self.attach_preview(Mode::Follow, "", cx);
        } else if view.mode != Mode::Follow
            || !self.tabs.iter().any(|t| t.editor.entity_id() == view.id)
        {
            self.preview.view = None;
        }
    }
    pub(in crate::ios) fn close_preview(&mut self, window: &mut Window, cx: &mut Cx) {
        self.preview.embedded = None;
        self.preview.view = None;
        self.focus(window, cx);
        cx.notify();
    }
    pub(in crate::ios) fn sync_markdown(
        &mut self,
        editor: &Entity<Editor>,
        edited: bool,
        window: &Window,
        cx: &mut Cx,
    ) {
        let Some(view) = self
            .preview
            .view
            .as_ref()
            .filter(|v| v.id == editor.entity_id())
        else {
            return;
        };
        let e = editor.read(cx);
        let offset = caret(e, cx);
        let source = edited.then(|| e.text(cx));
        let focused = editor.focus_handle(cx).is_focused(window);
        view.markdown.update(cx, |m, cx| {
            if let Some(source) = source {
                m.replace(source, cx);
            }
            if focused {
                m.set_active_root_for_source_index(Some(offset), cx);
                if view.mode != Mode::Single {
                    m.request_autoscroll_to_source_index(offset, cx);
                }
            }
        });
    }

    fn source_for_preview(
        &self,
        token: gpui::EntityId,
        source: &str,
        cx: &App,
    ) -> Result<Entity<Editor>> {
        ensure!(
            !self.busy && self.form.is_none(),
            "Une opération est en cours"
        );
        let v = self
            .current_preview()
            .filter(|v| v.markdown.entity_id() == token)
            .context("Aperçu fermé")?;
        let editor = &self.tabs[self.active].editor;
        ensure!(
            !v.markdown.read(cx).is_parsing() && editor.read(cx).text(cx) == source,
            "L’aperçu a changé. Réessayez."
        );
        Ok(editor.clone())
    }
    pub(in crate::ios) fn toggle_markdown_task(
        &mut self,
        token: gpui::EntityId,
        source: &str,
        range: Range<usize>,
        checked: bool,
        window: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        let editor = self.source_for_preview(token, source, cx)?;
        let current = source.get(range.clone()).context("Case inconnue")?;
        ensure!(
            if checked {
                current == "[ ]"
            } else {
                current.eq_ignore_ascii_case("[x]")
            },
            "Case modifiée"
        );
        editor.update(cx, |e, cx| {
            ensure!(!e.read_only(cx), storage::READ_ONLY);
            ensure!(
                e.marked_text_range(window, cx).is_none(),
                "Terminez la saisie"
            );
            e.finalize_last_transaction(cx);
            e.transact(window, cx, |e, _, cx| {
                e.edit(
                    [(
                        MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                        if checked { "[x]" } else { "[ ]" },
                    )],
                    cx,
                );
            });
            e.finalize_last_transaction(cx);
            Ok(())
        })
    }

    pub(in crate::ios) fn markdown_link(
        &mut self,
        token: gpui::EntityId,
        source: &str,
        href: &str,
        window: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        self.source_for_preview(token, source, cx)?;
        let tab = &self.tabs[self.active];
        let (path, heading) = crate::markdown_link::resolve(&tab.path, href)?;
        storage::validate(&path)?;
        let preview = self.current_preview().context("Aperçu fermé")?;
        if tab.path == path {
            if heading.is_empty() {
                preview.scroll.set_offset(Default::default());
            } else {
                ensure!(
                    preview
                        .markdown
                        .update(cx, |m, cx| m.scroll_to_heading(&heading, cx))
                        .is_some(),
                    "Titre introuvable"
                );
            }
            cx.notify();
            return Ok(());
        }
        let mode = preview.mode;
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.activate(i, window, cx);
            if languages::markdown(&path) {
                self.open_markdown(mode, &heading, window, cx);
            }
        } else {
            let project = self.project.clone().context("Projet fermé")?;
            self.start(
                project,
                path,
                Operation::Read,
                Some(Completion::Markdown(mode, heading)),
                window,
                cx,
            );
        }
        Ok(())
    }
}

pub(in crate::ios) fn split_axis(size: gpui::Size<gpui::Pixels>) -> Option<bool> {
    panes::layout(
        size.width.into(),
        size.height.into(),
        size.width >= px(548.),
    )
}

impl Preview {
    fn scroll_by(&self, delta: gpui::Pixels, cx: &mut Cx) {
        let mut offset = self.scroll.offset();
        offset.y = (offset.y - delta).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(offset);
        cx.notify();
    }
}

impl Workspace {
    fn markdown_panel(&self, v: &Preview, window: &Window, cx: &Cx) -> gpui::Div {
        let token = v.markdown.entity_id();
        let parsed = v.markdown.read(cx).parsed_markdown_snapshot();
        let owner = cx.weak_entity();
        let source = parsed.source.clone();
        let link_owner = owner.clone();
        let link_source = source.clone();
        let task_owner = owner.clone();
        let task_source = source.clone();
        // Markdown owns its GPUI entity during pointer callbacks. Dispatch on the
        // next frame and recheck the document and exact parsed text before editing.
        let element = MarkdownElement::new(
            v.markdown.clone(),
            MarkdownStyle::themed(MarkdownFont::Preview, window, cx),
        )
        .input_focus_handle(v.focus.clone())
        .scroll_handle(v.scroll.clone())
        .show_root_block_markers()
        .code_block_renderer(markdown::CodeBlockRenderer::Default {
            copy_button_visibility: markdown::CopyButtonVisibility::AlwaysVisible,
            wrap_button_visibility: markdown::WrapButtonVisibility::AlwaysVisible,
            border: false,
        })
        .image_resolver(|_, _| None)
        .on_url_click(move |href, window, _| {
            let owner = link_owner.clone();
            let source = link_source.clone();
            window.on_next_frame(move |window, cx| {
                let _ = owner.update(cx, |w, cx| {
                    if let Err(e) = w.markdown_link(token, &source, &href, window, cx) {
                        w.message(e.to_string(), true, cx);
                    }
                });
            });
        })
        .on_checkbox_toggle(move |range, checked, window, _| {
            let owner = task_owner.clone();
            let source = task_source.clone();
            window.on_next_frame(move |window, cx| {
                let _ = owner.update(cx, |w, cx| {
                    if let Err(e) =
                        w.toggle_markdown_task(token, &source, range, checked, window, cx)
                    {
                        w.message(e.to_string(), true, cx);
                    }
                });
            });
        })
        .on_source_click(move |ix, count, window, _| {
            let owner = owner.clone();
            let source = source.clone();
            window.on_next_frame(move |window, cx| {
                let _ = owner.update(cx, |w, cx| {
                    if let Ok(editor) = w.source_for_preview(token, &source, cx)
                        && source.is_char_boundary(ix)
                    {
                        editor.update(cx, |e, cx| {
                            let p = MultiBufferOffset(ix);
                            e.change_selections(
                                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                                window,
                                cx,
                                |s| s.select_ranges([p..p]),
                            );
                        });
                        if count == 2 {
                            w.close_preview(window, cx);
                        }
                    }
                });
            });
            false
        });
        let focus = v.focus.clone();
        let controls = row()
            .h(px(44.))
            .flex_none()
            .pl_3()
            .gap_1()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .child(icon("file_markdown", BLUE))
            .child(label(match v.mode {
                Mode::Follow => "Aperçu suivi",
                _ => "Aperçu Markdown",
            }))
            .child(
                button(
                    cx,
                    "md-layout",
                    if split_axis(v.viewport).is_none() {
                        "code"
                    } else if v.mode == Mode::Single {
                        "split"
                    } else {
                        "eye"
                    },
                    "",
                    BLUE,
                    |w, window, cx| {
                        if let Some(view) = &mut w.preview.view {
                            if split_axis(view.viewport).is_none() {
                                if view.mode == Mode::Single {
                                    view.mode = Mode::Side;
                                }
                                w.focus(window, cx);
                                cx.notify();
                                return;
                            }
                            view.mode = if view.mode == Mode::Single {
                                Mode::Side
                            } else {
                                Mode::Single
                            };
                            window.focus(&view.focus, cx);
                            cx.notify();
                        }
                    },
                )
                .size(px(44.)),
            )
            .child(
                button(cx, "md-close", "close", "", TEXT, |w, window, cx| {
                    w.close_preview(window, cx)
                })
                .size(px(44.)),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(cx.theme().colors().editor_background)
            .key_context("MarkdownPreview")
            .track_focus(&v.focus)
            .on_action(
                cx.listener(|w, _: &action::CloseAndReturnToEditor, window, cx| {
                    w.close_preview(window, cx)
                }),
            )
            .on_action(cx.listener(|w, _: &action::ScrollUp, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(px(-22.), cx)
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollDown, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(px(22.), cx)
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollPageUp, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(-v.scroll.bounds().size.height, cx)
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollPageDown, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(v.scroll.bounds().size.height, cx)
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollToTop, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(-v.scroll.max_offset().y, cx)
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollToBottom, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(v.scroll.max_offset().y, cx)
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollUpByItem, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(
                        -v.scroll
                            .bounds_for_item(v.scroll.top_item())
                            .map_or(px(22.), |b| b.size.height),
                        cx,
                    )
                }
            }))
            .on_action(cx.listener(|w, _: &action::ScrollDownByItem, _, cx| {
                if let Some(v) = w.current_preview() {
                    v.scroll_by(
                        v.scroll
                            .bounds_for_item(v.scroll.top_item())
                            .map_or(px(22.), |b| b.size.height),
                        cx,
                    )
                }
            }))
            .child(controls)
            .child(
                div()
                    .id("md-body")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&v.scroll)
                    .p_3()
                    .capture_any_mouse_down(move |_, window, cx| {
                        window.focus(&focus, cx);
                        window.dismiss_virtual_keyboard();
                    })
                    .child(element),
            )
    }

    pub(super) fn preview_field(&self, field: gpui::Div, window: &Window, cx: &Cx) -> gpui::Div {
        let (id, mode, focus, viewport, panel) = if let Some(view) = self.current_preview() {
            (
                view.id,
                view.mode,
                &view.focus,
                view.viewport,
                self.markdown_panel(view, window, cx),
            )
        } else if let Some(view) = self.current_embedded() {
            (
                view.id,
                view.mode,
                &view.focus,
                view.viewport,
                view.panel(cx),
            )
        } else {
            return self.pane_field(field, cx);
        };
        let owner = cx.weak_entity();
        let content = if mode == Mode::Single {
            panel
        } else if let Some(across) = split_axis(viewport) {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .gap_px()
                .bg(rgb(LINE))
                .when(!across, |d| d.flex_col())
                .child(field)
                .child(panel)
        } else if focus.is_focused(window) {
            panel
        } else {
            let target = focus.clone();
            div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(field)
                .child(
                    div()
                        .absolute()
                        .top_1()
                        .right_1()
                        .bg(rgb(PANEL))
                        .rounded_md()
                        .child(
                            button(cx, "preview-show", "eye", "", BLUE, move |_, window, cx| {
                                window.focus(&target, cx);
                                window.dismiss_virtual_keyboard();
                                cx.notify();
                            })
                            .size(px(44.)),
                        ),
                )
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .on_children_prepainted(move |children, window, _| {
                let Some(size) = children.first().map(|b| b.size) else {
                    return;
                };
                if size != viewport {
                    let owner = owner.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = owner.update(cx, |w, cx| {
                            if let Some(v) = w.preview.view.as_mut().filter(|v| v.id == id) {
                                v.viewport = size;
                            } else if let Some(v) =
                                w.preview.embedded.as_mut().filter(|v| v.id == id)
                            {
                                v.viewport = size;
                            } else {
                                return;
                            }
                            cx.notify();
                        });
                    });
                }
            })
            .child(div().flex().size_full().min_w_0().min_h_0().child(content))
    }
}
