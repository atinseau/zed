//! Zed edit predictions. Automatic requests never leave the active buffer.
//! An explicit simulator action can ask the local FIM model for one suggestion.
use super::*;
use crate::prediction_text::{allowed, continuations};
use edit_prediction_types::{
    EditPrediction, EditPredictionDelegate, EditPredictionDiscardReason as Discard,
    EditPredictionIconSet, EditPredictionRequestTrigger as Trigger,
};
use editor::actions as action;
use language::{Anchor, BufferSnapshot, ToOffset as _};
use std::time::Duration;

#[cfg(target_env = "sim")]
fn infill(text: &str, at: usize) -> Result<Vec<String>> {
    use crate::prediction_text::{clean_model, context};
    use std::io::Read;
    let (prefix, suffix) = context(text, at);
    ensure!(
        !prefix.trim().is_empty() && !prefix.contains("<|") && !suffix.contains("<|"),
        "Contexte de prédiction invalide"
    );
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()?;
    let response = client
        .post("http://127.0.0.1:18517/v1/completions")
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(
            &serde_json::json!({"model":"default_model","prompt":prefix,"suffix":suffix}),
        )?)
        .send()?
        .error_for_status()?;
    let mut bytes = Vec::new();
    response.take(16385).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 16384);
    let response: serde_json::Value = serde_json::from_slice(&bytes)?;
    let choice = response["choices"][0]["text"]
        .as_str()
        .context("Réponse invalide")?;
    Ok(clean_model(choice, suffix).into_iter().collect())
}

struct Choices {
    snapshot: BufferSnapshot,
    at: usize,
    items: Vec<String>,
    index: usize,
}
impl Choices {
    // Preserve the tail after Zed accepts a word/line, or the user types it.
    // Never rebase a suggestion across a change elsewhere in the document.
    fn reconcile(&mut self, snapshot: &BufferSnapshot, at: usize) -> bool {
        if self.snapshot.version() == snapshot.version() {
            return at == self.at;
        }
        if at <= self.at || snapshot.len() != self.snapshot.len() + at - self.at {
            return false;
        }
        let before = self.snapshot.text();
        let now = snapshot.text();
        if !now.starts_with(&before[..self.at]) || now[at..] != before[self.at..] {
            return false;
        }
        let inserted = &now[self.at..at];
        self.items.rotate_left(self.index);
        self.index = 0;
        self.items.retain_mut(|s| {
            if s.len() <= inserted.len() || !s.starts_with(inserted) {
                return false;
            }
            s.drain(..inserted.len());
            true
        });
        self.at = at;
        self.snapshot = snapshot.clone();
        !self.items.is_empty()
    }
}

#[derive(Default)]
pub(super) struct Provider {
    pub(super) automatic: bool,
    ask_model: bool,
    pub(super) pending: Option<gpui::Task<()>>,
    choices: Option<Choices>,
    pub(super) status: Option<&'static str>,
    generation: u64,
}

impl Provider {
    pub(super) fn count(&self) -> usize {
        self.choices.as_ref().map_or(0, |v| v.items.len())
    }
    pub(super) fn reset(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.ask_model = false;
        let changed = self.pending.is_some() || self.choices.is_some() || self.status.is_some();
        self.pending = None;
        self.choices = None;
        self.status = None;
        if changed {
            cx.notify()
        }
    }
    fn cycle(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(list) = &mut self.choices {
            let n = list.items.len();
            list.index = (list.index + if forward { 1 } else { n - 1 }) % n;
            cx.notify();
        }
    }
}

impl EditPredictionDelegate for Provider {
    fn name() -> &'static str {
        "duo"
    }
    fn display_name() -> &'static str {
        "Duo"
    }
    fn show_predictions_in_menu() -> bool {
        false
    }
    fn supports_jump_to_edit() -> bool {
        false
    }
    fn icons(&self, _: &App) -> EditPredictionIconSet {
        EditPredictionIconSet::new(icons::IconName::ZedPredict)
    }
    fn is_enabled(&self, _: &Entity<Buffer>, _: Anchor, _: &App) -> bool {
        true
    }
    fn is_refreshing(&self, _: &App) -> bool {
        self.pending.is_some()
    }
    fn accept(&mut self, cx: &mut Context<Self>) {
        self.reset(cx)
    }
    fn discard(&mut self, reason: Discard, cx: &mut Context<Self>) {
        // Completion requests can temporarily own the menu while a keystroke
        // is processed. Recheck cursor and version when the result arrives.
        if reason == Discard::Ignored && self.pending.is_some() && self.choices.is_none() {
            return;
        }
        self.reset(cx)
    }
    fn suggest(
        &mut self,
        buffer: &Entity<Buffer>,
        cursor: Anchor,
        cx: &mut Context<Self>,
    ) -> Option<EditPrediction> {
        let choices = self.choices.as_mut()?;
        let snapshot = buffer.read(cx).snapshot();
        let at = cursor.to_offset(&snapshot);
        if !choices.reconcile(&snapshot, at) {
            self.reset(cx);
            return None;
        }
        let anchor = snapshot.anchor_before(at);
        Some(EditPrediction::Local {
            id: None,
            edits: vec![(anchor..anchor, choices.items[choices.index].as_str().into())],
            cursor_position: None,
            edit_preview: None,
        })
    }
    fn refresh(
        &mut self,
        buffer: Entity<Buffer>,
        cursor: Anchor,
        delay: Duration,
        trigger: Trigger,
        cx: &mut Context<Self>,
    ) {
        let explicit = trigger == Trigger::Explicit;
        if !explicit
            && (!self.automatic || trigger != Trigger::BufferEdit || self.choices.is_some())
        {
            return;
        }
        let model = self.ask_model && explicit;
        self.reset(cx);
        let generation = self.generation;
        let snapshot = buffer.read(cx).snapshot();
        let at = cursor.to_offset(&snapshot);
        if explicit {
            self.status = Some(if model { "Qwen…" } else { "Recherche…" });
            cx.notify();
        }
        self.pending = Some(cx.spawn(async move |this, cx| {
            if !explicit {
                cx.background_executor()
                    .timer(delay.max(Duration::from_millis(220)))
                    .await;
            }
            let source = snapshot.clone();
            let result = cx
                .background_spawn(async move {
                    let text = source.text();
                    #[cfg(target_env = "sim")]
                    if model {
                        return infill(&text, at);
                    }
                    Ok::<_, anyhow::Error>(continuations(&text, at))
                })
                .await;
            let _ = this.update(cx, |provider, cx| {
                if provider.generation != generation {
                    return;
                }
                provider.pending = None;
                provider.status = None;
                if buffer.read(cx).snapshot().version() == snapshot.version() {
                    match result {
                        Ok(items) if !items.is_empty() => {
                            provider.choices = Some(Choices {
                                snapshot,
                                at,
                                items,
                                index: 0,
                            })
                        }
                        Ok(_) if explicit => provider.status = Some("Aucune prédiction"),
                        Err(_) => provider.status = Some("Qwen indisponible"),
                        _ => {}
                    }
                }
                cx.notify();
            });
        }));
    }
}

pub(super) struct Handle {
    pub(super) provider: Entity<Provider>,
    _subscription: gpui::Subscription,
}

impl Workspace {
    pub(super) fn prediction_options(
        &self,
        cx: &App,
    ) -> Vec<(&'static str, &'static str, &'static str)> {
        let Some(tab) = self.tabs.get(self.active) else {
            return Vec::new();
        };
        if tab.draft_title.is_some() || tab.editor.read(cx).read_only(cx) || !allowed(&tab.path) {
            return Vec::new();
        }
        let enabled = tab
            .predictions
            .as_ref()
            .is_some_and(|p| p.provider.read(cx).automatic);
        let mut list = vec![
            (
                "editor::ShowEditPrediction",
                "code",
                "Prédire depuis ce fichier",
            ),
            (
                "editor::ToggleEditPrediction",
                "code",
                if enabled {
                    "Arrêter les prédictions auto."
                } else {
                    "Prédictions auto. dans ce fichier"
                },
            ),
        ];
        if cfg!(target_env = "sim") {
            list.push(("predict-model", "code", "Prédire avec Qwen local"))
        }
        if !enabled && tab.predictions.is_some() {
            list.push(("prediction-off", "close", "Désactiver dans cet onglet"))
        }
        list
    }

    pub(super) fn predict(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let editor = tab.editor.clone();
        if tab.draft_title.is_some() || !allowed(&tab.path) || editor.read(cx).read_only(cx) {
            self.message("Prédictions exclues pour ce fichier", true, cx);
            return;
        }
        let toggle = name == "editor::ToggleEditPrediction";
        let auto = tab
            .predictions
            .as_ref()
            .is_some_and(|p| p.provider.read(cx).automatic);
        if name == "prediction-off" || toggle && auto {
            tab.predictions = None;
            editor.update(cx, |e, cx| {
                e.set_edit_prediction_provider::<Provider>(
                    None,
                    Trigger::ProviderChanged,
                    window,
                    cx,
                )
            });
            self.message("Prédictions désactivées dans cet onglet", false, cx);
            return;
        }
        let Some(p) = tab
            .predictions
            .as_ref()
            .map(|p| p.provider.clone())
            .or_else(|| {
                if !matches!(
                    name,
                    "editor::ShowEditPrediction" | "predict-model" | "editor::ToggleEditPrediction"
                ) {
                    return None;
                }
                let provider = cx.new(|_| Provider::default());
                let _subscription = cx.observe(&provider, |_, _, cx| cx.notify());
                editor.update(cx, |e, cx| {
                    e.set_edit_prediction_provider(
                        Some(provider.clone()),
                        Trigger::ProviderChanged,
                        window,
                        cx,
                    )
                });
                tab.predictions = Some(Handle {
                    provider: provider.clone(),
                    _subscription,
                });
                Some(provider)
            })
        else {
            return;
        };
        window.focus(&editor.focus_handle(cx), cx);
        match name {
            "editor::ToggleEditPrediction" => {
                p.update(cx, |p, _| p.automatic = true);
                self.message("Prédictions auto. dans cet onglet · hors ligne", false, cx)
            }
            "editor::NextEditPrediction" | "editor::PreviousEditPrediction" => p
                .update(cx, |p, cx| {
                    p.cycle(name == "editor::NextEditPrediction", cx)
                }),
            "predict-close" => p.update(cx, Provider::reset),
            "editor::ShowEditPrediction" | "predict-model" => {
                let e = editor.read(cx);
                use editor::ToOffset as _;
                let buffer = e.buffer().read(cx).snapshot(cx);
                let selections = e.selections.disjoint_anchors();
                if selections.len() != 1
                    || selections[0].start.to_offset(&buffer)
                        != selections[0].end.to_offset(&buffer)
                    || e.in_snippet()
                    || e.context_menu_visible()
                    || !e.edit_predictions_enabled()
                {
                    self.message("Prédiction indisponible à cette position", true, cx);
                    return;
                }
                p.update(cx, |p, cx| {
                    p.reset(cx);
                    p.ask_model = name == "predict-model";
                });
                editor.update(cx, |e, cx| {
                    e.refresh_edit_prediction(false, true, Trigger::Explicit, window, cx);
                });
                p.update(cx, |p, _| p.ask_model = false);
            }
            _ => editor.update(cx, |e, cx| {
                if !e.has_active_edit_prediction() || e.read_only(cx) {
                    return;
                }
                match name {
                    "editor::AcceptNextWordEditPrediction" => e.accept_next_word_edit_prediction(
                        &action::AcceptNextWordEditPrediction,
                        window,
                        cx,
                    ),
                    "editor::AcceptNextLineEditPrediction" => e.accept_next_line_edit_prediction(
                        &action::AcceptNextLineEditPrediction,
                        window,
                        cx,
                    ),
                    "editor::AcceptEditPrediction" => {
                        e.accept_edit_prediction(&action::AcceptEditPrediction, window, cx)
                    }
                    _ => {}
                }
            }),
        }
        cx.notify();
    }
}

pub(super) fn actions(mut root: gpui::Div, cx: &Context<Workspace>) -> gpui::Div {
    macro_rules! capture {
        ($name:ident) => {
            root = root.capture_action(cx.listener(|w, _: &action::$name, window, cx| {
                if w.accepts_editor_commands(window, cx) {
                    cx.stop_propagation();
                    w.predict(concat!("editor::", stringify!($name)), window, cx);
                }
            }));
        };
    }
    capture!(ToggleEditPrediction);
    capture!(ShowEditPrediction);
    capture!(NextEditPrediction);
    capture!(PreviousEditPrediction);
    root
}
