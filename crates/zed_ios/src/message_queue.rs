//! Ordered, thread-local follow-ups. No serialized file text or credentials.
use anyhow::{Result, ensure};
use std::collections::VecDeque;
use uuid::Uuid;

#[derive(Clone)]
pub struct Entry {
    pub id: Uuid,
    sequence: u64,
    pub text: String,
    pub edit: bool,
    pub steer: bool,
    pub stamp: [u8; 32],
    pub sources: crate::agent_context::Sources,
}

#[derive(Default)]
pub struct Queue {
    pub entries: VecDeque<Entry>,
    pub paused: Option<String>,
    pub expanded: bool,
    next: u64,
}

impl Queue {
    pub fn first(&self) -> Option<&Entry> {
        self.entries.front()
    }
    pub fn get(&self, id: Uuid) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }
    pub fn remove(&mut self, id: Uuid) {
        self.entries.retain(|e| e.id != id);
        if self.entries.is_empty() {
            self.clear();
        }
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.expanded = false;
        self.paused = None;
    }
    pub fn pause(&mut self, reason: impl Into<String>) {
        if !self.entries.is_empty() {
            self.paused = Some(reason.into());
        }
    }
    pub fn set(
        &mut self,
        id: Option<Uuid>,
        text: String,
        edit: bool,
        stamp: [u8; 32],
        sources: crate::agent_context::Sources,
    ) -> Result<()> {
        crate::thread_store::validate_prompt(&text)?;
        if let Some(id) = id {
            let item = self
                .entries
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or_else(|| anyhow::anyhow!("Message retiré de la file"))?;
            item.text = text;
            item.stamp = stamp;
            item.sources = sources;
        } else {
            ensure!(
                self.entries.len() < crate::thread_store::MAX_TURNS,
                "File pleine"
            );
            self.entries.push_back(Entry {
                id: Uuid::new_v4(),
                sequence: self.next,
                text,
                edit,
                steer: false,
                stamp,
                sources,
            });
            self.next += 1;
            self.paused = None;
        }
        Ok(())
    }
    // A provider error must not lose a dequeued message or send the next one.
    pub fn failed(&mut self, entry: Option<Entry>) {
        if let Some(e) = entry
            && self.get(e.id).is_none()
        {
            let at = self
                .entries
                .partition_point(|other| other.sequence < e.sequence);
            self.entries.insert(at, e);
        }
        self.pause("Envoi interrompu");
    }
    pub fn candidate(&self, editing: Option<Uuid>) -> Option<&Entry> {
        self.first()
            .filter(|e| self.paused.is_none() && Some(e.id) != editing)
    }
    // A steer is a separate user message on the wire. The local turn stores
    // both questions, so a failed/retried turn never drops its second part.
    pub fn steering(&self, editing: Option<Uuid>, stamp: [u8; 32], prompt: &str) -> Option<&Entry> {
        self.candidate(editing).filter(|e| {
            e.steer
                && !e.edit
                && e.stamp == stamp
                && prompt.len() + 2 + e.text.len() <= crate::thread_store::MAX_PROMPT
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair() -> Queue {
        let mut q = Queue::default();
        for s in ["un", "deux"] {
            q.set(None, s.into(), false, [7; 32], Default::default())
                .unwrap()
        }
        q
    }
    #[test]
    fn fifo_edit_and_stale_callback() {
        let mut q = pair();
        let id = q.first().unwrap().id;
        assert!(q.candidate(Some(id)).is_none());
        q.set(
            Some(id),
            "révision".into(),
            false,
            [8; 32],
            Default::default(),
        )
        .unwrap();
        assert_eq!(q.candidate(None).unwrap().text, "révision");
        q.remove(id);
        assert!(
            q.set(
                Some(id),
                "périmé".into(),
                false,
                [7; 32],
                Default::default()
            )
            .is_err()
        );
        assert_eq!(q.first().unwrap().text, "deux");
    }
    #[test]
    fn failure_restores_once_and_stop_pauses() {
        let mut q = pair();
        let first = q.first().unwrap().clone();
        q.remove(first.id);
        q.failed(Some(first.clone()));
        q.failed(Some(first));
        assert_eq!(q.entries.len(), 2);
        assert!(q.candidate(None).is_none());
        q.set(None, "trois".into(), false, [7; 32], Default::default())
            .unwrap();
        assert_eq!(q.candidate(None).unwrap().text, "un");
        q.pause("Arrêt");
        assert!(q.candidate(None).is_none());
    }
    #[test]
    fn out_of_order_failure_preserves_position() {
        let mut q = pair();
        let second = q.entries[1].clone();
        q.remove(second.id);
        q.set(None, "trois".into(), false, [7; 32], Default::default())
            .unwrap();
        q.failed(Some(second));
        assert_eq!(
            q.entries
                .iter()
                .map(|e| e.text.as_str())
                .collect::<Vec<_>>(),
            ["un", "deux", "trois"]
        );
    }
    #[test]
    fn steer_only_first_matching_context() {
        let mut q = pair();
        q.entries[1].steer = true;
        assert!(q.steering(None, [7; 32], "initial").is_none());
        let id = q.first().unwrap().id;
        q.remove(id);
        assert!(q.steering(None, [0; 32], "initial").is_none());
        let available = crate::thread_store::MAX_PROMPT - 2 - "deux".len();
        assert!(q.steering(None, [7; 32], &"x".repeat(available)).is_some());
        assert!(
            q.steering(None, [7; 32], &"x".repeat(available + 1))
                .is_none()
        );
        assert_eq!(q.steering(None, [7; 32], "initial").unwrap().text, "deux");
        q.entries[0].edit = true;
        assert!(q.steering(None, [7; 32], "initial").is_none());
    }
}
