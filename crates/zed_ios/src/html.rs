use super::*;
use language::{Language, LanguageQueries};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char},
    sync::Arc,
};
use theme::ActiveTheme;

pub(super) struct Support {
    pub language: Arc<Language>,
    pub formatter: bool,
}

pub(super) fn matches(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm" | "shtml")
    })
}

pub(super) fn load(files: &BTreeMap<String, Vec<u8>>) -> Result<Support> {
    let formatter = html_wasm::start(files.get("extension.wasm").context("Module HTML absent")?)?;
    let source = |name: &str| -> Result<String> {
        let data = files
            .get(&format!("languages/html/{name}"))
            .context("Configuration HTML absente")?;
        Ok(std::str::from_utf8(data)?.to_owned())
    };
    let config = toml::from_str(&source("config.toml")?)?;
    // The iOS editor uses the statically linked Tree-sitter parser. It reads
    // queries from the same package as the interpreted extension.
    let language = Language::new(config, Some(tree_sitter_html::LANGUAGE.into())).with_queries(
        LanguageQueries {
            highlights: Some(source("highlights.scm")?.into()),
            brackets: Some(source("brackets.scm")?.into()),
            indents: Some(source("indents.scm")?.into()),
            outline: Some(source("outline.scm")?.into()),
            overrides: Some(source("overrides.scm")?.into()),
            injections: Some(source("injections.scm")?.into()),
            ..Default::default()
        },
    )?;
    Ok(Support {
        language: Arc::new(language),
        formatter,
    })
}

unsafe extern "C" {
    fn zed_html_request(source: *const c_char, input: *const c_char) -> *mut c_char;
    fn zed_html_free(value: *mut c_char);
}

#[derive(Clone, Deserialize)]
pub(super) struct Item {
    #[serde(skip)]
    origin: Option<Origin>,
    pub label: String,
    pub start: usize,
    pub end: usize,
    pub insert: Option<String>,
    pub caret: Option<usize>,
}
#[derive(Deserialize, Default)]
pub(super) struct Response {
    #[serde(default)]
    pub items: Vec<Item>,
    pub formatted: Option<String>,
    error: Option<String>,
}

pub(super) fn request(op: &str, text: &str, cursor: usize) -> Result<Response> {
    ensure!(text.len() <= 512 * 1024, "Outils HTML limités à 512 Kio");
    let source = concat!(include_str!(concat!(env!("OUT_DIR"), "/html.js")), "\0");
    let input = CString::new(serde_json::to_string(
        &serde_json::json!({"text":text,"cursor":cursor,"op":op}),
    )?)?;
    // SAFETY: both strings live through the synchronous call. The bridge
    // returns a strdup-owned string or null. Copy before releasing it.
    let bytes = unsafe {
        let output = zed_html_request(source.as_ptr().cast(), input.as_ptr());
        ensure!(!output.is_null(), "Service HTML indisponible");
        let bytes = CStr::from_ptr(output).to_bytes().to_owned();
        zed_html_free(output);
        bytes
    };
    let response: Response = serde_json::from_slice(&bytes)?;
    if let Some(error) = response.error {
        anyhow::bail!("{error}");
    }
    Ok(response)
}

fn fits_on_disk(text: &str, crlf: bool) -> bool {
    let extra = if crlf { text.matches('\n').count() } else { 0 };
    text.len() + extra <= storage::MAX as usize && !text.contains('\0')
}
#[derive(Clone, Copy, PartialEq)]
struct Selection {
    head: usize,
    tail: usize,
    count: usize,
}

impl Selection {
    fn read(editor: &Editor, cx: &mut App) -> Self {
        let selection = editor
            .selections
            .newest::<editor::MultiBufferOffsetUtf16>(&editor.display_snapshot(cx));
        Self {
            head: selection.head().0.0,
            tail: selection.tail().0.0,
            count: editor.selections.count(),
        }
    }
}

#[derive(Clone, Copy)]
struct Origin {
    editor: gpui::EntityId,
    generation: u64,
    revision: usize,
    selection: Option<Selection>,
}

impl Origin {
    fn current(&self, workspace: &Workspace, cx: &mut App) -> bool {
        let Some(tab) = workspace.tabs.get(workspace.active) else {
            return false;
        };
        let revision = tab.editor.read(cx).buffer().read(cx).read(cx).edit_count();
        self.generation == workspace.html_generation
            && self.editor == tab.editor.entity_id()
            && self.revision == revision
            && self.selection.is_none_or(|selection| {
                tab.editor
                    .update(cx, |editor, cx| Selection::read(editor, cx))
                    == selection
            })
    }
}

fn edit_html(
    editor: &mut Editor,
    range: std::ops::Range<usize>,
    replacement: &str,
    caret: Option<usize>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Result<()> {
    ensure!(
        editor.marked_text_range(window, cx).is_none(),
        "Terminez la saisie puis réessayez"
    );
    ensure!(!editor.read_only(cx), "Document en lecture seule");
    let snapshot = editor.buffer().read(cx).read(cx);
    let offset = |index: usize| -> Result<_> {
        let utf16 = editor::MultiBufferOffsetUtf16::default() + index;
        ensure!(
            snapshot.clip_offset_utf16(utf16, editor::Bias::Left) == utf16,
            "Position HTML invalide"
        );
        Ok(snapshot.offset_utf16_to_offset(utf16))
    };
    let bytes = offset(range.start)?..offset(range.end)?;
    drop(snapshot);
    editor.finalize_last_transaction(cx);
    editor.transact(window, cx, |editor, window, cx| {
        editor.edit([(bytes, replacement)], cx);
        if let Some(delta) = caret {
            let position = range.start + delta;
            editor.set_selected_text_range(position..position, window, cx);
        }
    });
    editor.finalize_last_transaction(cx);
    Ok(())
}

impl Workspace {
    pub(super) fn sync_html(&mut self, cx: &mut Context<Self>) {
        self.html_items.clear();
        self.html_generation += 1;
        let language = self.market.html.as_ref().map(|h| h.language.clone());
        if let Some(lang) = &language {
            lang.set_theme(cx.theme().syntax());
        }
        for tab in self.tabs.iter_mut().filter(|t| matches(&t.path)) {
            if let Some(buffer) = tab.editor.read(cx).buffer().read(cx).as_singleton() {
                buffer.update(cx, |buf, c| buf.set_language(language.clone(), c));
                tab.language = language.clone();
            }
        }
        cx.notify();
    }
    pub(super) fn html_command(
        &mut self,
        op: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !matches(&tab.path) || self.market.html.is_none() {
            return;
        }
        let editor = tab.editor.clone();
        let selection = matches!(op, "auto" | "complete")
            .then(|| editor.update(cx, |editor, cx| Selection::read(editor, cx)));
        let cursor = selection.map_or(0, |selection| selection.head);
        let text = editor.read(cx).text(cx);
        if op == "auto" {
            if text.len() > 64 * 1024 || self.form.is_some() {
                return;
            }
            let before =
                String::from_utf16_lossy(&text.encode_utf16().take(cursor).collect::<Vec<_>>());
            let Some((_, tail)) = before.rsplit_once('<') else {
                return;
            };
            if tail.contains(['>', '\n']) || tail.len() > 256 {
                return;
            }
        }
        self.html_generation += 1;
        let origin = Origin {
            editor: editor.entity_id(),
            generation: self.html_generation,
            revision: editor.read(cx).buffer().read(cx).read(cx).edit_count(),
            selection,
        };
        self.market.html_selection = selection.map(|_| {
            cx.subscribe(&editor, move |workspace, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::SelectionsChanged { .. })
                    && workspace.html_generation == origin.generation
                    && !origin.current(workspace, cx)
                {
                    workspace.html_items.clear();
                    workspace.html_generation += 1;
                    cx.notify();
                }
            })
        });
        self.html_items.clear();
        let job = cx.background_spawn(async move {
            let reply = request(op, &text, cursor);
            (text, reply)
        });
        cx.spawn_in(w, async move |view, cx| {
            let (source, result) = job.await;
            if let Err(e) = view.update_in(cx, |s, w, c| {
                if !origin.current(s, c) {
                    return;
                }
                match result {
                    Ok(mut reply) => {
                        if let Some(formatted) = reply.formatted {
                            let crlf = s
                                .tabs
                                .get(s.active)
                                .is_some_and(|tab| tab.base.contains("\r\n"));
                            if !fits_on_disk(&formatted, crlf) {
                                s.message(
                                    "Résultat HTML impossible à enregistrer (2 Mio maximum)",
                                    true,
                                    c,
                                );
                            } else if formatted != source {
                                if let Err(error) = editor.update(c, |editor, cx| {
                                    edit_html(
                                        editor,
                                        0..source.encode_utf16().count(),
                                        &formatted,
                                        None,
                                        w,
                                        cx,
                                    )
                                }) {
                                    s.message(error.to_string(), true, c);
                                }
                            }
                        } else if reply.items.is_empty() && op != "auto" {
                            s.message(
                                if op == "check" {
                                    "Aucun problème HTML détecté"
                                } else {
                                    "Aucune suggestion"
                                },
                                false,
                                c,
                            );
                        } else {
                            for item in &mut reply.items {
                                item.origin = Some(origin);
                            }
                            s.html_items = reply.items;
                        }
                    }
                    Err(e) => {
                        if op != "auto" {
                            s.message(e.to_string(), true, c);
                        }
                    }
                }
                c.notify();
            }) {
                eprintln!("HTML: {e}");
            }
        })
        .detach();
    }
    pub(super) fn apply_html(&mut self, item: &Item, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !item.origin.is_some_and(|origin| origin.current(self, cx)) || self.html_items.is_empty()
        {
            return;
        }
        self.focus(w, cx);
        let result = tab.editor.update(cx, |editor, cx| {
            if let Some(text) = &item.insert {
                let caret = item.caret.unwrap_or_else(|| text.encode_utf16().count());
                edit_html(editor, item.start..item.end, text, Some(caret), w, cx)
            } else {
                editor.set_selected_text_range(item.start..item.end, w, cx);
                editor.request_autoscroll(Autoscroll::center(), cx);
                Ok(())
            }
        });
        if let Err(error) = result {
            self.message(error.to_string(), true, cx);
        }
        self.html_generation += 1;
        self.html_items.clear();
        cx.notify();
    }
}

#[cfg(target_env = "sim")]
pub(super) fn check_selection(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let editor = workspace
        .tabs
        .get(workspace.active)
        .context("HTML fixture")?
        .editor
        .clone();
    editor.update(cx, |editor, cx| {
        editor.set_selected_text_range(9..9, window, cx)
    });
    let origin = Origin {
        editor: editor.entity_id(),
        generation: workspace.html_generation,
        revision: editor.read(cx).buffer().read(cx).read(cx).edit_count(),
        selection: Some(editor.update(cx, |editor, cx| Selection::read(editor, cx))),
    };
    let mut item = request("complete", "<section>", 9)?
        .items
        .into_iter()
        .next()
        .context("closing tag")?;
    item.origin = Some(origin);
    workspace.html_items = vec![item.clone()];
    ensure!(origin.current(workspace, cx));
    for range in [2..2, 1..8] {
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(range, window, cx)
        });
        ensure!(!origin.current(workspace, cx));
        ensure!(
            Origin {
                selection: None,
                ..origin
            }
            .current(workspace, cx)
        );
        workspace.apply_html(&item, window, cx);
        ensure!(editor.read(cx).text(cx) == "<section>");
    }
    Ok(())
}

#[cfg(target_env = "sim")]
pub(super) fn check_edits(window: &mut Window, cx: &mut App) -> Result<()> {
    let boundary = "a\n".repeat(storage::MAX as usize / 2);
    ensure!(fits_on_disk(&boundary, false) && !fits_on_disk(&boundary, true));
    let source = "<div><div><pre> 🦀\n    a</pre></div></div>";
    let formatted = request("format", source, 0)?.formatted.context("format")?;
    ensure!(formatted == "<div>\n  <div>\n    <pre> 🦀\n    a</pre>\n  </div>\n</div>");
    let buffer = cx.new(|cx| Buffer::local(source, cx));
    let editor = cx.new(|cx| Editor::for_buffer(buffer, None, window, cx));
    editor.update(cx, |editor, cx| {
        let range = 0..source.encode_utf16().count();
        edit_html(editor, range.clone(), &formatted, None, window, cx)?;
        ensure!(editor.text(cx) == formatted);
        editor.undo(&Undo, window, cx);
        ensure!(editor.text(cx) == source);
        editor.redo(&Redo, window, cx);
        ensure!(editor.text(cx) == formatted);
        editor.replace_and_mark_text_in_range(Some(1..2), "あ", Some(1..1), window, cx);
        let marked = editor.text(cx);
        ensure!(edit_html(editor, range, &formatted, None, window, cx).is_err());
        ensure!(editor.text(cx) == marked);
        Ok(())
    })
}
