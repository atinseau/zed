use super::tools_view::note;
use super::*;
use finder::Destination;
use workspace::{SplitDirection, pane};
impl Workspace {
    pub(super) fn finder_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        use theme::ActiveTheme;
        let finder = &self.finder;
        let mut panel = panel
            .key_context("FileFinder")
            .on_modifiers_changed(cx.listener(Workspace::finder_modifiers));
        macro_rules! action {
            ($kind:ty,|$w:ident,$win:ident,$cx:ident|$body:expr) => {
                panel = panel.capture_action(cx.listener(|$w, _: &$kind, $win, $cx| {
                    if $w.palette_target($win, $cx) == 0 {
                        $cx.propagate();
                        return;
                    }
                    $cx.stop_propagation();
                    $body
                }));
            };
        }
        action!(finder::SelectPrevious, |w, win, cx| w.cycle_finder(
            Command::Previous,
            win,
            cx
        ));
        action!(finder::OpenWithoutDismiss, |w, win, cx| w.open_matches(
            Destination::Stay,
            win,
            cx
        ));
        action!(picker::MultiSelectNext, |w, win, cx| w.mark_match(
            w.finder.selected,
            true,
            win,
            cx
        ));
        action!(picker::ToggleMultiSelect, |w, win, cx| w.finder_multi(cx));
        action!(picker::ToggleActionsMenu, |w, win, cx| w.finder_menu(cx));
        action!(zed_actions::search::ToggleIncludeIgnored, |w, win, cx| w
            .finder_ignored(cx));
        action!(pane::SplitRight, |w, win, cx| w.open_matches(
            Destination::Split(SplitDirection::Right),
            win,
            cx
        ));
        action!(pane::SplitDown, |w, win, cx| w.open_matches(
            Destination::Split(SplitDirection::Down),
            win,
            cx
        ));
        action!(pane::SplitLeft, |w, win, cx| w.open_matches(
            Destination::Split(SplitDirection::Left),
            win,
            cx
        ));
        action!(pane::SplitUp, |w, win, cx| w.open_matches(
            Destination::Split(SplitDirection::Up),
            win,
            cx
        ));
        let header = header
            .pl_1()
            .h(px(46.))
            .child(form_field(cx.theme()).child(self.input.clone()))
            .child(control(
                cx,
                "finder-menu",
                if finder.menu { "close" } else { "ellipsis" },
                "",
                BLUE,
                |w, win, cx| {
                    w.finder_menu(cx);
                    if w.finder.menu {
                        win.dismiss_virtual_keyboard();
                    }
                },
            ));
        let panel = panel.child(header);
        if finder.menu {
            let menu = div()
                .id("finder-options")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(control(
                    cx,
                    "finder-multi",
                    if finder.multi {
                        "check"
                    } else {
                        "check_double"
                    },
                    "Sélection multiple",
                    TEXT,
                    |w, _, cx| w.finder_multi(cx),
                ))
                .child(control(
                    cx,
                    "finder-ignored",
                    if finder.ignored { "check" } else { "circle" },
                    "Fichiers ignorés",
                    if finder.ignored { BLUE } else { TEXT },
                    |w, _, cx| w.finder_ignored(cx),
                ))
                .when(!finder.rows.is_empty(), |menu| {
                    menu.child(control(
                        cx,
                        "finder-stay",
                        "plus",
                        "Ouvrir et continuer",
                        BLUE,
                        |w, win, cx| w.open_matches(Destination::Stay, win, cx),
                    ))
                    .when(!self.tabs.is_empty(), |menu| {
                        menu.child(note("Ouvrir dans un volet", MUTED)).child(
                            row()
                                .justify_around()
                                .child(split(cx, "finder-left", "arrow_left", SplitDirection::Left))
                                .child(split(cx, "finder-up", "arrow_up", SplitDirection::Up))
                                .child(split(cx, "finder-down", "arrow_down", SplitDirection::Down))
                                .child(split(
                                    cx,
                                    "finder-right",
                                    "arrow_right",
                                    SplitDirection::Right,
                                )),
                        )
                    })
                });
            return panel.child(menu);
        }
        let mut list = div()
            .id("finder-results")
            .track_scroll(&self.action_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let revision = finder.revision;
        if finder.pending() {
            list = list.child(note("Recherche…", BLUE));
        } else if self.input.read(cx).text(cx).len() > 1024 {
            list = list.child(note("Recherche trop longue", ORANGE));
        } else if finder.rows.is_empty() && finder.message.is_empty() {
            list = list.child(note("Aucun fichier trouvé", MUTED));
        }
        for (index, path) in finder.rows.iter().enumerate() {
            let open = self.tabs.iter().find(|t| t.path == *path);
            let detail = if parent(path).is_empty() {
                "Racine du projet"
            } else {
                parent(path)
            };
            let item = row()
                .id(("finder-row", index))
                .gap_2()
                .px_3()
                .min_h(px(48.))
                .py_1()
                .when(index == finder.selected, |el| el.bg(rgb(SELECT)))
                .when(finder.multi, |item| {
                    item.child(if finder.marked.contains(path) {
                        icon("check", BLUE)
                    } else {
                        icon("circle", MUTED)
                    })
                })
                .when(!finder.multi, |item| item.child(file_icon(path)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(leaf(path).to_owned()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(detail.to_owned()),
                        ),
                )
                .when_some(open, |el, tab| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(BLUE))
                            .child(if tab.dirty { "Modifié" } else { "Ouvert" }),
                    )
                })
                .when(open.is_none() && finder.recent(path), |el| {
                    el.child(icon("clock", MUTED))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_path(revision, index, window, cx)
                }));
            let item = div().flex_none().child(item);
            #[cfg(target_env = "sim")]
            let item = if index == 0 {
                workspace_smoke::agent_diagnostics_smoke::locate("finder-first", item)
            } else {
                item
            };
            list = list.child(item);
        }
        if !finder.message.is_empty() {
            list = list.child(note(finder.message.clone(), ORANGE));
        }
        panel
            .when(finder.opening.is_some(), |panel| {
                panel.child(note("Ouverture…", BLUE))
            })
            .when(!finder.failure.is_empty(), |panel| {
                panel.child(note(finder.failure.clone(), ORANGE))
            })
            .child(list)
            .when(finder.multi, |panel| {
                panel.child(
                    row()
                        .h(px(44.))
                        .flex_none()
                        .bg(rgb(TITLE))
                        .px_1()
                        .child(control(
                            cx,
                            "finder-clear",
                            "close",
                            "",
                            MUTED,
                            |w, _, cx| w.finder_multi(cx),
                        ))
                        .child(label(if finder.marked.len() == 1 {
                            "1 fichier".to_owned()
                        } else {
                            format!("{} fichiers", finder.marked.len())
                        }))
                        .child(control(
                            cx,
                            "finder-open",
                            "",
                            "Ouvrir",
                            BLUE,
                            |w, win, cx| w.finder_key(Command::Confirm, win, cx),
                        )),
                )
            })
    }
}

fn control(
    cx: &Cx,
    id: &'static str,
    glyph: &'static str,
    title: &'static str,
    tint: u32,
    callback: impl Fn(&mut Workspace, &mut Window, &mut Cx) + 'static,
) -> gpui::Div {
    let element = div().flex_none().child(
        button(cx, id, glyph, title, tint, callback)
            .min_w(px(44.))
            .h(px(44.)),
    );
    #[cfg(target_env = "sim")]
    let element = workspace_smoke::agent_diagnostics_smoke::locate(id, element);
    element
}

fn split(cx: &Cx, id: &'static str, glyph: &'static str, direction: SplitDirection) -> gpui::Div {
    control(cx, id, glyph, "", BLUE, move |w, win, cx| {
        w.open_matches(Destination::Split(direction), win, cx)
    })
}
