use super::*;
use crate::agent_context::{Sources, SymbolAttachment};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) const PAGE: usize = 6;

pub(super) struct Picker {
    pub field: Entity<Editor>,
    pub index: Option<Arc<symbols::Index>>,
    pub rows: Vec<usize>,
    pub selected: usize,
    pub loading: bool,
    pub error: String,
    pub preview: Option<SymbolAttachment>,
    pub revision: usize,
    scope: String,
    query: String,
    cancelled: Arc<AtomicBool>,
    _subscription: gpui::Subscription,
    search: Option<gpui::Task<()>>,
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Workspace {
    pub(super) fn symbol_picker(&self) -> Option<&Picker> {
        self.composer
            .as_ref()
            .filter(|s| s.picking)?
            .symbol
            .as_ref()
    }

    fn symbol_picker_mut(&mut self) -> Option<&mut Picker> {
        self.composer
            .as_mut()
            .filter(|s| s.picking)?
            .symbol
            .as_mut()
    }

    pub(super) fn show_symbol_context(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if !self.picking_context() || self.busy {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let result = self.agent_scope().and_then(|scope| {
            let job = self.project_symbol_index(true, cancelled.clone(), cx)?;
            Ok((scope, job))
        });
        let (scope, job) = match result {
            Ok(data) => data,
            Err(error) => return self.message(error.to_string(), true, cx),
        };
        let field = cx.new(|cx| {
            let mut field = Editor::single_line(win, cx);
            field.set_placeholder_text("Nom du symbole", win, cx);
            field
        });
        let subscription =
            cx.subscribe_in(&field, win, |w, field, event: &EditorEvent, win, cx| {
                if w.symbol_picker()
                    .is_none_or(|picker| picker.field != *field)
                {
                    return;
                }
                match event {
                    EditorEvent::BufferEdited => w.filter_context_symbols(cx),
                    EditorEvent::InputIgnored { text } if matches!(text.as_ref(), "\n" | "\r") => {
                        w.symbol_context_key("enter", win, cx);
                    }
                    _ => {}
                }
            });
        let Some(session) = self.composer.as_mut() else {
            return;
        };
        session.symbol = Some(Picker {
            field,
            index: None,
            rows: Vec::new(),
            selected: 0,
            loading: true,
            error: String::new(),
            preview: None,
            revision: 0,
            scope,
            query: String::new(),
            cancelled: cancelled.clone(),
            _subscription: subscription,
            search: None,
        });
        win.focus(&self.agent_focus, cx);
        win.dismiss_virtual_keyboard();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            if let Err(error) = view.update(cx, |w, cx| {
                let Some(picker) = w
                    .symbol_picker_mut()
                    .filter(|p| Arc::ptr_eq(&p.cancelled, &cancelled))
                else {
                    return;
                };
                match result {
                    Ok(index) => {
                        picker.index = Some(Arc::new(index));
                        w.filter_context_symbols(cx);
                    }
                    Err(error) => {
                        picker.loading = false;
                        picker.error = error.to_string();
                        cx.notify();
                    }
                }
            }) {
                eprintln!("Index des symboles fermé · {error}");
            }
        })
        .detach();
    }

    fn filter_context_symbols(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.symbol_picker_mut() else {
            return;
        };
        let Some(index) = picker.index.clone() else {
            return;
        };
        picker.revision = picker.revision.wrapping_add(1);
        picker.search = None;
        picker.error.clear();
        picker.rows.clear();
        picker.selected = 0;
        picker.preview = None;
        picker.query = picker.field.read(cx).text(cx);
        picker.loading = false;
        cx.notify();
        let query = picker.query.trim().to_owned();
        if query.is_empty() {
            picker.rows.extend(0..index.outline.items.len());
            return;
        }
        if query.len() > 1024 {
            picker.error = "Recherche trop longue".into();
            return;
        }
        picker.loading = true;
        let cancelled = picker.cancelled.clone();
        let revision = picker.revision;
        let executor = cx.background_executor().clone();
        let job = cx.background_spawn(async move {
            let hits = index.outline.search(&query, executor).await;
            let mut hits = hits
                .into_iter()
                .filter_map(|hit| {
                    let id = hit.candidate_id();
                    hit.as_match().map(|m| (id, m.score))
                })
                .collect::<Vec<_>>();
            hits.sort_by(|a, b| b.1.total_cmp(&a.1));
            hits.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        });
        picker.search = Some(cx.spawn(async move |view, cx| {
            let rows = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                if let Some(picker) = w.symbol_picker_mut()
                    && picker.revision == revision
                    && Arc::ptr_eq(&picker.cancelled, &cancelled)
                {
                    picker.rows = rows;
                    picker.loading = false;
                    cx.notify();
                }
            }) {
                eprintln!("Recherche de symbole fermée · {error}");
            }
        }));
    }

    pub(super) fn preview_symbol(
        &mut self,
        row: usize,
        revision: usize,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.symbol_picker_mut() else {
            return;
        };
        if picker.loading
            || revision != picker.revision
            || picker.field.read(cx).text(cx) != picker.query
        {
            return;
        }
        let Some((&id, index)) = picker.rows.get(row).zip(picker.index.as_ref()) else {
            return;
        };
        picker.selected = row;
        picker.error.clear();
        match index.excerpt(id, picker.scope.clone()) {
            Ok(source) => picker.preview = Some(source),
            Err(error) => picker.error = error.to_string(),
        }
        win.focus(&self.agent_focus, cx);
        win.dismiss_virtual_keyboard();
        cx.notify();
    }

    pub(super) fn symbol_context_key(
        &mut self,
        key: &str,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.symbol_picker_mut() else {
            return;
        };
        if key == "escape" {
            if picker.preview.take().is_none() {
                if let Some(session) = &mut self.composer {
                    session.symbol = None;
                }
            } else {
                picker.error.clear();
            }
            win.focus(&self.agent_focus, cx);
            win.dismiss_virtual_keyboard();
        } else if picker.preview.is_none() && !picker.rows.is_empty() && !picker.loading {
            let last = picker.rows.len() - 1;
            match key {
                "up" => picker.selected = picker.selected.checked_sub(1).unwrap_or(last),
                "down" => picker.selected = (picker.selected + 1) % picker.rows.len(),
                "pageup" => picker.selected = picker.selected.saturating_sub(PAGE),
                "pagedown" => picker.selected = (picker.selected + PAGE).min(last),
                "enter" => {
                    let (row, revision) = (picker.selected, picker.revision);
                    self.preview_symbol(row, revision, win, cx);
                }
                _ => return,
            }
        }
        cx.notify();
    }

    pub(super) fn attach_symbol(&mut self, only: bool, cx: &mut Context<Self>) {
        let result = (|| -> Result<Sources> {
            let session = self
                .composer
                .as_ref()
                .filter(|s| s.picking)
                .context("Saisie fermée")?;
            let preview = session
                .symbol
                .as_ref()
                .and_then(|p| p.preview.as_ref())
                .context("Choisissez un symbole")?;
            ensure!(!only || !session.edit, "Le fichier actif doit rester joint");
            let mut sources = if only {
                Sources::default()
            } else {
                session.sources.clone()
            };
            sources
                .symbols
                .retain(|other| !preview.same_location(other));
            sources.symbols.push(preview.clone());
            self.resolve_sources(self.active, session.edit, &sources, cx)?;
            Ok(sources)
        })();
        if let Some(session) = self.composer.as_mut() {
            match result {
                Ok(sources) => {
                    session.sources = sources;
                    session.symbol = None;
                }
                Err(error) => {
                    if let Some(picker) = &mut session.symbol {
                        picker.error = error.to_string();
                    }
                }
            }
            cx.notify();
        }
    }
}
