use super::*;
use crate::notebook_file::multiline;
use markdown::{MarkdownElement, MarkdownFont, MarkdownStyle};
use notebook::{Op, State};
use zed_actions::notebook as action;

fn bind(mut root: gpui::Div, editing: bool, cx: &Cx) -> gpui::Div {
    macro_rules! action {
        ($name:ty,$op:expr) => {
            root = root.capture_action(cx.listener(|w, _: &$name, win, cx| {
                if w.form.is_none() {
                    cx.stop_propagation();
                    w.notebook_op($op, win, cx)
                }
            }));
        };
    }
    action!(action::RunAll, Op::All);
    action!(action::Run, Op::Run);
    action!(action::RunAndAdvance, Op::Advance);
    action!(action::ClearOutputs, Op::Clear);
    action!(action::MoveCellUp, Op::Move(-1));
    action!(action::MoveCellDown, Op::Move(1));
    action!(action::AddMarkdownBlock, Op::Add(true));
    action!(action::AddCodeBlock, Op::Add(false));
    action!(action::DeleteCell, Op::Delete);
    action!(action::RestartKernel, Op::Control("restart"));
    action!(action::InterruptKernel, Op::Control("interrupt"));
    action!(action::NotebookMoveDown, Op::Next);
    action!(action::NotebookMoveUp, Op::Previous);
    action!(action::EnterEditMode, Op::Edit);
    action!(action::EnterCommandMode, Op::Done);
    if !editing {
        action!(Undo, Op::Undo);
        action!(Redo, Op::Redo);
    }
    root
}

fn item(
    cx: &Cx,
    id: &'static str,
    glyph: &str,
    title: &'static str,
    color: u32,
    op: Op,
) -> gpui::Stateful<gpui::Div> {
    button(cx, id, glyph, title, color, move |w, win, cx| {
        w.notebook_op(op, win, cx)
    })
}
fn menu(n: &State, cx: &Cx) -> impl IntoElement + use<> {
    let mut list = div()
        .id("nb-actions")
        .overflow_y_scroll()
        .flex_1()
        .min_h_0()
        .bg(rgb(PANEL))
        .p_2();
    let mut actions = vec![
        ("Ajouter du code", Op::Add(false)),
        ("Ajouter du Markdown", Op::Add(true)),
        ("Tout exécuter", Op::All),
        ("Exécuter et avancer", Op::Advance),
        ("Monter la cellule", Op::Move(-1)),
        ("Descendre la cellule", Op::Move(1)),
        ("Effacer les sorties", Op::Clear),
    ];
    if n.id.is_some() {
        if n.running {
            actions.push(("Interrompre", Op::Control("interrupt")))
        } else if !n.busy {
            actions.push(("Redémarrer le noyau", Op::Control("restart")))
        }
        actions.push(("Arrêter le noyau", Op::Control("shutdown")));
    }
    actions.extend([
        ("Annuler", Op::Undo),
        ("Rétablir", Op::Redo),
        ("Afficher le JSON", Op::Raw),
        ("Supprimer la cellule", Op::Delete),
    ]);
    for (title, op) in actions {
        list = list.child(
            item(
                cx,
                title,
                "",
                title,
                if matches!(op, Op::Delete) {
                    ORANGE
                } else {
                    TEXT
                },
                op,
            )
            .w_full()
            .justify_start(),
        );
    }
    list
}
fn block(s: String, color: u32) -> gpui::Div {
    let mut text = s.chars().take(8192).collect::<String>();
    if text.len() < s.len() {
        text.push_str("…")
    }
    div()
        .w_full()
        .py_1()
        .text_size(px(14.))
        .font_family("Menlo")
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text)
}
fn output(o: &serde_json::Value) -> gpui::Div {
    if o["output_type"] == "error" {
        return block(
            format!(
                "{} · {}",
                o["ename"].as_str().unwrap_or("Erreur"),
                o["evalue"].as_str().unwrap_or("")
            ),
            ORANGE,
        );
    }
    let text = multiline(&o["text"])
        .or_else(|| multiline(&o["data"]["text/plain"]))
        .unwrap_or_else(|| {
            if o["data"].get("image/png").is_some() {
                "Image PNG".into()
            } else {
                "Sortie enrichie · voir JSON".into()
            }
        });
    block(text, if o["name"] == "stderr" { ORANGE } else { GREEN })
}

impl Workspace {
    pub(super) fn notebook_view(
        &self,
        content: gpui::Div,
        n: &State,
        available: gpui::Pixels,
        win: &mut Window,
        cx: &mut Cx,
    ) -> gpui::Div {
        let cells = n.book.cells();
        let edit = n.edit.is_some();
        let wide = available >= px(420.);
        let mut bar = row().bg(rgb(TITLE)).h(px(42.)).px_1().flex_none().child(
            label(format!(
                "{} / {}",
                if cells.is_empty() { 0 } else { n.index + 1 },
                cells.len()
            ))
            .flex_1()
            .min_w_0(),
        );
        if !cells.is_empty() {
            bar = bar.child(if edit {
                item(cx, "nb-done", "check", "OK", BLUE, Op::Done)
            } else {
                item(
                    cx,
                    "nb-edit",
                    "pencil",
                    if wide { "Modifier" } else { "" },
                    TEXT,
                    Op::Edit,
                )
            });
            bar = bar.child(if n.busy && !n.running {
                item(cx, "nb-cancel", "stop", "", ORANGE, Op::Control("shutdown"))
            } else if n.running {
                item(cx, "nb-stop", "stop", "", ORANGE, Op::Control("interrupt"))
            } else {
                item(
                    cx,
                    "nb-play",
                    "play_outlined",
                    if wide { "Exécuter" } else { "" },
                    GREEN,
                    Op::Run,
                )
            });
        }
        bar = bar.child(item(
            cx,
            "nb-more",
            if n.menu { "chevron_up" } else { "ellipsis" },
            "",
            BLUE,
            Op::Menu,
        ));
        #[cfg(target_env = "sim")]
        let bar = super::super::workspace_smoke::task_smoke::mark(bar, false);
        let mut root = bind(content, edit, cx).child(bar);
        if !n.status.is_empty() {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(12.))
                    .text_color(rgb(if n.busy { BLUE } else { MUTED }))
                    .child(n.status.clone()),
            );
        }
        if !n.menu
            && let Some(e) = &n.edit
        {
            root = root.key_context("DuoCell");
            return root.child(div().flex_1().min_h_0().child(e.editor.clone()));
        } else {
            root = root.track_focus(&n.focus).key_context("DuoNotebook")
        }
        if n.menu {
            return root.child(menu(n, cx));
        }
        let mut list = div()
            .id("notebook-cells")
            .track_scroll(&n.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_2();
        if cells.is_empty() {
            list = list.child(item(
                cx,
                "nb-first",
                "",
                "Ajouter une cellule",
                BLUE,
                Op::Add(false),
            ))
        }
        let page = n.page();
        if page.start > 0 {
            list = list.child(item(
                cx,
                "nb-prev",
                "arrow_up",
                "Cellules précédentes",
                BLUE,
                Op::Select(page.start - 1),
            ))
        }
        for i in page.clone() {
            let c = &cells[i];
            let active = i == n.index;
            let title = match c["cell_type"].as_str() {
                Some("markdown") => "Markdown".to_string(),
                Some("raw") => "Texte brut".into(),
                _ => format!(
                    "{}  [{}]",
                    if n.book.python() { "Python" } else { "Code" },
                    c["execution_count"]
                        .as_u64()
                        .map(|n| n.to_string())
                        .unwrap_or_default()
                ),
            };
            let mut cell = div()
                .id(("cell", i))
                .w_full()
                .mb_2()
                .rounded_md()
                .border_1()
                .border_color(rgb(if active { BLUE } else { LINE }))
                .bg(rgb(PANEL))
                .px_3()
                .py_2()
                .overflow_hidden()
                .on_click(cx.listener(move |w, _, win, cx| {
                    w.notebook_op(if active { Op::Edit } else { Op::Select(i) }, win, cx)
                }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(if active { BLUE } else { MUTED }))
                        .child(format!("{}   {title}", i + 1)),
                );
            if let Some(md) = n.markdown.get(&i) {
                cell = cell.child(
                    MarkdownElement::new(
                        md.entity.clone(),
                        MarkdownStyle::themed(MarkdownFont::Preview, win, cx),
                    )
                    .image_resolver(|_, _| None)
                    .on_url_click(|_, _, _| {}),
                );
            } else {
                let text = n.book.source(i).unwrap_or_default();
                cell = cell.child(if text.is_empty() {
                    block("Cellule vide".into(), MUTED)
                } else {
                    block(text, TEXT)
                });
            }
            if let Some(outputs) = c["outputs"].as_array().filter(|v| !v.is_empty()) {
                let mut area = div().border_t_1().border_color(rgb(LINE)).mt_1();
                for o in outputs.iter().take(32) {
                    area = area.child(output(o))
                }
                if outputs.len() > 32 {
                    area = area.child(label("Autres sorties dans le JSON…"))
                }
                if active && let Some(image) = &n.image {
                    area = area.child(repl::thumbnail(image))
                }
                cell = cell.child(area);
            }
            list = list.child(cell);
        }
        if page.end < cells.len() {
            list = list.child(item(
                cx,
                "nb-next",
                "arrow_down",
                "Cellules suivantes",
                BLUE,
                Op::Select(page.end),
            ))
        }
        root.child(list)
    }
}
