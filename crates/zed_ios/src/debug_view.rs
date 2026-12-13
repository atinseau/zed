use super::super::debug::{State, Tab, Variable};
use super::*;
use zed_actions::debug_panel;

pub(super) fn bind<T: InteractiveElement>(mut root: T, cx: &Cx) -> T {
    macro_rules! action {
        ($root:ident,$ty:ty,$w:ident,$win:ident,$ctx:ident,$body:expr) => {
            $root = $root.capture_action(cx.listener(|$w, _: &$ty, $win, $ctx| {
                if $w.form.is_none() {
                    $ctx.stop_propagation();
                    $body
                }
            }));
        };
    }
    action!(root, debugger::Start, w, win, cx, w.open_debug(win, cx));
    action!(
        root,
        editor::actions::ToggleBreakpoint,
        w,
        _win,
        cx,
        if let Some((path, line)) = w.debug_line(cx) {
            w.toggle_point(path, line, cx)
        }
    );
    action!(root, debugger::ClearAllBreakpoints, w, _win, cx, {
        w.debug.points.clear();
        w.debug.control("points", 0, cx);
        cx.notify()
    });
    macro_rules! control {
        ($ty:ty,$name:literal) => {
            action!(root, $ty, w, _win, cx, w.debug.control($name, 0, cx));
        };
    }
    control!(debugger::StepOver, "next");
    control!(debugger::StepInto, "stepIn");
    control!(debugger::StepOut, "stepOut");
    control!(debugger::Continue, "continue");
    control!(debugger::Pause, "pause");
    control!(debugger::Stop, "stop");
    macro_rules! show {
        ($ty:ty,$tab:expr) => {
            action!(root, $ty, w, win, cx, {
                w.open_debug(win, cx);
                w.debug.tab = $tab;
                cx.notify()
            });
        };
    }
    show!(debugger::FocusConsole, Tab::Console);
    show!(debugger::FocusFrames, Tab::Stack);
    show!(debugger::FocusVariables, Tab::Locals);
    show!(debugger::FocusBreakpointList, Tab::Points);
    action!(root, debugger::ToggleThreadPicker, w, win, cx, {
        w.open_debug(win, cx);
        w.debug.tab = if w.debug.tab == Tab::Threads {
            Tab::Stack
        } else {
            Tab::Threads
        };
        cx.notify()
    });
    bind_panel(root, cx)
}

fn bind_panel<T: InteractiveElement>(root: T, cx: &Cx) -> T {
    let toggle = |w: &mut Workspace, win: &mut Window, cx: &mut Cx| {
        let visible = if w.wide_layout(win) {
            w.sidebar
        } else {
            w.compact_panel
        };
        if visible && w.panel == Panel::Debug {
            w.toggle(Panel::Debug, win, cx)
        } else {
            w.open_debug(win, cx)
        }
    };
    root.on_action(cx.listener(move |w, _: &debug_panel::Toggle, win, cx| toggle(w, win, cx)))
        .on_action(cx.listener(move |w, _: &debug_panel::ToggleFocus, win, cx| toggle(w, win, cx)))
}

fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px_3()
        .py_1()
        .text_size(px(13.))
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text.into())
}

fn variables(
    list: &[Variable],
    debug: &State,
    depth: usize,
    cx: &Cx,
    budget: &mut usize,
) -> gpui::Div {
    let mut group = div();
    for var in list {
        if *budget == 0 {
            return group.child(note("Limite d’affichage atteinte", MUTED));
        }
        *budget -= 1;
        let key = var.reference;
        let children = debug.children.get(&key);
        let mut line = row()
            .gap_1()
            .min_h(px(40.))
            .pl(px(12. + depth as f32 * 10.))
            .pr_2()
            .border_b_1()
            .border_color(rgb(LINE));
        if key != 0 && depth < 6 {
            line = line.child(button(
                cx,
                ("inspect", *budget),
                if children.is_some() {
                    "chevron_down"
                } else {
                    "chevron_right"
                },
                "",
                BLUE,
                move |w, _, cx| w.debug.control("children", key, cx),
            ));
        }
        group = group.child(
            line.child(label(var.name.clone()).text_color(rgb(BLUE)))
                .child(
                    div()
                        .max_w(px(112.))
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(var.ty.clone()),
                )
                .child(div().max_w(px(120.)).truncate().child(var.value.clone())),
        );
        if depth < 6
            && let Some(children) = children
        {
            group = group.child(variables(children, debug, depth + 1, cx, budget))
        }
    }
    group
}

impl Workspace {
    pub(super) fn debug_panel(
        &self,
        panel: gpui::Div,
        mut header: gpui::Div,
        cx: &Cx,
    ) -> gpui::Div {
        let d = &self.debug;
        header = header.child(icon("debug", BLUE)).child(label("Débogueur"));
        if d.tx.is_some() {
            header = header.child(button(
                cx,
                "debug-stop",
                "stop",
                "Arrêter",
                ORANGE,
                |w, _, cx| w.debug.control("stop", 0, cx),
            ));
        } else {
            header = header.child(button(
                cx,
                "debug-refresh",
                "refresh_title",
                "",
                TEXT,
                |w, win, cx| w.open_debug(win, cx),
            ));
        }
        let mut panel = panel.child(header);
        let mut body = div()
            .id("debug-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        if d.tx.is_some() {
            let mut tools = row().flex_none().px_1().justify_between();
            if d.running {
                tools = tools.child(button(
                    cx,
                    "debug-pause",
                    "debug_pause",
                    "Pause",
                    BLUE,
                    |w, _, cx| w.debug.control("pause", 0, cx),
                ));
            } else if d.snapshot.is_some() {
                for (id, glyph, title) in [
                    ("continue", "debug_continue", "Reprendre"),
                    ("next", "debug_step_over", ""),
                    ("stepIn", "debug_step_into", ""),
                    ("stepOut", "debug_step_out", ""),
                ] {
                    tools = tools.child(button(
                        cx,
                        id,
                        glyph,
                        title,
                        if id == "continue" { GREEN } else { BLUE },
                        move |w, _, cx| w.debug.control(id, 0, cx),
                    ));
                }
            }
            panel = panel.child(tools);
        }
        body = body.child(note(
            d.message.clone(),
            if d.failed { ORANGE } else { MUTED },
        ));
        if d.tx.is_none() {
            for (i, c) in d.choices.iter().enumerate() {
                let enabled = c.launch.is_some() && d.ready;
                let mut title = row().pl_3().h(px(42.)).child(label(c.name.clone()));
                if enabled {
                    title = title.child(button(
                        cx,
                        ("launch", i),
                        "play_outlined",
                        "Lancer",
                        GREEN,
                        move |w, _, cx| w.debug_start(i, cx),
                    ));
                    #[cfg(target_env = "sim")]
                    if i == 0 {
                        title = super::super::workspace_smoke::task_smoke::mark(title, false)
                    }
                }
                body = body.child(title).child(
                    note(
                        c.detail.clone(),
                        if c.launch.is_some() { MUTED } else { ORANGE },
                    )
                    .font_family(".ZedMono")
                    .bg(rgb(LINE)),
                );
            }
        }
        if let Some(f) = d.snapshot.as_ref().and_then(|s| s.location())
            && !f.path.is_empty()
        {
            let path = f.path.clone();
            let (line, col) = (f.line, f.column);
            body = body.child(
                row()
                    .id("debug-source")
                    .pl_3()
                    .h(px(42.))
                    .gap_2()
                    .bg(rgb(SELECT))
                    .child(icon("file", BLUE))
                    .child(label(format!("{}:{line} · {}", leaf(&path), f.name)))
                    .on_click(cx.listener(move |w, _, win, cx| {
                        w.jump_task(path.clone(), finder::Position::Cursor(line, col), win, cx)
                    })),
            );
        }
        let mut tabs = row().justify_between().text_size(px(12.));
        for (tab, name) in [
            (Tab::Locals, "Locales"),
            (Tab::Stack, "Pile"),
            (Tab::Threads, "Fils"),
            (Tab::Console, "Console"),
            (Tab::Points, "Points"),
        ] {
            if matches!(tab, Tab::Locals | Tab::Stack | Tab::Threads) && d.snapshot.is_none() {
                continue;
            }
            tabs = tabs.child(
                button(
                    cx,
                    name,
                    "",
                    name,
                    if tab == d.visible_tab() { BLUE } else { MUTED },
                    move |w, _, cx| {
                        w.debug.tab = tab;
                        cx.notify()
                    },
                )
                .px_1()
                .when(tab == d.visible_tab(), |t| {
                    t.border_b_1().border_color(rgb(BLUE))
                }),
            );
        }
        body = body.child(tabs);
        match (d.visible_tab(), d.snapshot.as_ref()) {
            (Tab::Locals, Some(snapshot)) => {
                if snapshot.variables.is_empty() {
                    body = body.child(note("Aucune variable locale", MUTED))
                }
                body = body.child(
                    variables(&snapshot.variables, d, 0, cx, &mut 256)
                        .font_family(".ZedMono")
                        .text_size(px(13.)),
                );
            }
            (Tab::Stack, Some(s)) => {
                for (i, f) in s.frames.iter().enumerate() {
                    let key = f.id;
                    let detail = if f.path.is_empty() {
                        f.name.clone()
                    } else {
                        format!("{} · {}:{}", f.name, leaf(&f.path), f.line)
                    };
                    body = body.child(
                        row()
                            .id(("frame", i))
                            .pl_3()
                            .pr_2()
                            .h(px(42.))
                            .when(s.frame == key, |r| r.bg(rgb(SELECT)))
                            .child(label(detail))
                            .on_click(
                                cx.listener(move |w, _, _, cx| w.debug.control("frame", key, cx)),
                            ),
                    );
                }
            }
            (Tab::Threads, Some(s)) => {
                for (i, t) in s.threads.iter().enumerate() {
                    let key = t.id;
                    body = body.child(
                        row()
                            .id(("thread", i))
                            .pl_3()
                            .h(px(42.))
                            .when(s.thread == key, |r| r.bg(rgb(SELECT)))
                            .child(label(format!("{} · {key}", t.name)))
                            .on_click(
                                cx.listener(move |w, _, _, cx| w.debug.control("thread", key, cx)),
                            ),
                    );
                }
            }
            (Tab::Console, _) => {
                body = body.child(
                    note(
                        if d.output.is_empty() {
                            "Aucune sortie".to_owned()
                        } else {
                            d.output.clone()
                        },
                        TEXT,
                    )
                    .font_family(".ZedMono")
                    .bg(rgb(LINE)),
                );
            }
            _ => {
                let current = self.debug_line(cx);
                if let Some((path, line)) = current.clone() {
                    let set = d.points.get(&path).is_some_and(|p| p.contains(&line));
                    body = body.child(
                        row()
                            .h(px(42.))
                            .pl_3()
                            .child(label(format!("{}:{line}", leaf(&path))))
                            .child(button(
                                cx,
                                "toggle-point",
                                "debug_breakpoint",
                                if set { "Retirer" } else { "Ajouter" },
                                ORANGE,
                                move |w, _, cx| w.toggle_point(path.clone(), line, cx),
                            )),
                    );
                }
                for (i, (path, line)) in d
                    .points
                    .iter()
                    .flat_map(|(p, lines)| lines.iter().map(move |l| (p.clone(), *l)))
                    .enumerate()
                {
                    if current == Some((path.clone(), line)) {
                        continue;
                    }
                    body = body.child(
                        row()
                            .pl_3()
                            .h(px(42.))
                            .child(label(format!("{path}:{line}")))
                            .child(button(
                                cx,
                                ("remove-point", i),
                                "close",
                                "",
                                ORANGE,
                                move |w, _, cx| w.toggle_point(path.clone(), line, cx),
                            )),
                    );
                }
            }
        }
        panel.child(body)
    }
}
