//! A notebook is a projection of the workspace document. The JSON editor owns
//! the undo stack, checkpoints, SSH revision and unsaved state.
use super::*;
use crate::notebook_file::{Book, multiline};
use futures::{StreamExt, channel::mpsc};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc as controls;
use zed_actions::notebook as action;

pub(crate) type Request = super::session_wire::Request<Event>;
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Event {
    Approval,
    Starting,
    Running {
        index: usize,
    },
    Record {
        index: usize,
        count: u64,
        outputs: Vec<Value>,
    },
    Idle {
        interrupted: bool,
    },
    Denied {
        active: bool,
    },
    Reset,
    Stopped,
    Error {
        text: String,
    },
}
impl super::session_wire::Message for Event {
    fn complete(&self) -> bool {
        matches!(self, Self::Stopped | Self::Error { .. })
    }
}

pub(super) fn matches(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".ipynb")
}
pub(super) fn bind(cx: &mut App) {
    let command = Some("DuoNotebook");
    let both = Some("DuoNotebook || (DuoCell > Editor)");
    cx.bind_keys([
        KeyBinding::new("cmd-enter", action::Run, both),
        KeyBinding::new("shift-enter", action::RunAndAdvance, both),
        KeyBinding::new("cmd-shift-enter", action::RunAll, both),
        KeyBinding::new("cmd-shift-r", action::RestartKernel, command),
        KeyBinding::new("ctrl-c", action::InterruptKernel, command),
        KeyBinding::new("up", action::NotebookMoveUp, command),
        KeyBinding::new("down", action::NotebookMoveDown, command),
        KeyBinding::new("alt-up", action::MoveCellUp, command),
        KeyBinding::new("alt-down", action::MoveCellDown, command),
        KeyBinding::new("enter", action::EnterEditMode, command),
        KeyBinding::new("escape", action::EnterCommandMode, Some("DuoCell > Editor")),
        KeyBinding::new("cmd-m", action::AddCodeBlock, command),
        KeyBinding::new("cmd-shift-m", action::AddMarkdownBlock, command),
        KeyBinding::new("backspace", action::DeleteCell, command),
        KeyBinding::new("cmd-z", Undo, command),
        KeyBinding::new("cmd-shift-z", Redo, command),
    ]);
}
#[derive(Clone, Copy)]
pub(super) enum Op {
    Open,
    Raw,
    Select(usize),
    Edit,
    Done,
    Menu,
    Next,
    Previous,
    Add(bool),
    Delete,
    Move(isize),
    Clear,
    Run,
    All,
    Advance,
    Control(&'static str),
    Undo,
    Redo,
}
pub(super) struct Edit {
    pub editor: Entity<Editor>,
    _subscription: gpui::Subscription,
}
struct Batch {
    source: String,
    path: String,
    cells: Vec<usize>,
    results: Vec<(usize, u64, Vec<Value>)>,
}
pub(super) struct State {
    pub book: Book,
    source: String,
    pub index: usize,
    pub raw: bool,
    pub menu: bool,
    pub edit: Option<Edit>,
    pub focus: gpui::FocusHandle,
    pub scroll: gpui::ScrollHandle,
    pub status: String,
    pub busy: bool,
    pub running: bool,
    pub id: Option<uuid::Uuid>,
    tx: Option<controls::Sender<Value>>,
    batch: Option<Batch>,
    pub markdown: std::collections::HashMap<usize, Rendered>,
    pub image: Option<std::sync::Arc<gpui::RenderImage>>,
}
pub(super) struct Rendered {
    pub entity: Entity<markdown::Markdown>,
    source: String,
    _observer: gpui::Subscription,
}
impl State {
    pub(super) fn open(
        path: &str,
        editor: &Entity<Editor>,
        cx: &mut Context<Workspace>,
    ) -> Result<Self> {
        ensure!(matches(path), "Choisissez un fichier .ipynb");
        let source = editor.read(cx).text(cx);
        let book = Book::parse(&source)?;
        let mut n = Self {
            book,
            source,
            index: 0,
            raw: false,
            menu: false,
            edit: None,
            focus: cx.focus_handle(),
            scroll: Default::default(),
            status: String::new(),
            busy: false,
            running: false,
            id: None,
            tx: None,
            batch: None,
            markdown: Default::default(),
            image: None,
        };
        n.preview(cx);
        Ok(n)
    }
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if !self.menu
            && let Some(e) = &self.edit
        {
            window.focus(&e.editor.focus_handle(cx), cx)
        } else {
            window.focus(&self.focus, cx)
        }
    }
    // Bound the number of rich views even for files with thousands of cells.
    pub fn page(&self) -> std::ops::Range<usize> {
        let start = self.index / 32 * 32;
        start..(start + 32).min(self.book.cells().len())
    }
    fn preview(&mut self, cx: &mut Context<Workspace>) {
        let page = self.page();
        self.markdown
            .retain(|i, _| page.contains(i) && self.book.cells()[*i]["cell_type"] == "markdown");
        for i in page {
            if self.book.cells()[i]["cell_type"] != "markdown" {
                continue;
            }
            let source = self.book.source(i).unwrap_or_default();
            if self.markdown.get(&i).is_some_and(|m| m.source == source) {
                continue;
            }
            let entity = cx.new(|cx| {
                markdown::Markdown::new_with_options(
                    source.clone().into(),
                    None,
                    None,
                    markdown::MarkdownOptions {
                        parse_html: false,
                        ..Default::default()
                    },
                    cx,
                )
            });
            let _observer = cx.observe(&entity, |_, _, cx| cx.notify());
            self.markdown.insert(
                i,
                Rendered {
                    entity,
                    source,
                    _observer,
                },
            );
        }
        if let Some(previous) = self.image.take() {
            cx.drop_image(previous, None)
        }
        if let Some(outputs) = self
            .book
            .cells()
            .get(self.index)
            .and_then(|cell| cell["outputs"].as_array())
        {
            self.image = outputs
                .iter()
                .find_map(|o| multiline(&o["data"]["image/png"]))
                .and_then(|s| repl::png(&s));
        }
    }
    fn start_edit(&mut self, win: &mut Window, cx: &mut Context<Workspace>) -> Result<()> {
        if self.edit.is_some() {
            return Ok(());
        }
        let text = self
            .book
            .source(self.index)
            .context("Ajoutez une cellule")?;
        let file = match self.book.cells()[self.index]["cell_type"].as_str() {
            Some("markdown") => "cell.md",
            Some("code") if self.book.python() => "cell.py",
            _ => "cell.txt",
        };
        let language = languages::load(file, cx)?;
        let buffer = cx.new(|cx| {
            let mut b = Buffer::local(text, cx);
            if let Some(language) = language {
                b.set_language_async(Some(language), cx)
            }
            b
        });
        let editor = cx.new(|cx| Editor::for_buffer(buffer, None, win, cx));
        let subscription = cx.subscribe_in(&editor, win, |w, editor, event, win, cx| {
            if !matches!(event, EditorEvent::BufferEdited) {
                return;
            }
            let Some(tab) = w.tabs.iter_mut().find(|t| {
                t.notebook
                    .as_ref()
                    .and_then(|n| n.edit.as_ref())
                    .is_some_and(|e| e.editor == *editor)
            }) else {
                return;
            };
            let n = tab.notebook.as_mut().unwrap();
            let text = editor.read(cx).text(cx);
            if n.book.set_source(n.index, &text).is_ok() {
                n.commit(&tab.editor, win, cx);
                cx.notify();
            }
        });
        self.edit = Some(Edit {
            editor,
            _subscription: subscription,
        });
        Ok(())
    }
    fn commit(&mut self, editor: &Entity<Editor>, win: &mut Window, cx: &mut Context<Workspace>) {
        let text = self.book.encode();
        if text != self.source {
            self.source = text.clone();
            editor.update(cx, |ed, cx| {
                ed.set_text(text, win, cx);
                if self.edit.is_none() {
                    ed.finalize_last_transaction(cx)
                }
            });
        }
    }
}
pub(super) fn sync(tab: &mut Document, win: &mut Window, cx: &mut Context<Workspace>) {
    let Some(n) = &mut tab.notebook else { return };
    let source = tab.editor.read(cx).text(cx);
    if source == n.source {
        return;
    }
    let focused = n.focus.contains_focused(win, cx)
        || n.edit
            .as_ref()
            .is_some_and(|e| e.editor.focus_handle(cx).contains_focused(win, cx));
    n.edit = None;
    if let Ok(book) = Book::parse(&source) {
        n.source = source;
        n.book = book;
        n.index = n.index.min(n.book.cells().len().saturating_sub(1));
        n.preview(cx);
        if focused && !n.raw {
            n.focus(win, cx)
        }
    } else {
        tab.notebook = None;
        if focused {
            win.focus(&tab.editor.focus_handle(cx), cx)
        }
    }
}

impl Workspace {
    pub(super) fn notebook_op(&mut self, op: Op, win: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            return;
        }
        if let Err(e) = self.notebook_action(op, win, cx) {
            self.message(format!("{e:#}"), true, cx)
        }
        self.focus(win, cx);
        cx.notify()
    }
    fn notebook_action(&mut self, op: Op, win: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        use Op::*;
        let ready = self.repl_ready();
        let tab = self.tabs.get_mut(self.active).context("Aucun notebook")?;
        ensure!(matches(&tab.path), "Choisissez un fichier .ipynb");
        if matches!(op, Open) && tab.notebook.is_none() {
            tab.notebook = Some(State::open(&tab.path, &tab.editor, cx)?)
        }
        let n = tab.notebook.as_mut().context("Notebook invalide")?;
        if matches!(op, Menu) {
            n.menu = !n.menu;
            return Ok(());
        }
        n.menu = false;
        if matches!(op, Open) {
            n.raw = false;
            return Ok(());
        }
        ensure!(!n.raw, "Ouvrez le notebook");
        if let Control(name) = op {
            ensure!(name != "interrupt" || n.running, "Aucun calcul en cours");
            ensure!(!n.busy || name != "restart", "Calcul en cours");
            n.tx.as_ref()
                .context("Aucun noyau actif")?
                .try_send(json!({"op":name}))
                .context("Noyau indisponible")?;
            n.status = "En attente du noyau…".into();
            n.busy = true;
            return Ok(());
        }
        if matches!(
            op,
            Edit | Add(_) | Delete | Move(_) | Clear | Run | All | Advance | Undo | Redo
        ) {
            ensure!(
                !self.busy && !tab.editor.read(cx).read_only(cx),
                "Document indisponible ou en lecture seule"
            );
        }
        if matches!(op, Edit) {
            return n.start_edit(win, cx);
        }
        if n.edit.take().is_some() {
            n.preview(cx);
            tab.editor
                .update(cx, |ed, cx| ed.finalize_last_transaction(cx))
        }
        let mut change = false;
        let mut run = None;
        let i = n.index;
        match op {
            Raw => n.raw = true,
            Done => {}
            Select(at) => n.index = at,
            Next => n.index += 1,
            Previous => n.index = i.saturating_sub(1),
            Undo => tab
                .editor
                .update(cx, |ed, cx| ed.undo(&super::Undo, win, cx)),
            Redo => tab
                .editor
                .update(cx, |ed, cx| ed.redo(&super::Redo, win, cx)),
            Add(markdown) => {
                n.index = n.book.add(i, markdown);
                change = true
            }
            Delete => {
                n.index = n.book.delete(i);
                change = true
            }
            Move(by) => {
                n.index = n.book.move_cell(i, by);
                change = n.index != i
            }
            Clear => {
                n.book.clear();
                change = true
            }
            Run | All | Advance => {
                ensure!(!n.busy, "Calcul en cours");
                let all = matches!(op, All);
                if all
                    || n.book
                        .cells()
                        .get(i)
                        .is_some_and(|c| c["cell_type"] == "code")
                {
                    let cells = n.book.runnable((!all).then_some(i))?;
                    if !cells.is_empty() {
                        ensure!(ready, "Jupyter nécessite Ce Mac avec --repl");
                        run = Some(cells);
                    } else {
                        n.status = "Aucun code à exécuter".into()
                    }
                }
                if matches!(op, Advance) {
                    if i + 1 >= n.book.cells().len() {
                        n.index = n.book.add(i, false);
                        change = true
                    } else {
                        n.index += 1
                    }
                }
            }
            _ => unreachable!(),
        }
        n.index = n.index.min(n.book.cells().len().saturating_sub(1));
        if change {
            n.commit(&tab.editor, win, cx)
        }
        n.preview(cx);
        let start = n.page().start;
        n.scroll
            .scroll_to_item(n.index - start + usize::from(start > 0));
        if let Some(cells) = run {
            let Some(Project::Server(remote)) = self.project.clone() else {
                anyhow::bail!("Ce Mac requis")
            };
            n.submit(remote, &tab.path, cells, win, cx)?;
        }
        Ok(())
    }
}

// A kernel belongs to one open tab. Closing it drops the controls channel,
// which closes the SSH stream and makes the Mac reap the kernel.
impl State {
    fn submit(
        &mut self,
        remote: Remote,
        path: &str,
        cells: Vec<(usize, String)>,
        win: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<()> {
        let req = json!({"op":"run","path":path,"cells":cells.iter().map(|(_,code)|code).collect::<Vec<_>>()});
        let data = serde_json::to_vec(&req)?;
        ensure!(data.len() <= 65536, "Les cellules dépassent 64 Kio");
        if let Some(tx) = &self.tx {
            tx.try_send(req).context("Session Jupyter indisponible")?;
        } else {
            let (tx, commands) = controls::channel(8);
            let (events, mut rx) = mpsc::channel(8);
            let id = uuid::Uuid::new_v4();
            self.id = Some(id);
            self.tx = Some(tx);
            let job = cx.background_spawn(async move {
                let request = Request {
                    data,
                    commands,
                    events,
                };
                let Reply::SessionComplete =
                    storage::paired_request(&remote, ssh::PairedRequest::Notebook(request))?
                else {
                    anyhow::bail!("Profil Ce Mac non vérifié")
                };
                anyhow::Ok(())
            });
            cx.spawn_in(win, async move |view, cx| {
                while let Some(event) = rx.next().await {
                    if !view
                        .update_in(cx, |w, win, cx| w.notebook_event(id, event, win, cx))
                        .unwrap_or(false)
                    {
                        return;
                    }
                }
                let text = job
                    .await
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "Session interrompue".into());
                let _ = view.update_in(cx, |w, win, cx| {
                    w.notebook_event(id, Event::Error { text }, win, cx)
                });
            })
            .detach();
        }
        self.batch = Some(Batch {
            source: self.source.clone(),
            path: path.into(),
            cells: cells.into_iter().map(|(i, _)| i).collect(),
            results: Vec::new(),
        });
        self.busy = true;
        self.status = "Connexion au Mac…".into();
        Ok(())
    }
    fn stop(&mut self) {
        self.running = false;
        self.id = None;
        self.tx = None;
        self.batch = None;
        self.busy = false;
    }
    fn record(&mut self, index: usize, count: u64, outputs: Vec<Value>) -> Result<()> {
        let batch = self.batch.as_mut().context("Calcul absent")?;
        ensure!(index == batch.results.len(), "Réponse Jupyter désordonnée");
        let cell = *batch.cells.get(index).context("Cellule inconnue")?;
        batch.results.push((cell, count, outputs));
        Ok(())
    }
    fn complete(
        &mut self,
        path: &str,
        editor: &Entity<Editor>,
        win: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<()> {
        self.busy = false;
        let batch = self.batch.take().context("Calcul absent")?;
        ensure!(
            path == batch.path
                && batch.source == self.source
                && editor.read(cx).text(cx) == self.source
                && !editor.read(cx).read_only(cx),
            "Document modifié · résultats ignorés"
        );
        let mut next = self.book.clone();
        for (i, count, outputs) in batch.results {
            next.record(i, count, outputs)?
        }
        ensure!(
            next.encode().len() <= 2 * 1024 * 1024,
            "Sorties trop grandes · document inchangé"
        );
        self.book = next;
        self.commit(editor, win, cx);
        self.preview(cx);
        Ok(())
    }
}
impl Workspace {
    fn notebook_event(
        &mut self,
        id: uuid::Uuid,
        event: Event,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.notebook.as_ref().is_some_and(|n| n.id == Some(id)))
        else {
            return false;
        };
        let n = tab.notebook.as_mut().unwrap();
        n.running = matches!(event, Event::Running { .. });
        n.status = match event {
            Event::Approval => "Confirmez sur le Mac…".into(),
            Event::Starting => "Démarrage de Python…".into(),
            Event::Running { index } => format!(
                "Calcul · cellule {}",
                1 + n
                    .batch
                    .as_ref()
                    .and_then(|b| b.cells.get(index))
                    .copied()
                    .unwrap_or(index)
            ),
            Event::Record {
                index,
                count,
                outputs,
            } => {
                if let Err(e) = n.record(index, count, outputs) {
                    n.stop();
                    e.to_string()
                } else {
                    "Calcul…".into()
                }
            }
            Event::Idle { interrupted } => match n.complete(&tab.path, &tab.editor, win, cx) {
                Err(e) => e.to_string(),
                Ok(()) if interrupted => "Calcul interrompu".into(),
                Ok(()) => "Python · prêt".into(),
            },
            Event::Reset => {
                n.busy = false;
                "Noyau réinitialisé".into()
            }
            Event::Denied { active } => {
                n.busy = false;
                n.batch = None;
                if !active {
                    n.stop()
                }
                "Exécution refusée".into()
            }
            Event::Stopped => {
                n.stop();
                "Noyau arrêté".into()
            }
            Event::Error { text } => {
                n.stop();
                text
            }
        };
        cx.notify();
        n.id.is_some()
    }
}
