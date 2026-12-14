use super::*;
use crate::thread_store::{Effort, Thinking};

actions!(
    agent,
    [
        ToggleThinkingMode,
        ToggleThinkingEffortMenu,
        CycleThinkingEffort,
        SaveThreadAsDefaults,
        ResetThreadToDefaults
    ]
);

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ios) enum Change {
    Menu,
    Toggle,
    Cycle,
    Choose(Thinking),
    Save,
    Reset,
}

pub(in crate::ios) const COMMANDS: [(&str, &str, Change); 5] = [
    (
        "agent::ToggleThinkingEffortMenu",
        "Agent · Niveau de raisonnement",
        Change::Menu,
    ),
    (
        "agent::ToggleThinkingMode",
        "Agent · Activer ou désactiver le raisonnement",
        Change::Toggle,
    ),
    (
        "agent::CycleThinkingEffort",
        "Agent · Niveau de raisonnement suivant",
        Change::Cycle,
    ),
    (
        "agent::SaveThreadAsDefaults",
        "Agent · Enregistrer le profil et le niveau comme valeurs par défaut",
        Change::Save,
    ),
    (
        "agent::ResetThreadToDefaults",
        "Agent · Revenir aux réglages par défaut",
        Change::Reset,
    ),
];

pub(super) fn listen(panel: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! action {
        ($name:ident, $change:ident) => {
            cx.listener(|w, _: &$name, win, cx| w.change_thinking(Change::$change, win, cx))
        };
    }
    panel
        .on_action(action!(ToggleThinkingEffortMenu, Menu))
        .on_action(action!(ToggleThinkingMode, Toggle))
        .on_action(action!(CycleThinkingEffort, Cycle))
        .on_action(action!(SaveThreadAsDefaults, Save))
        .on_action(action!(ResetThreadToDefaults, Reset))
}

fn name(mode: Thinking) -> &'static str {
    match mode {
        Thinking::Automatic => "Automatique",
        Thinking::Disabled(_) | Thinking::Enabled(Effort::None) => "Désactivé",
        Thinking::Enabled(Effort::Minimal) => "Minimal",
        Thinking::Enabled(Effort::Low) => "Faible",
        Thinking::Enabled(Effort::Medium) => "Moyen",
        Thinking::Enabled(Effort::High) => "Élevé",
        Thinking::Enabled(Effort::XHigh) => "Très élevé",
        Thinking::Enabled(Effort::Max) => "Maximal",
    }
}

impl Workspace {
    pub(in crate::ios) fn change_thinking(
        &mut self,
        change: Change,
        win: &mut Window,
        cx: &mut Cx,
    ) {
        if self.form.is_some() {
            return;
        }
        if let Err(error) = self.try_thinking(change, win, cx) {
            self.message(error.to_string(), true, cx);
        }
        cx.notify();
    }

    fn try_thinking(&mut self, change: Change, win: &mut Window, cx: &mut Cx) -> Result<()> {
        self.can_change_profile()?;
        let thread = &self.tabs[self.active].thread;
        ensure!(
            !thread.picking && thread.queue.first().is_none(),
            "Terminez la sélection ou la file en cours."
        );
        if !self.error {
            self.clear_notice = None;
            self.notice.clear();
        }
        let current = self.thread_thinking(thread);
        let catalog = self.agent_catalog();
        let mut profile = None;
        let next = match change {
            Change::Toggle => current.toggle(),
            Change::Cycle => {
                ensure!(
                    !matches!(current, Thinking::Disabled(_)),
                    "Activez d’abord le raisonnement."
                );
                current.cycle()
            }
            Change::Choose(level) => level,
            Change::Save => {
                let id = catalog.id(thread).to_owned();
                ensure!(
                    catalog.get(&id).is_some(),
                    "Choisissez un profil disponible."
                );
                ensure!(
                    !thread.private,
                    "Un fil temporaire ne modifie pas les réglages par défaut."
                );
                self.update_catalog(cx, |catalog| {
                    catalog.default_profile = id;
                    catalog.thinking = current;
                    Ok(())
                })?;
                self.message(
                    "Profil et raisonnement enregistrés pour ce projet et ce modèle.",
                    false,
                    cx,
                );
                return Ok(());
            }
            Change::Reset => {
                let id = catalog.default_id();
                let default = catalog.get(id).context("Profil par défaut introuvable")?;
                if id != catalog.id(thread) {
                    ensure!(
                        thread.retry.is_none(),
                        "Terminez la reprise avant de changer de profil."
                    );
                    profile = Some((id.to_owned(), agent_profiles::readable(default)));
                }
                catalog.thinking
            }
            Change::Menu => {
                self.toggle_thread_menu(agent::ThreadMenu::Thinking, win, cx);
                return Ok(());
            }
        };
        ensure!(next.valid(), "Niveau de raisonnement invalide");
        if next == current && profile.is_none() {
            return Ok(());
        }
        let tab = &mut self.tabs[self.active];
        let owner = tab.editor.entity_id();
        let thread = &mut tab.thread;
        if let Some((id, can_read)) = profile {
            thread.record.profile = id;
            thread.explore &= can_read;
            thread.rejected = None;
            thread.error.clear();
        }
        thread.record.thinking = Some(next);
        let visible = thread.menu == Some(agent::ThreadMenu::Thinking);
        self.save_thread(owner, cx);
        if !visible {
            self.message(format!("Raisonnement · {}", name(next)), false, cx);
        }
        Ok(())
    }

    pub(super) fn thinking_panel(
        &self,
        panel: gpui::Div,
        thread: &agent::Thread,
        cx: &Cx,
    ) -> gpui::Div {
        let catalog = self.agent_catalog();
        let current = self.thread_thinking(thread);
        let id = catalog.id(thread);
        let profile = |id: &str| {
            catalog
                .get(id)
                .map(|p| p.name.to_string())
                .unwrap_or_else(|| "Profil indisponible".into())
        };
        let list = div()
            .id("thinking-options")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .child(
                row().justify_between().child(label("Raisonnement")).child(
                    button(cx, "thinking-done", "", "Terminé", BLUE, |w, win, cx| {
                        w.change_thinking(Change::Menu, win, cx)
                    })
                    .h(px(44.)),
                ),
            )
            .child(tools_view::note(
                format!("{} · {}", self.settings.model(), profile(id)),
                MUTED,
            ));
        let choice = |key: &'static str, text: &'static str, active: bool, mode| {
            let item = row()
                .id(key)
                .h(px(44.))
                .justify_center()
                .rounded_md()
                .bg(rgb(if active { SELECT } else { TITLE }))
                .text_color(rgb(if active { BLUE } else { TEXT }))
                .text_size(px(13.))
                .gap_1()
                .when(active, |r| r.child(icon("check", BLUE)))
                .child(text)
                .on_click(cx.listener(move |w, _, win, cx| {
                    w.change_thinking(Change::Choose(mode), win, cx)
                }));
            let item = div().flex_1().min_w_0().child(item);
            #[cfg(target_env = "sim")]
            let item = workspace_smoke::agent_diagnostics_smoke::locate(key, item);
            item
        };
        let disabled = match current {
            Thinking::Automatic => Thinking::Disabled(Effort::Medium),
            Thinking::Disabled(level) | Thinking::Enabled(level) => Thinking::Disabled(level),
        };
        let mut levels = div().min_w(px(270.)).flex_1().child(
            row()
                .gap_1()
                .mb_1()
                .child(choice(
                    "thinking-auto",
                    "Automatique",
                    current == Thinking::Automatic,
                    Thinking::Automatic,
                ))
                .child(choice(
                    "thinking-off",
                    "Désactivé",
                    current == disabled,
                    disabled,
                )),
        );
        for group in Effort::OPENAI_COMPATIBLE_SELECTABLE.chunks(3) {
            let mut line = row().gap_1().mb_1();
            for level in group {
                let mode = Thinking::Enabled(*level);
                line = line.child(choice(level.value(), name(mode), mode == current, mode));
            }
            levels = levels.child(line);
        }
        let detail = match current.parameter() {
            None => "Le serveur choisit le niveau. Aucun paramètre supplémentaire.".into(),
            Some(value) => format!(
                "reasoning_effort = {value} · Vérifiez la compatibilité et le coût auprès du fournisseur."
            ),
        };
        levels = levels.child(tools_view::note(detail, MUTED));
        let mut defaults = div().min_w(px(270.)).flex_1().child(
            div()
                .p_2()
                .rounded_md()
                .bg(rgb(LINE))
                .child(label("Valeurs par défaut"))
                .child(tools_view::note(
                    format!(
                        "Ce projet et ce modèle · {} · {}",
                        profile(catalog.default_id()),
                        name(catalog.thinking)
                    ),
                    MUTED,
                )),
        );
        if id != catalog.default_id() || current != catalog.thinking {
            if !thread.private {
                defaults = defaults.child(
                    button(
                        cx,
                        "thinking-save",
                        "check",
                        "Enregistrer le profil et le niveau",
                        BLUE,
                        |w, win, cx| w.change_thinking(Change::Save, win, cx),
                    )
                    .h(px(44.)),
                );
            }
            defaults = defaults.child(
                button(
                    cx,
                    "thinking-reset",
                    "arrow_left",
                    "Revenir aux valeurs par défaut",
                    TEXT,
                    |w, win, cx| w.change_thinking(Change::Reset, win, cx),
                )
                .h(px(44.)),
            );
        }
        panel.child(
            list.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(levels)
                    .child(defaults),
            ),
        )
    }
}
