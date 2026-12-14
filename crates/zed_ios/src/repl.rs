//! Project-scoped Jupyter session. Only the paired Mac may execute a selection.
use super::*;
use editor::{
    Anchor, ToOffset,
    display_map::{BlockPlacement, BlockProperties, BlockStyle, CustomBlockId},
};
use futures::{StreamExt, channel::mpsc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc as controls;

pub(crate) type Request = super::session_wire::Request<Event>;
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Event {
    Approval,
    Starting,
    Running {
        index: usize,
    },
    Clear {
        index: usize,
    },
    Image {
        index: usize,
        #[serde(deserialize_with = "decode_png")]
        png: Option<Arc<gpui::RenderImage>>,
    },
    Output {
        index: usize,
        text: String,
        error: bool,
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
// Decode on the SSH worker before delivering the frame to GPUI.
fn decode_png<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Arc<gpui::RenderImage>>, D::Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let encoded = String::deserialize(input)?;
    let result = (|| {
        if encoded.len() > 524288 {
            return None;
        }
        let bytes = STANDARD.decode(encoded.trim()).ok()?;
        if image::guess_format(&bytes).ok()? != image::ImageFormat::Png {
            return None;
        }
        let size = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if u64::from(size.0) * u64::from(size.1) > 1024 * 1024 {
            return None;
        }
        let raster = crate::raster::decode(&bytes).ok()?;
        Some(Arc::new(gpui::RenderImage::new(raster.frames)))
    })();
    Ok(result)
}
impl super::session_wire::Message for Event {
    fn complete(&self) -> bool {
        matches!(self, Self::Stopped | Self::Error { .. })
    }
}

pub(super) fn thumbnail(image: &Arc<gpui::RenderImage>) -> impl IntoElement + use<> {
    let size = image.size(0);
    let (width, height) = (size.width.0 as f32, size.height.0 as f32);
    let scale = (218. / width).min(118. / height).min(1.0);
    gpui::img(image.clone())
        .w(px(width * scale))
        .h(px(height * scale))
}

pub(super) struct Cell {
    editor: gpui::WeakEntity<Editor>,
    range: std::ops::Range<Anchor>,
    pub path: String,
    pub line: u32,
    pub code: String,
    pub text: String,
    pub image: Option<Arc<gpui::RenderImage>>,
    pub error: bool,
    pub ran: bool,
    pub block: Option<CustomBlockId>,
}
impl Cell {
    pub(super) fn remove(&mut self, cx: &mut App) {
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None)
        }
        if let Some(id) = self.block.take() {
            let _ = self.editor.update(cx, |ed, cx| {
                ed.remove_blocks([id].into_iter().collect(), None, cx)
            });
        }
    }
    fn render(&mut self, cx: &mut App) {
        if self.text.is_empty() && self.image.is_none() {
            return;
        }
        let mut lines = self
            .text
            .lines()
            .take(6)
            .map(|s| s.chars().take(180).collect::<String>())
            .collect::<Vec<_>>();
        let count = lines.len();
        if self.text.lines().nth(6).is_some() {
            lines.push("…".into())
        }
        let image = self.image.clone();
        let result = lines.join("\n");
        let color = if self.error { 0xf38b8b } else { 0x9ac989 };
        let range = self.range.clone();
        let _ = self.editor.update(cx, |ed, cx| {
            let snap = ed.buffer().read(cx).snapshot(cx);
            if snap.text_for_range(range.clone()).collect::<String>() != self.code {
                return;
            }
            self.block = ed
                .insert_blocks(
                    [BlockProperties {
                        placement: BlockPlacement::Below(range.end),
                        height: Some(if image.is_some() {
                            9
                        } else {
                            (count + 1) as u32
                        }),
                        style: BlockStyle::Sticky,
                        priority: 0,
                        render: Arc::new(move |_| {
                            div()
                                .w_full()
                                .overflow_hidden()
                                .px_3()
                                .py_1()
                                .bg(rgb(0x252930))
                                .text_color(rgb(color))
                                .text_size(px(13.))
                                .when_some(image.as_ref(), |block, img| block.child(thumbnail(img)))
                                .when(image.is_none(), |block| block.child(result.clone()))
                                .into_any_element()
                        }),
                    }],
                    None,
                    cx,
                )
                .first()
                .copied();
        });
    }
}
#[derive(Default)]
pub(super) struct State {
    pub id: Option<uuid::Uuid>,
    tx: Option<controls::Sender<Value>>,
    pub message: String,
    pub busy: bool,
    pub running: bool,
    pub active: bool,
    pub failed: bool,
    pub pending: Vec<Cell>,
    pub history: VecDeque<Cell>,
}

impl State {
    fn finish(&mut self, cx: &mut App) {
        self.running = false;
        self.busy = false;
        for mut cell in self.pending.drain(..).filter(|c| c.ran) {
            self.history.retain_mut(|old| {
                if old.editor == cell.editor && old.range.start == cell.range.start {
                    old.remove(cx);
                    false
                } else {
                    true
                }
            });
            cell.render(cx);
            self.history.push_front(cell);
            if self.history.len() > 32
                && let Some(mut old) = self.history.pop_back()
            {
                old.remove(cx)
            }
        }
    }
    fn event(&mut self, event: Event, cx: &mut App) {
        match event {
            Event::Approval => self.message = "Validez les cellules sur le Mac".into(),
            Event::Starting => self.message = "Démarrage du noyau…".into(),
            Event::Running { index } => {
                self.active = true;
                self.running = true;
                self.message = format!("Exécution · {}/{}", index + 1, self.pending.len());
                if let Some(cell) = self.pending.get_mut(index) {
                    cell.ran = true
                }
            }
            Event::Image { index, png } => {
                if let Some(cell) = self.pending.get_mut(index) {
                    if let Some(previous) = cell.image.take() {
                        cx.drop_image(previous, None)
                    }
                    cell.image = png;
                }
                // Bound retained GPU textures even for a long batch.
                let mut count = 0;
                for cell in self.pending.iter_mut().rev().chain(self.history.iter_mut()) {
                    if cell.image.is_some() {
                        count += 1;
                    }
                    if count > 4 && cell.image.is_some() {
                        cell.remove(cx)
                    }
                }
            }
            Event::Output { index, text, error } => {
                if let Some(cell) = self.pending.get_mut(index) {
                    cell.text.push_str(&text);
                    cell.error |= error;
                }
            }
            Event::Clear { index } => {
                if let Some(cell) = self.pending.get_mut(index) {
                    if let Some(image) = cell.image.take() {
                        cx.drop_image(image, None)
                    }
                    cell.text.clear();
                    cell.error = false
                }
            }
            Event::Idle { interrupted } => {
                self.failed = self.pending.iter().any(|c| c.error);
                self.message = if interrupted {
                    "Calcul interrompu"
                } else if self.failed {
                    "Erreur Python"
                } else {
                    "Noyau prêt"
                }
                .into();
                self.finish(cx)
            }
            Event::Denied { active } => {
                self.message = "Exécution refusée sur le Mac".into();
                self.active = active;
                self.failed = true;
                self.finish(cx)
            }
            Event::Reset => {
                self.active = false;
                self.busy = false;
                self.message = "Session réinitialisée · démarrage au prochain calcul".into()
            }
            Event::Stopped | Event::Error { .. } => {
                self.active = false;
                self.tx = None;
                self.id = None;
                self.message = if let Event::Error { text } = event {
                    self.failed = true;
                    text
                } else {
                    "Noyau arrêté".into()
                };
                self.finish(cx)
            }
        }
    }
    pub fn control(&mut self, op: &str, cx: &mut Context<Workspace>) {
        if op == "interrupt" && !self.running || op == "restart" && self.busy {
            return;
        }
        if let Some(tx) = &self.tx
            && tx.try_send(json!({"op":op})).is_ok()
        {
            self.message = match op {
                "interrupt" => "Interruption…",
                "restart" => "Redémarrage…",
                _ => "Arrêt…",
            }
            .into();
            self.busy = true;
            cx.notify()
        }
    }
}

impl Workspace {
    pub(super) fn open_repl(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() || self.busy {
            return;
        }
        self.panel = Panel::Repl;
        self.menu_open = false;
        self.file_menu_open = false;
        if self.wide_layout(win) {
            self.sidebar = true
        } else {
            self.compact_panel = true
        }
        win.dismiss_virtual_keyboard();
        cx.notify();
    }
    pub(super) fn repl_ready(&self) -> bool {
        matches!(&self.project,Some(Project::Server(remote)) if storage::repl_enabled(remote))
    }
    pub(super) fn clear_cells(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let ed = tab.editor.read(cx);
        let snap = ed.buffer().read(cx).snapshot(cx);
        let cursor = ed.selections.newest_anchor().head().to_offset(&snap);
        let point = snap.offset_to_point(cursor);
        self.repl.history.retain_mut(|cell| {
            if all
                || cell.editor == tab.editor.downgrade()
                    && (snap.offset_to_point(cell.range.start.to_offset(&snap)).row
                        ..=snap.offset_to_point(cell.range.end.to_offset(&snap)).row)
                        .contains(&point.row)
            {
                cell.remove(cx);
                false
            } else {
                true
            }
        });
        cx.notify()
    }
    fn repl_cells(&self, cx: &App) -> Result<(Vec<Cell>, Option<u32>)> {
        let tab = self
            .tabs
            .get(self.active)
            .context("Ouvrez un fichier Python")?;
        ensure!(tab.path.ends_with(".py"), "Ouvrez un fichier .py");
        let ed = tab.editor.read(cx);
        let multi = ed.buffer().read(cx).read(cx);
        let snapshot = tab.buffer.read(cx).snapshot();
        let selection = ed.selections.newest_anchor();
        let start = snapshot.offset_to_point(selection.start.to_offset(&multi).0);
        let mut end = snapshot.offset_to_point(selection.end.to_offset(&multi).0);
        if end.row > start.row && end.column == 0 {
            end.row -= 1;
            end.column = snapshot.line_len(end.row)
        }
        let (ranges, next) = language::code_cells(&snapshot, start..end);
        ensure!(ranges.len() <= 32, "Sélectionnez 32 cellules au maximum");
        let mut cells = vec![];
        let mut advance = next.map(|p| p.row);
        for span in ranges {
            let code = multi.text_for_range(span.clone()).collect::<String>();
            if code.trim().is_empty() {
                continue;
            }
            if next.is_none() {
                advance = Some((span.end.row + 1).min(snapshot.max_point().row))
            }
            cells.push(Cell {
                editor: tab.editor.downgrade(),
                range: multi.anchor_after(span.start)..multi.anchor_before(span.end),
                path: tab.path.clone(),
                line: span.start.row + 1,
                code,
                text: String::new(),
                image: None,
                error: false,
                ran: false,
                block: None,
            });
        }
        ensure!(!cells.is_empty(), "Aucune cellule à exécuter");
        Ok((cells, advance))
    }
    pub(super) fn run_cells(&mut self, advance: bool, win: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() || self.busy || self.repl.busy {
            return;
        }
        self.open_repl(win, cx);
        self.repl.failed = false;
        if let Err(e) = self.submit_cells(advance, win, cx) {
            self.repl.message = format!("{e:#}");
            self.repl.failed = true;
        }
        cx.notify();
    }
    fn submit_cells(
        &mut self,
        advance: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(Project::Server(remote)) = self.project.clone() else {
            anyhow::bail!("Jupyter nécessite le profil Ce Mac")
        };
        ensure!(self.repl_ready(), "Activez --repl sur Ce Mac");
        let (cells, next) = self.repl_cells(cx)?;
        let req = json!({"op":"run","path":cells[0].path,"cells":cells.iter().map(|c|&c.code).collect::<Vec<_>>()});
        let data = serde_json::to_vec(&req)?;
        ensure!(data.len() <= 65536, "Les cellules dépassent 64 Kio");
        if let Some(tx) = &self.repl.tx {
            tx.try_send(req).context("Session Jupyter indisponible")?;
        } else {
            let (tx, commands) = controls::channel(8);
            let (events, mut rx) = mpsc::channel(16);
            let id = uuid::Uuid::new_v4();
            self.repl.id = Some(id);
            self.repl.tx = Some(tx);
            let job = cx.background_spawn(async move {
                let request = Request {
                    data,
                    commands,
                    events,
                };
                let Reply::SessionComplete =
                    storage::paired_request(&remote, ssh::PairedRequest::Repl(request))?
                else {
                    anyhow::bail!("Profil Ce Mac non vérifié")
                };
                anyhow::Ok(())
            });
            cx.spawn(async move |view, cx| {
                while let Some(event) = rx.next().await {
                    if !view
                        .update(cx, |w, cx| {
                            if w.repl.id != Some(id) {
                                return false;
                            }
                            w.repl.event(event, cx);
                            cx.notify();
                            true
                        })
                        .unwrap_or(false)
                    {
                        return;
                    }
                }
                let result = job.await;
                let _ = view.update(cx, |w, cx| {
                    if w.repl.id == Some(id) {
                        let text = result
                            .err()
                            .map(|e| format!("{e:#}"))
                            .unwrap_or_else(|| "Session interrompue".into());
                        w.repl.event(Event::Error { text }, cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.repl.pending = cells;
        self.repl.busy = true;
        self.repl.message = "Connexion au Mac…".into();
        if advance && let Some(row) = next {
            self.jump(finder::Position::Cursor(row + 1, 1), win, cx)
        }
        Ok(())
    }
}
