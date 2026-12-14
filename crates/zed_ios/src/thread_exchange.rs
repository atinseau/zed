use super::*;
use crate::{shared_thread, thread_store::Record};
use base64::{Engine as _, prelude::BASE64_STANDARD};

pub(super) struct Import {
    owner: gpui::EntityId,
    original: String,
    scope: String,
    pub record: Record,
    pub omitted: bool,
}

impl agent::Thread {
    fn accepts_import(&self) -> Result<()> {
        ensure!(
            self.writing == 0
                && !self.failed
                && self.proposal.is_none()
                && !self.deferred()
                && self.pending.is_none()
                && self.library.is_none()
                && self.queue.first().is_none(),
            "Terminez la conversation en cours avant d’importer"
        );
        ensure!(
            !self.private
                && self.drafts.iter().all(Option::is_none)
                && self.retry.is_none()
                && self.attachments.is_empty(),
            "Ouvrez un autre onglet pour conserver ce fil ou son brouillon"
        );
        Ok(())
    }
}

impl Workspace {
    pub(super) fn toggle_thread_options(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        self.toggle_thread_menu(agent::ThreadMenu::Options, win, cx)
    }

    pub(super) fn toggle_thread_menu(
        &mut self,
        menu: agent::ThreadMenu,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let t = &mut tab.thread;
        if t.writing != 0
            || t.failed
            || t.pending.is_some()
            || t.proposal.is_some()
            || t.queue.first().is_some()
            || t.library.is_some()
            || t.picking
        {
            return;
        }
        let open = self.panel != Panel::Agent || t.menu != Some(menu);
        t.profiles = None;
        t.output = None;
        t.menu = open.then_some(menu);
        self.panel = Panel::Agent;
        self.sidebar = true;
        self.compact_panel = true;
        self.file_menu_open = false;
        self.menu_open = false;
        win.focus(&self.agent_focus, cx);
        win.dismiss_virtual_keyboard();
        cx.notify();
    }

    pub(super) fn copy_shared_thread(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let record = &tab.thread.record;
        let id = record.id.clone();
        let title = record.title.clone();
        let turns = record.turns.clone();
        self.busy = true;
        self.message("Copie du fil…", false, cx);
        let job = cx.background_spawn(async move {
            shared_thread::encode(&title, &turns).map(|data| BASE64_STANDARD.encode(data))
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                w.busy = false;
                if !w
                    .tabs
                    .get(w.active)
                    .is_some_and(|t| t.thread.record.id == id)
                {
                    return w.message("Copie annulée · conversation modifiée", true, cx);
                }
                match result {
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        w.message("Fil copié pour Zed · texte uniquement", false, cx);
                    }
                    Err(error) => w.message(format!("Copie · {error:#}"), true, cx),
                }
            }) {
                eprintln!("Thread export: {error:#}");
            }
        })
        .detach();
    }

    pub(super) fn import_clipboard(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return self.message("Ouvrez un fichier du projet", true, cx);
        };
        if let Err(error) = tab.thread.accepts_import() {
            return self.message(error.to_string(), true, cx);
        }
        let scope = match self.agent_scope() {
            Ok(scope) => scope,
            Err(error) => return self.message(error.to_string(), true, cx),
        };
        let owner = tab.editor.entity_id();
        let original = tab.thread.record.id.clone();
        let path = tab.path.clone();
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return self.message("Aucun texte dans le presse-papiers", true, cx);
        };
        if text.len() > shared_thread::MAX_COMPRESSED.div_ceil(3) * 4 + 16 {
            return self.message("Fil compressé trop volumineux", true, cx);
        }
        self.busy = true;
        self.message("Lecture du fil…", false, cx);
        let job = cx.background_spawn(async move {
            let bytes = BASE64_STANDARD
                .decode(text.trim())
                .context("Utilisez Copier le fil pour Zed")?;
            let transcript = shared_thread::decode(&bytes)?;
            let record = Record {
                title: transcript.title,
                turns: transcript.turns,
                path,
                ..Default::default()
            };
            record.validate()?;
            anyhow::Ok(Import {
                owner,
                original,
                scope,
                record,
                omitted: transcript.omitted,
            })
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                w.busy = false;
                match result {
                    Err(error) => w.message(format!("Import · {error:#}"), true, cx),
                    Ok(import) => {
                        if w.form.is_some() || w.check_import(&import).is_err() {
                            return w.message("Import annulé · contexte modifié", true, cx);
                        }
                        w.panel = Panel::Agent;
                        w.sidebar = true;
                        w.compact_panel = true;
                        w.present(Form::ThreadImport(std::sync::Arc::new(import)), win, cx);
                    }
                }
            }) {
                eprintln!("Thread import: {error:#}");
            }
        })
        .detach();
    }

    fn check_import(&self, import: &Import) -> Result<()> {
        let tab = self.tabs.get(self.active).context("Fichier fermé")?;
        ensure!(
            tab.editor.entity_id() == import.owner
                && tab.path == import.record.path
                && tab.thread.record.id == import.original
                && self.agent_scope()? == import.scope,
            "Le contexte de destination a changé"
        );
        tab.thread.accepts_import()
    }

    pub(super) fn confirm_import(
        &mut self,
        import: &Import,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.check_import(import)?;
        let scope = import.scope.clone();
        let original = import.original.clone();
        let owner = import.owner;
        let mut record = import.record.clone();
        // Keep the previous thread intact until the new row has committed.
        self.tabs[self.active].thread.writing += 1;
        self.dismiss(win, cx);
        self.busy = true;
        self.message("Enregistrement du fil…", false, cx);
        let job = self.history_queue.run(scope.clone(), cx, move |store| {
            store.save(&record)?;
            record.revision += 1;
            Ok(record)
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update(cx, |w, cx| {
                w.busy = false;
                let current = w.agent_scope().is_ok_and(|s| s == scope);
                let target = w.tabs.iter_mut().enumerate().find(|(_, tab)| {
                    tab.editor.entity_id() == owner && tab.thread.record.id == original
                });
                let mut opened = false;
                if let Some((index, tab)) = target {
                    tab.thread.writing -= 1;
                    if let Ok(ref record) = result
                        && current
                        && index == w.active
                        && w.form.is_none()
                        && tab.path == record.path
                        && tab.thread.accepts_import().is_ok()
                    {
                        tab.thread = agent::Thread {
                            record: record.clone(),
                            namespace: Some(scope),
                            ..Default::default()
                        };
                        opened = true;
                    }
                }
                match result {
                    Err(error) => w.message(format!("Import · {error:#}"), true, cx),
                    Ok(_) if opened => w.message("Fil importé sur cet iPhone", false, cx),
                    Ok(_) => {
                        w.message("Fil importé dans l’historique du projet initial", false, cx)
                    }
                }
            }) {
                eprintln!("Save imported thread: {error:#}");
            }
        })
        .detach();
        Ok(())
    }
}
