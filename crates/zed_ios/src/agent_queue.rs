//! Agent follow-ups never depend on which editor happens to have focus when
//! the provider finishes. Only the originating tab can advance its queue.
use super::*;
use crate::{agent_review::Input, agent_tools::Allowed};
use uuid::Uuid;

actions!(
    agent,
    [
        SendImmediately,
        SendNextQueuedMessage,
        EditFirstQueuedMessage,
        RemoveFirstQueuedMessage,
        ToggleSteerFirstQueuedMessage,
        ClearMessageQueue
    ]
);

#[derive(Clone, Copy)]
pub(super) enum Dispatch {
    Normal,
    Immediate,
    Queued(Uuid),
}
impl Dispatch {
    pub(super) fn interrupts(self) -> bool {
        !matches!(self, Self::Normal)
    }
}
#[derive(Clone, Copy)]
pub(super) struct Composer {
    pub owner: gpui::EntityId,
    pub message: Option<Uuid>,
    pub edit: bool,
}

pub(super) const ACTIONS: &[(&str, &str)] = &[
    (
        "agent::SendNextQueuedMessage",
        "Agent · Envoyer le premier message maintenant",
    ),
    (
        "agent::EditFirstQueuedMessage",
        "Agent · Modifier le premier message en attente",
    ),
    (
        "agent::RemoveFirstQueuedMessage",
        "Agent · Retirer le premier message",
    ),
    (
        "agent::ToggleSteerFirstQueuedMessage",
        "Agent · Basculer la priorité après un outil",
    ),
    ("agent::ClearMessageQueue", "Agent · Vider la file"),
];

impl Workspace {
    pub(super) fn agent_stamp(
        &self,
        thinking: crate::thread_store::Thinking,
        profile: &str,
        allowed: &Allowed,
        documents: &[Input],
        targets: &[gpui::EntityId],
        sources: &crate::agent_context::Sources,
    ) -> Result<[u8; 32]> {
        let context = serde_json::to_string(&(
            self.agent_scope().ok(),
            self.settings.endpoint(),
            self.settings.model(),
            thinking,
            profile,
            allowed.schemas(),
            documents,
            sources,
            format!("{targets:?}"),
        ))?;
        Ok(crate::project_search::hash(&context))
    }

    fn queue_stamp(
        &self,
        edit: bool,
        sources: &crate::agent_context::Sources,
        cx: &App,
    ) -> Result<[u8; 32]> {
        let (profile, allowed) = self.profile_policy(edit)?;
        let (docs, targets) = self.resolve_sources(self.active, edit, sources, cx)?;
        self.agent_stamp(
            self.thread_thinking(&self.tabs.get(self.active).context("Fichier fermé")?.thread),
            &profile,
            &allowed,
            &docs,
            &targets,
            sources,
        )
    }

    pub(super) fn steer_for_tool(&self, cx: &App) -> Option<(Uuid, String)> {
        let t = &self.tabs.get(self.active)?.thread;
        let p = t.pending.as_ref()?;
        if self.form.is_some()
            || p.edit
            || p.stamp != self.queue_stamp(false, &p.sources, cx).ok()?
        {
            return None;
        }
        let entry = t.queue.steering(None, p.stamp, &p.prompt)?;
        Some((entry.id, entry.text.clone()))
    }

    pub(super) fn advance_queue(&mut self, owner: gpui::EntityId, cx: &mut Context<Self>) {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.entity_id() == owner)
        else {
            return;
        };
        let t = &self.tabs[index].thread;
        if t.writing != 0
            || t.failed
            || t.pending.is_some()
            || t.proposal.is_some()
            || t.deferred()
            || t.record.archived
            || t.library.is_some()
            || t.profiles.is_some()
        {
            return;
        }
        let editing = match &self.form {
            Some(Form::Follow(c)) if c.owner == owner => c.message,
            _ => None,
        };
        if editing.is_some() && t.queue.first().map(|e| e.id) == editing {
            self.tabs[index]
                .thread
                .queue
                .pause("Validez la modification pour reprendre");
            return;
        }
        let Some(entry) = t.queue.candidate(editing).cloned() else {
            return;
        };
        if let Err(e) = self.send_at(
            index,
            entry.text,
            entry.edit,
            Dispatch::Queued(entry.id),
            cx,
        ) {
            self.tabs[index].thread.queue.pause(e.to_string());
        }
        cx.notify();
    }

    pub(super) fn compose_follow(
        &mut self,
        message: Option<Uuid>,
        edit: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() || self.busy {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let owner = tab.editor.entity_id();
        let t = &tab.thread;
        if t.record.archived || t.library.is_some() || t.proposal.is_some() || t.deferred() {
            return;
        }
        let mut edit = edit;
        let mut text = None;
        if let Some(id) = message {
            let Some(entry) = t.queue.get(id) else { return };
            text = Some(entry.text.clone());
            edit = entry.edit;
        }
        self.present_with_text(
            Form::Follow(Composer {
                owner,
                message,
                edit,
            }),
            text,
            win,
            cx,
        );
    }

    pub(super) fn submit_follow(
        &mut self,
        composer: Composer,
        text: String,
        now: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Composer {
            owner,
            message,
            edit,
        } = composer;
        let t = &self
            .tabs
            .get(self.active)
            .filter(|tab| tab.editor.entity_id() == owner)
            .context("Fichier actif modifié")?
            .thread;
        ensure!(
            !self.busy
                && !t.failed
                && !t.record.archived
                && t.proposal.is_none()
                && !t.deferred()
                && t.library.is_none(),
            "Terminez la revue ou l’enregistrement"
        );
        ensure!(
            message.is_none_or(|id| t.queue.get(id).is_some()),
            "Message retiré"
        );
        crate::thread_store::validate_prompt(&text)?;
        if now {
            self.send_at(self.active, text, edit, Dispatch::Immediate, cx)?;
            if let Some(id) = message {
                self.tabs[self.active].thread.queue.remove(id);
            }
        } else {
            ensure!(
                message.is_some()
                    || t.record.turns.len()
                        + t.queue.entries.len()
                        + usize::from(t.pending.is_some())
                        < crate::thread_store::MAX_TURNS,
                "Limite de 100 échanges"
            );
            let sources = self.active_sources(self.active);
            let stamp = self.queue_stamp(edit, &sources, cx)?;
            let q = &mut self.tabs[self.active].thread.queue;
            q.set(message, text, edit, stamp, sources)?;
            if message.is_some() {
                q.paused = None;
            }
        }
        self.dismiss(win, cx);
        self.show_review(win, cx);
        Ok(())
    }

    pub(super) fn send_immediately(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if !self.check_composer(cx) {
            return;
        }
        let text = self.input.read(cx).text(cx);
        let result = match self.form.clone() {
            Some(Form::Follow(c)) => self.submit_follow(c, text, true, win, cx),
            Some(Form::Prompt(edit)) if !self.busy => self
                .send_at(self.active, text, edit, Dispatch::Immediate, cx)
                .map(|()| self.dismiss(win, cx)),
            _ => return,
        };
        if let Err(error) = result {
            self.message(error.to_string(), true, cx);
        }
    }

    pub(super) fn queue_action(
        &mut self,
        command: &str,
        target: Option<Uuid>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() || self.busy {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let owner = tab.editor.entity_id();
        let thread = &mut tab.thread;
        let q = &mut thread.queue;
        if command == "queue-add" || command == "queue-edit-file" {
            return self.compose_follow(None, command == "queue-edit-file", win, cx);
        }
        let Some(entry) = target
            .or_else(|| q.first().map(|e| e.id))
            .and_then(|id| q.get(id))
            .cloned()
        else {
            return;
        };
        match command {
            "agent::ClearMessageQueue" => q.clear(),
            "agent::RemoveFirstQueuedMessage" => q.remove(entry.id),
            "agent::ToggleSteerFirstQueuedMessage" if !entry.edit => {
                if let Some(item) = q.entries.iter_mut().find(|e| e.id == entry.id) {
                    item.steer = !item.steer;
                }
            }
            "agent::EditFirstQueuedMessage" => {
                return self.compose_follow(Some(entry.id), entry.edit, win, cx);
            }
            "agent::SendNextQueuedMessage" => {
                if let Err(e) = self.send_at(
                    self.active,
                    entry.text,
                    entry.edit,
                    Dispatch::Queued(entry.id),
                    cx,
                ) {
                    self.tabs[self.active].thread.queue.pause(e.to_string());
                    self.message(e.to_string(), true, cx);
                }
                cx.notify();
                return;
            }
            "queue-toggle" => q.expanded = !q.expanded,
            _ => return,
        }
        if command == "agent::RemoveFirstQueuedMessage" {
            self.advance_queue(owner, cx);
        }
        cx.notify();
    }
}

pub(super) fn bind(cx: &mut App) {
    use gpui::KeyBinding;
    let panel = Some("DuoAgent");
    cx.bind_keys([
        KeyBinding::new(
            "cmd-shift-enter",
            SendImmediately,
            Some("DuoComposer > Editor"),
        ),
        KeyBinding::new("cmd-alt-shift-enter", SendNextQueuedMessage, panel),
        KeyBinding::new("cmd-ctrl-e", EditFirstQueuedMessage, panel),
        KeyBinding::new("cmd-shift-backspace", RemoveFirstQueuedMessage, panel),
        KeyBinding::new("cmd-ctrl-s", ToggleSteerFirstQueuedMessage, panel),
        KeyBinding::new("cmd-alt-backspace", ClearMessageQueue, panel),
    ]);
}
