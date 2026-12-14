use super::*;
use zed_actions::repl as action;

pub(super) fn bind<T: InteractiveElement>(mut root: T, cx: &Cx) -> T {
    macro_rules! bind_action {
        ($name:ident,$w:ident,$win:ident,$cx:ident,$body:expr) => {
            root = root.capture_action(cx.listener(|$w, _: &action::$name, $win, $cx| {
                if $w.form.is_none() && ($w.python_file() || $w.panel == Panel::Repl) {
                    $cx.stop_propagation();
                    $body
                }
            }));
        };
    }
    bind_action!(Sessions, w, win, cx, w.open_repl(win, cx));
    bind_action!(Run, w, win, cx, w.run_cells(true, win, cx));
    bind_action!(RunInPlace, w, win, cx, w.run_cells(false, win, cx));
    bind_action!(ClearOutputs, w, _win, cx, w.clear_cells(true, cx));
    bind_action!(ClearCurrentOutput, w, _win, cx, w.clear_cells(false, cx));
    bind_action!(Interrupt, w, _win, cx, w.repl.control("interrupt", cx));
    bind_action!(Restart, w, _win, cx, w.repl.control("restart", cx));
    bind_action!(Shutdown, w, _win, cx, w.repl.control("shutdown", cx));
    root
}

fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px_3()
        .py_2()
        .text_size(px(13.))
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text.into())
}

impl Workspace {
    pub(super) fn repl_panel(&self, panel: gpui::Div, mut header: gpui::Div, cx: &Cx) -> gpui::Div {
        let r = &self.repl;
        header = header
            .child(icon("terminal", BLUE))
            .child(label("Jupyter · Python"));
        if r.id.is_some() {
            header = header.child(button(
                cx,
                "kernel-stop",
                "stop",
                "Arrêter",
                ORANGE,
                |w, _, cx| w.repl.control("shutdown", cx),
            ));
        }
        let mut panel = panel.child(header);
        if !self.repl_ready() && r.id.is_none() {
            return panel.child(note("Dans un projet Ce Mac, démarrez le partage avec ./mac-ssh.sh --repl puis ouvrez un fichier .py.",MUTED));
        }
        let mut buttons = row().justify_between().px_1();
        if !r.busy && self.python_file() {
            buttons = buttons
                .child(button(
                    cx,
                    "repl-in-place",
                    "play_outlined",
                    "Exécuter",
                    GREEN,
                    |w, win, cx| w.run_cells(false, win, cx),
                ))
                .child(button(
                    cx,
                    "repl-next",
                    "arrow_down",
                    "Exécuter et avancer",
                    BLUE,
                    |w, win, cx| w.run_cells(true, win, cx),
                ));
            #[cfg(target_env = "sim")]
            {
                buttons = super::super::workspace_smoke::task_smoke::mark(buttons, false);
            }
        } else if r.running {
            buttons = buttons.child(button(
                cx,
                "kernel-break",
                "debug_pause",
                "Interrompre",
                ORANGE,
                |w, _, cx| w.repl.control("interrupt", cx),
            ));
        }
        panel = panel.child(buttons);
        if !r.busy && (r.active || !r.history.is_empty()) {
            let mut tools = row().px_1().justify_between();
            if r.active {
                tools = tools.child(button(
                    cx,
                    "kernel-reset",
                    "refresh_title",
                    "Redémarrer",
                    TEXT,
                    |w, _, cx| w.repl.control("restart", cx),
                ))
            }
            if !r.history.is_empty() {
                tools = tools.child(button(
                    cx,
                    "kernel-clear",
                    "trash",
                    "Tout effacer",
                    MUTED,
                    |w, _, cx| w.clear_cells(true, cx),
                ))
            }
            panel = panel.child(tools);
        }
        panel = panel.child(note(
            if r.message.is_empty() {
                "Cellule # %% ou lignes sélectionnées · accord sur le Mac"
            } else {
                r.message.as_str()
            }
            .to_owned(),
            if r.failed { ORANGE } else { MUTED },
        ));
        let mut body = div()
            .id("repl-output")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (i, c) in r.pending.iter().chain(r.history.iter()).enumerate() {
            let mut top = row()
                .px_2()
                .gap_1()
                .bg(rgb(TITLE))
                .child(label(format!("{} · L. {}", c.path, c.line)));
            if !c.text.is_empty() {
                let content = c.text.clone();
                top = top.child(button(
                    cx,
                    ("repl-copy", i),
                    "copy",
                    "",
                    MUTED,
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                    },
                ));
            }
            if i >= r.pending.len() {
                let index = i - r.pending.len();
                top = top.child(button(
                    cx,
                    ("repl-remove", i),
                    "close",
                    "",
                    MUTED,
                    move |w, _, cx| {
                        if let Some(mut item) = w.repl.history.remove(index) {
                            item.remove(cx);
                            cx.notify()
                        }
                    },
                ));
            }
            body = body.child(top).child(note(c.code.clone(), MUTED));
            if let Some(image) = &c.image {
                body = body.child(
                    div()
                        .px_3()
                        .py_2()
                        .child(super::super::repl::thumbnail(image)),
                );
            }
            if !c.text.is_empty() {
                body = body.child(note(c.text.clone(), if c.error { ORANGE } else { GREEN }));
            }
        }
        panel.child(body)
    }
}
