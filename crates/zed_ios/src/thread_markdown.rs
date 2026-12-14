//! An unsaved conversation is an independent editor, never a project path.
//! A URI with an empty component cannot pass storage::validate. A random id
//! distinguishes two snapshots even when their titles and contents match.
use super::*;

impl Document {
    pub(super) fn tab_title(&self) -> &str {
        self.draft_title
            .as_deref()
            .unwrap_or_else(|| leaf(&self.path))
    }
}

impl Workspace {
    pub(super) fn open_thread_markdown(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(tab) = self
            .tabs
            .get_mut(self.active)
            .filter(|tab| tab.thread.can_read())
        else {
            return self.message("Ouvrez une conversation dans Agent.", true, cx);
        };
        let t = &mut tab.thread;
        let pending = t
            .pending
            .as_ref()
            .map(|p| (p.prompt.as_str(), p.preview.as_str()));
        let mut text = t.record.markdown(&t.activity, pending);
        let title = if t.record.title.is_empty() {
            "Conversation".into()
        } else {
            t.record.title.clone()
        };
        t.options = false;
        // Keep the original text, selection, search and conversation on the
        // source tab. No project operation or clipboard change on open.
        language::LineEnding::normalize(&mut text);
        let key = format!("untitled://{}/Conversation.md", uuid::Uuid::new_v4());
        debug_assert!(storage::validate(&key).is_err());
        let mut draft = self.create_document(
            key,
            PreparedText::new(String::new(), DocumentParent::Untracked),
            None,
            win,
            cx,
        );
        draft.draft_title = Some(title);
        draft.thread.private = true;
        draft.editor.update(cx, |e, cx| e.set_text(text, win, cx));
        draft.dirty = true;
        self.tabs.push(draft);
        self.sidebar = false;
        self.error = false;
        self.activate(self.tabs.len() - 1, win, cx);
        self.message("Brouillon · Non enregistré", false, cx);
    }

    pub(super) fn save_draft(
        &mut self,
        owner: Entity<Editor>,
        after: AfterDraft,
        path: String,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let tab = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.editor == owner && tab.draft_title.is_some())
            .context("Le document actif a changé")?;
        ensure!(
            languages::markdown(&path),
            "Choisissez un nom Markdown, par exemple conversation.md"
        );
        ensure!(
            owner
                .update(cx, |e, cx| e.marked_text_range(win, cx))
                .is_none(),
            "Terminez la saisie en cours"
        );
        let project = self.project.clone().context("Projet fermé")?;
        let text = tab.contents(true, cx)?;
        storage::validate_text(text.as_bytes())?;
        let snapshot = tab.buffer.read(cx).text_snapshot();
        self.dismiss(win, cx);
        // Copy creates exclusively, unlike Save which updates an existing file.
        self.start(
            project,
            path,
            Operation::Copy(text),
            Some(Completion::SaveDraft(owner, snapshot, after)),
            win,
            cx,
        );
        Ok(())
    }
}

#[derive(Clone)]
pub(super) enum AfterDraft {
    Stay,
    Close(tab_session::Batch),
    SaveAll,
}
