use super::*;
use editor::ToOffset;
use language::{Language, LanguageQueries};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char},
    sync::Arc,
};

pub(super) struct Support {
    pub language: Arc<Language>,
    pub formatter: bool,
}

pub(super) fn matches(path: &str) -> bool {
    languages::is_html(path) || languages::is_toml(path)
}

pub(super) fn load(id: &str, files: &BTreeMap<String, Vec<u8>>) -> Result<Support> {
    let component = files
        .get("extension.wasm")
        .context("Module WebAssembly absent")?;
    let (formatter, grammar) = match id {
        "html" => (
            extension_wasm::start(component)?,
            tree_sitter_html::LANGUAGE,
        ),
        "toml" => {
            extension_wasm::start_toml(component)?;
            (true, tree_sitter_toml_ng::LANGUAGE)
        }
        _ => anyhow::bail!("Langage non reconnu"),
    };
    let source = |name: &str| -> Result<String> {
        let data = files
            .get(&format!("languages/{id}/{name}"))
            .context("Configuration de langage absente")?;
        Ok(std::str::from_utf8(data)?.to_owned())
    };
    let config = toml::from_str(&source("config.toml")?)?;
    // The iOS editor uses the statically linked Tree-sitter parser. It reads
    // queries from the same package as the interpreted extension.
    let language = Language::new(config, Some(grammar.into())).with_queries(LanguageQueries {
        highlights: Some(source("highlights.scm")?.into()),
        brackets: Some(source("brackets.scm")?.into()),
        indents: Some(source("indents.scm")?.into()),
        outline: Some(source("outline.scm")?.into()),
        overrides: Some(source("overrides.scm")?.into()),
        injections: Some(source("injections.scm")?.into()),
        text_objects: (id == "toml")
            .then(|| source("textobjects.scm"))
            .transpose()?
            .map(Into::into),
        redactions: (id == "toml")
            .then(|| source("redactions.scm"))
            .transpose()?
            .map(Into::into),
        ..Default::default()
    })?;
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
    #[cfg(target_env = "sim")]
    pub code: Option<String>,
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

pub(super) fn request(operation: &str, text: &str, cursor: usize) -> Result<Response> {
    ensure!(text.len() <= 512 * 1024, "Outils HTML limités à 512 Kio");
    let source = concat!(include_str!(concat!(env!("OUT_DIR"), "/html.js")), "\0");
    let input = CString::new(serde_json::to_string(
        &serde_json::json!({"text":text,"cursor":cursor,"op": operation}),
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

impl Document {
    pub(super) fn fits_formatted_text(&self, text: &str) -> bool {
        let extra = if matches!(self.line_endings, LineEndings::CrLf) {
            text.matches('\n').count()
        } else {
            0
        };
        text.len() + extra <= storage::MAX as usize && !text.contains('\0')
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Selection {
    head: usize,
    tail: usize,
    count: usize,
}

impl Selection {
    fn read(editor: &Editor, snapshot: &editor::MultiBufferSnapshot) -> Self {
        // A display selection can span an entire fold even for a single caret.
        let selection = editor
            .selections
            .newest_anchor()
            .map(|anchor| anchor.to_offset_utf16(snapshot));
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
    fn current(&self, workspace: &Workspace, cx: &App) -> bool {
        let Some(tab) = workspace.tabs.get(workspace.active) else {
            return false;
        };
        let editor = tab.editor.read(cx);
        let snapshot = editor.buffer().read(cx).read(cx);
        self.generation == workspace.language_generation
            && self.editor == tab.editor.entity_id()
            && self.revision == snapshot.edit_count()
            && self
                .selection
                .is_none_or(|selection| Selection::read(editor, &snapshot) == selection)
    }
}

fn edit_language_text(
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
            "Position invalide"
        );
        Ok(snapshot.offset_utf16_to_offset(utf16))
    };
    let bytes = offset(range.start)?..offset(range.end)?;
    drop(snapshot);
    if caret.is_some() {
        editor.unfold_ranges(std::slice::from_ref(&bytes), false, false, cx);
    }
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

struct Request {
    toml: bool,
    operation: &'static str,
    origin: Origin,
    snapshot: editor::MultiBufferSnapshot,
}

#[derive(Default)]
pub(super) struct Service {
    running: bool,
    manual: Option<(u64, &'static str)>,
    queued: Option<Request>,
    debounce: Option<gpui::Task<()>>,
    selection: Option<gpui::Subscription>,
}

impl Workspace {
    pub(super) fn invalidate_language_items(&mut self) {
        self.language_items.clear();
        self.language_generation += 1;
    }

    pub(super) fn sync_extension_languages(&mut self, cx: &mut Context<Self>) {
        self.invalidate_language_items();
        for path in ["file.html", "file.toml"] {
            if let Some(support) = self.market.support(path)
                && let Err(error) = self
                    .snippets
                    .load(&snippets::scope(Some(&support.language)))
            {
                self.message(format!("Extraits · {error:#}"), true, cx);
            }
        }
        for tab in self.tabs.iter_mut().filter(|tab| matches(tab.language_path())) {
            let language = self.market.support(tab.language_path()).map(|s| s.language.clone());
            if language.as_ref().map(|l| l.id()) == tab.language.as_ref().map(|l| l.id()) {
                continue;
            }
            tab.buffer.update(cx, |buffer, cx| {
                buffer.set_language_async(language.clone(), cx)
            });
            tab.language = language.clone();
        }
        cx.notify();
    }
    fn manual_language_command(&self) -> Option<&'static str> {
        self.market
            .service
            .manual
            .and_then(|(generation, command)| {
                (generation == self.language_generation).then_some(command)
            })
    }

    pub(super) fn local_format_pending(&self) -> bool {
        self.manual_language_command() == Some("format")
    }

    pub(super) fn language_progress(&self) -> Option<&'static str> {
        if self
            .tabs
            .get(self.active)
            .is_some_and(|tab| languages::is_toml(tab.language_path()))
        {
            return Some(match self.manual_language_command()? {
                "format" => "Formatage TOML en cours… Enregistrez ensuite.",
                _ => "Vérification TOML en cours…",
            });
        }
        match self.manual_language_command()? {
            "format" => Some("Formatage HTML en cours… Enregistrez ensuite."),
            "check" => Some("Vérification HTML en cours…"),
            _ => Some("Recherche de suggestions HTML…"),
        }
    }

    pub(super) fn local_language_command(
        &mut self,
        operation: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let toml = languages::is_toml(tab.language_path());
        if self.market.support(tab.language_path()).is_none()
            || toml && !matches!(operation, "check" | "format")
        {
            return;
        }
        let editor = tab.editor.clone();
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        if snapshot.len().0 > 512 * 1024 {
            if operation != "auto" {
                self.message(
                    if toml {
                        "Outils TOML limités à 512 Kio"
                    } else {
                        "Outils HTML limités à 512 Kio"
                    },
                    true,
                    cx,
                );
                cx.notify();
            }
            return;
        }
        if operation == "auto" && (snapshot.len().0 > 64 * 1024 || self.form.is_some()) {
            return;
        }
        let selection = matches!(operation, "auto" | "complete")
            .then(|| Selection::read(editor.read(cx), &snapshot));
        if operation == "auto"
            && let Some(selection) = selection
        {
            let position = editor::MultiBufferOffsetUtf16::default() + selection.head;
            let delimiter = snapshot
                .reversed_chars_at(position)
                .take(257)
                .find(|character| matches!(character, '<' | '>' | '\n'));
            if delimiter != Some('<') {
                return;
            }
        }
        self.language_generation += 1;
        let origin = Origin {
            editor: editor.entity_id(),
            generation: self.language_generation,
            revision: snapshot.edit_count(),
            selection,
        };
        self.market.service.selection = selection.map(|_| {
            cx.subscribe(&editor, move |workspace, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::SelectionsChanged { .. })
                    && workspace.language_generation == origin.generation
                    && !origin.current(workspace, cx)
                {
                    workspace.invalidate_language_items();
                    cx.notify();
                }
            })
        });
        self.language_items.clear();
        self.market.service.manual =
            (operation != "auto").then_some((origin.generation, operation));
        cx.notify();
        self.market.service.queued = Some(Request {
            toml,
            operation,
            origin,
            snapshot,
        });
        self.market.service.debounce = None;
        if operation == "auto" {
            self.market.service.debounce = Some(cx.spawn_in(window, async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                if let Err(error) = view.update_in(cx, |workspace, window, cx| {
                    workspace.market.service.debounce = None;
                    workspace.run_language_request(window, cx);
                }) {
                    eprintln!("Outils de langage · {error}");
                }
            }));
        } else {
            self.run_language_request(window, cx);
        }
    }

    fn run_language_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let service = &mut self.market.service;
        if service.running || service.debounce.is_some() {
            return;
        }
        let Some(Request {
            toml,
            operation,
            origin,
            snapshot,
        }) = service.queued.take()
        else {
            return;
        };
        if !origin.current(self, cx) {
            return;
        }
        self.market.service.running = true;
        let job = cx.background_spawn(async move {
            let text = snapshot.text();
            let cursor = origin.selection.map_or(0, |selection| selection.head);
            let reply = if toml {
                crate::toml_tools::request(&text, operation == "format").map(|out| Response {
                    formatted: out.formatted,
                    items: out
                        .problems
                        .into_iter()
                        .map(|p| Item {
                            origin: None,
                            label: p.label,
                            #[cfg(target_env = "sim")]
                            code: None,
                            start: p.start,
                            end: p.end,
                            insert: None,
                            caret: None,
                        })
                        .collect(),
                    error: None,
                })
            } else {
                request(operation, &text, cursor)
            };
            (text, reply)
        });
        cx.spawn_in(window, async move |view, cx| {
            let (source, result) = job.await;
            if let Err(error) = view.update_in(cx, |workspace, window, cx| {
                workspace.market.service.running = false;
                workspace.publish_language_result(operation, origin, source, result, window, cx);
                workspace.run_language_request(window, cx);
            }) {
                eprintln!("Outils de langage · {error}");
            }
        })
        .detach();
    }

    fn publish_language_result(
        &mut self,
        operation: &str,
        origin: Origin,
        source: String,
        result: Result<Response>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !origin.current(self, cx) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let editor = tab.editor.clone();
        self.market.service.manual = None;
        let toml = languages::is_toml(tab.language_path());
        match result {
            Ok(mut reply) => {
                if let Some(formatted) = reply.formatted {
                    if !tab.fits_formatted_text(&formatted) {
                        self.message(
                            "Résultat impossible à enregistrer (2 Mio maximum)",
                            true,
                            cx,
                        );
                    } else if formatted == source {
                        self.message(
                            if toml {
                                "Document TOML déjà formaté"
                            } else {
                                "Document HTML déjà formaté"
                            },
                            false,
                            cx,
                        );
                    } else {
                        if let Err(error) = editor.update(cx, |editor, cx| {
                            edit_language_text(
                                editor,
                                0..source.encode_utf16().count(),
                                &formatted,
                                None,
                                window,
                                cx,
                            )
                        }) {
                            self.message(error.to_string(), true, cx);
                        }
                    }
                } else if reply.items.is_empty() && operation != "auto" {
                    self.message(
                        if operation == "check" {
                            if toml {
                                "Aucun problème TOML détecté"
                            } else {
                                "Aucun problème HTML détecté"
                            }
                        } else {
                            "Aucune suggestion"
                        },
                        false,
                        cx,
                    );
                } else {
                    for item in &mut reply.items {
                        item.origin = Some(origin);
                    }
                    self.language_items = reply.items;
                }
            }
            Err(error) => {
                if operation != "auto" {
                    self.message(error.to_string(), true, cx);
                }
            }
        }
        cx.notify();
    }
    pub(super) fn apply_language_item(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !item.origin.is_some_and(|origin| origin.current(self, cx)) || self.language_items.is_empty()
        {
            return;
        }
        self.focus(window, cx);
        let result = tab.editor.update(cx, |editor, cx| {
            if let Some(text) = &item.insert {
                let caret = item.caret.unwrap_or_else(|| text.encode_utf16().count());
                edit_language_text(editor, item.start..item.end, text, Some(caret), window, cx)
            } else {
                editor.set_selected_text_range(item.start..item.end, window, cx);
                let range = editor.selections.newest_anchor().range();
                editor.unfold_ranges(&[range], false, false, cx);
                editor.request_autoscroll(Autoscroll::center(), cx);
                Ok(())
            }
        });
        if let Err(error) = result {
            self.message(error.to_string(), true, cx);
        }
        self.invalidate_language_items();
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
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let origin = Origin {
        editor: editor.entity_id(),
        generation: workspace.language_generation,
        revision: snapshot.edit_count(),
        selection: Some(Selection::read(editor.read(cx), &snapshot)),
    };
    workspace.market.service.running = true;
    for _ in 0..50 {
        workspace.local_language_command("complete", window, cx);
    }
    workspace.local_language_command("check", window, cx);
    let queued = workspace
        .market
        .service
        .queued
        .take()
        .context("missing request")?;
    ensure!(queued.operation == "check" && queued.origin.current(workspace, cx));
    ensure!(!origin.current(workspace, cx));
    workspace.market.service.running = false;
    let origin = Origin {
        generation: workspace.language_generation,
        ..origin
    };
    let mut item = request("complete", "<section>", 9)?
        .items
        .into_iter()
        .next()
        .context("closing tag")?;
    item.origin = Some(origin);
    workspace.language_items = vec![item.clone()];
    ensure!(origin.current(workspace, cx));
    for range in [2..2, 1..8] {
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(range, window, cx)
        });
        ensure!(!origin.current(workspace, cx));
        workspace.language_items.clear();
        workspace.publish_language_result(
            "complete",
            origin,
            "<section>".into(),
            request("complete", "<section>", 9),
            window,
            cx,
        );
        ensure!(workspace.language_items.is_empty());
        workspace.language_items.push(item.clone());
        ensure!(
            Origin {
                selection: None,
                ..origin
            }
            .current(workspace, cx)
        );
        workspace.apply_language_item(&item, window, cx);
        ensure!(editor.read(cx).text(cx) == "<section>");
    }
    Ok(())
}

#[cfg(target_env = "sim")]
pub(super) fn check_edits(window: &mut Window, cx: &mut App) -> Result<()> {
    let source = "<div><div><pre> 🦀\n    a</pre></div></div>";
    let formatted = request("format", source, 0)?.formatted.context("format")?;
    ensure!(formatted == "<div>\n  <div>\n    <pre> 🦀\n    a</pre>\n  </div>\n</div>");
    let buffer = cx.new(|cx| Buffer::local(source, cx));
    let editor = cx.new(|cx| Editor::for_buffer(buffer, None, window, cx));
    editor.update(cx, |editor, cx| {
        let range = 0..source.encode_utf16().count();
        edit_language_text(editor, range.clone(), &formatted, None, window, cx)?;
        ensure!(editor.text(cx) == formatted);
        editor.undo(&Undo, window, cx);
        ensure!(editor.text(cx) == source);
        editor.redo(&Redo, window, cx);
        ensure!(editor.text(cx) == formatted);
        editor.replace_and_mark_text_in_range(Some(1..2), "あ", Some(1..1), window, cx);
        let marked = editor.text(cx);
        ensure!(edit_language_text(editor, range, &formatted, None, window, cx).is_err());
        ensure!(editor.text(cx) == marked);
        Ok(())
    })
}

#[cfg(target_env = "sim")]
impl Workspace {
    pub(super) fn check_diagnostic(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let tab = self.tabs.get(self.active).context("missing HTML tab")?;
        let source = tab.editor.read(cx).text(cx);
        let revision = tab.editor.read(cx).buffer().read(cx).read(cx).edit_count();
        let origin = Origin {
            editor: tab.editor.entity_id(),
            generation: self.language_generation,
            revision,
            selection: None,
        };
        let response = request("check", &source, 0)?;
        self.publish_language_result("check", origin, source, Ok(response), window, cx);
        let item = self
            .language_items
            .first()
            .context("missing diagnostic")?
            .clone();
        ensure!(item.start == 2);
        self.apply_language_item(&item, window, cx);
        ensure!(self.language_items.is_empty());
        Ok(())
    }

    pub(super) fn check_html_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<()>> {
        const SOURCE: &str = "\u{feff}\u{a0}<div><div><pre> 🦀\n    a</pre></div></div>";
        const FORMATTED: &str =
            "\u{feff}\u{a0}<div>\n  <div>\n    <pre> 🦀\n    a</pre>\n  </div>\n</div>";
        let fixture = cx.new(|cx| Workspace::new(window, cx));
        fixture.update(cx, |workspace, cx| {
            workspace.open_document(
                "folded.html".into(),
                "<div>\n  <img sr>\n  <di".into(),
                window,
                cx,
            );
            for index in 1..9 {
                workspace.open_document(
                    format!("page-{index}.html"),
                    "<p>Example</p>".repeat(100),
                    window,
                    cx,
                );
            }
            workspace.open_document("fixture.html".into(), "<section>".into(), window, cx);
        });
        let package = cx.background_spawn(async { market::installed_html() });
        cx.spawn_in(window, async move |view, cx| {
            let package = package.await?;
            cx.update(|window, cx| {
                fixture.update(cx, |workspace, cx| -> Result<()> {
                    ensure!(workspace.tabs.len() == 10);
                    ensure!(workspace.tabs.iter().all(|tab| tab.language.is_none()));
                    workspace.check_market_failures(cx)?;
                    let generation = workspace.language_generation;
                    workspace.activate_package(package, cx);
                    ensure!(workspace.syntax_languages().count() == 1);
                    ensure!(
                        workspace.language_generation != generation && workspace.language_items.is_empty()
                    );
                    for tab in &workspace.tabs {
                        let buffer = tab.buffer.read(cx);
                        ensure!(tab.language.is_some() && buffer.language().is_some());
                        ensure!(*buffer.parse_status().borrow() == language::ParseStatus::Parsing);
                    }
                    check_selection(workspace, window, cx)?;
                    workspace.open_document("notes.txt".into(), String::new(), window, cx);
                    workspace.check_folded_completion(window, cx)?;
                    workspace.open_document("unicode.html".into(), "🦀<di".into(), window, cx);
                    let editor = workspace
                        .tabs
                        .last()
                        .context("missing editor")?
                        .editor
                        .clone();
                    editor.update(cx, |editor, cx| {
                        editor.set_selected_text_range(5..5, window, cx)
                    });
                    workspace.fixture_command("complete", window, cx)?;
                    let item = workspace
                        .language_items
                        .iter()
                        .find(|item| item.label == "div")
                        .context("missing div")?
                        .clone();
                    workspace.apply_language_item(&item, window, cx);
                    ensure!(editor.read(cx).text(cx) == "🦀<div");
                    editor.update(cx, |editor, cx| {
                        ensure!(
                            Selection::read(editor, &editor.buffer().read(cx).read(cx)).head == 6
                        );
                        editor.undo(&Undo, window, cx);
                        ensure!(editor.text(cx) == "🦀<di");
                        Ok::<_, anyhow::Error>(())
                    })?;
                    workspace.open_document("background.txt".into(), String::new(), window, cx);
                    workspace.open_document("format.html".into(), SOURCE.into(), window, cx);
                    workspace.fixture_command("format", window, cx)?;
                    ensure!(workspace.tabs[workspace.active].editor.read(cx).text(cx) == FORMATTED);
                    workspace.fixture_command("format", window, cx)?;
                    ensure!(workspace.notice.contains("déjà formaté"));
                    Ok(())
                })
            })??;
            for _ in 0..100 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                let done = cx.update(|window, cx| {
                    fixture.update(cx, |workspace, cx| -> Result<bool> {
                        ensure!(workspace.tabs.len() == 12);
                        for tab in &workspace.tabs {
                            let buffer = tab.buffer.read(cx);
                            if *buffer.parse_status().borrow() == language::ParseStatus::Parsing {
                                return Ok(false);
                            }
                            ensure!(buffer.snapshot().syntax_layers().next().is_some());
                        }
                        let tab = workspace.tabs.last().context("missing formatted tab")?;
                        ensure!(tab.contents(false, cx)?.as_bytes() == FORMATTED.as_bytes());
                        tab.editor.update(cx, |editor, cx| {
                            ensure!(editor.text(cx) == FORMATTED);
                            editor.undo(&Undo, window, cx);
                            ensure!(editor.text(cx) == SOURCE);
                            editor.redo(&Redo, window, cx);
                            ensure!(editor.text(cx) == FORMATTED);
                            Ok::<_, anyhow::Error>(())
                        })?;
                        ensure!(tab.contents(false, cx)? == FORMATTED);
                        let tabs = std::mem::take(&mut workspace.tabs);
                        ensure!(workspace.syntax_languages().count() == 1);
                        workspace.tabs = tabs;
                        workspace.unregister("html", &[], cx);
                        ensure!(workspace.syntax_languages().next().is_none());
                        ensure!(workspace.tabs.iter().all(|tab| {
                            tab.language.is_none() && tab.buffer.read(cx).language().is_none()
                        }));
                        Ok(true)
                    })
                })??;
                if done {
                    view.update_in(cx, |workspace, window, cx| workspace.focus(window, cx))?;
                    return Ok(());
                }
            }
            anyhow::bail!("HTML parse timeout")
        })
    }

    fn check_folded_completion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        use editor::MultiBufferOffset;
        self.activate(0, window, cx);
        let editor = self.tabs[0].editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(15..15, window, cx);
            editor.fold_ranges(
                vec![MultiBufferOffset(5)..MultiBufferOffset(22)],
                false,
                window,
                cx,
            );
        });
        ensure!(
            !editor
                .update(cx, |editor, cx| editor.display_text(cx))
                .contains("img")
        );
        self.fixture_command("complete", window, cx)?;
        self.close(self.tabs.len() - 1, window, cx);
        let item = self
            .language_items
            .iter()
            .find(|item| item.label == "src")
            .context("missing src")?
            .clone();
        ensure!((item.start, item.end) == (13, 15));
        for range in [20..20, 13..15] {
            editor.update(cx, |editor, cx| {
                editor.set_selected_text_range(range, window, cx)
            });
            self.apply_language_item(&item, window, cx);
            ensure!(editor.read(cx).text(cx) == "<div>\n  <img sr>\n  <di");
        }
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(15..15, window, cx)
        });
        self.apply_language_item(&item, window, cx);
        ensure!(editor.read(cx).text(cx) == "<div>\n  <img src=\"\">\n  <di");
        ensure!(
            editor
                .update(cx, |editor, cx| editor.display_text(cx))
                .contains("src=\"\"")
        );
        Ok(())
    }

    // Hold the worker busy so the test controls when the real service response
    // arrives without needing to render the isolated workspace.
    fn fixture_command(
        &mut self,
        operation: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.market.service.running = true;
        self.local_language_command(operation, window, cx);
        self.activate(self.active, window, cx);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.path == "background.txt")
        {
            self.close(index, window, cx);
        }
        ensure!(self.language_progress().is_some());
        ensure!(self.local_format_pending() == (operation == "format"));
        if operation == "format" {
            self.save(window, cx);
            ensure!(!self.busy && self.error && self.notice.contains("Formatage"));
            self.present(Form::Copy, window, cx);
            self.input
                .update(cx, |field, cx| field.set_text("copy.html", window, cx));
            ensure!(self.apply(window, cx).is_err() && matches!(self.form, Some(Form::Copy)));
            self.dismiss(window, cx);
        }
        self.market.service.running = false;
        let job = self
            .market
            .service
            .queued
            .take()
            .context("missing HTML command")?;
        let text = job.snapshot.text();
        let cursor = job.origin.selection.map_or(0, |selection| selection.head);
        let response = request(job.operation, &text, cursor)?;
        self.publish_language_result(job.operation, job.origin, text, Ok(response), window, cx);
        ensure!(self.language_progress().is_none());
        Ok(())
    }
}
