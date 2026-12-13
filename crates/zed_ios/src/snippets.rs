use super::*;
use project::snippet_provider::{self, Snippet, format::VsSnippetsFile};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

actions!(snippets, [ConfigureSnippets]);

const GLOBAL: &str = "snippets";
const LIMIT: usize = 256 * 1024;
pub(super) type Entries = Vec<Arc<Snippet>>;
pub(super) type Bundle = BTreeMap<String, Entries>;

#[derive(Default)]
struct Sources {
    personal: BTreeMap<String, Entries>,
    project: Bundle,
    extensions: BTreeMap<String, Bundle>,
}

#[derive(Clone, Default)]
pub(super) struct Library(Rc<RefCell<Sources>>);

pub(super) struct Sheet {
    pub scope: String,
    pub target: Entity<Editor>,
    pub pack: Option<(String, Entries)>,
    pub filter: Entity<Editor>,
    pub scroll: gpui::ScrollHandle,
    _subscription: gpui::Subscription,
    pub draft: Option<Draft>,
    pub error: String,
}

pub(super) struct Draft {
    pub editor: Entity<Editor>,
    pub scope: String,
    base: Option<String>,
}

pub(super) fn scope(language: Option<&language::Language>) -> String {
    language.map_or_else(|| "plaintext".to_owned(), |lang| lang.snippet_scope_id())
}

pub(super) fn directory() -> PathBuf {
    let dir = storage::data().join("snippets");
    #[cfg(target_env = "sim")]
    if std::env::var_os("ZED_IOS_SMOKE").is_some()
        || std::env::var_os("ZED_IOS_MARKET_CHECK").is_some()
    {
        return storage::data().join(format!("qa-snippets-{}", std::process::id()));
    }
    dir
}

fn read(scope: &str) -> Result<Option<String>> {
    ensure!(storage::valid(scope), "Langage inconnu");
    let path = directory().join(format!("{scope}.json"));
    if !path.try_exists()? {
        return Ok(None);
    }
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT as u64,
        "Fichier d’extraits illisible ou trop volumineux"
    );
    Ok(Some(fs::read_to_string(path)?))
}

pub(super) fn parse(source: &str) -> Result<Entries> {
    ensure!(source.len() <= LIMIT, "La bibliothèque dépasse 256 Kio");
    let value: serde_json::Value = serde_json_lenient::from_str(source).context("JSON invalide")?;
    // Check decoded strings before the recursive desktop parser sees them.
    for item in value.as_object().context("Objet JSON attendu")?.values() {
        let body = &item["body"];
        let lines = body
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(body));
        let fields = lines
            .iter()
            .filter_map(|line| line.as_str())
            .map(|line| line.matches('$').count())
            .sum::<usize>();
        ensure!(fields <= 128, "Limite de 128 marqueurs par extrait");
    }
    let file: VsSnippetsFile =
        serde_json::from_value(value).context("Format d’extrait invalide")?;
    let mut list = snippet_provider::file_to_snippets(file, Path::new("snippets.json"))
        .collect::<Result<Entries>>()?;
    ensure!(list.len() <= 512, "Limite de 512 extraits par fichier");
    for entry in &list {
        ensure!(
            !entry.name.trim().is_empty()
                && !entry.prefix.is_empty()
                && entry
                    .prefix
                    .iter()
                    .all(|p| !p.trim().is_empty() && !p.contains(['\n', '\r']) && p.len() <= 128),
            "Nom ou préfixe invalide dans « {} »",
            entry.name
        );
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

impl Library {
    pub fn load(&self, scope: &str) -> Result<()> {
        for key in [GLOBAL, scope] {
            if self.0.borrow().personal.contains_key(key) {
                continue;
            }
            let entries = read(key)?
                .map(|s| parse(&s))
                .transpose()?
                .unwrap_or_default();
            self.0.borrow_mut().personal.insert(key.to_owned(), entries);
        }
        Ok(())
    }

    pub fn entries(&self, scope: &str) -> Entries {
        let sources = self.0.borrow();
        let mut result = BTreeMap::new();
        // Keep personal snippets authoritative if a project reuses a name.
        for map in [&sources.project, &sources.personal] {
            for key in [GLOBAL, scope] {
                for snippet in map.get(key).into_iter().flatten() {
                    result.insert(&snippet.name, snippet.clone());
                }
            }
        }
        // Two extensions can supply different prefixes for the same title.
        // Personal and explicitly enabled project definitions take precedence.
        let mut external = BTreeMap::new();
        for bundle in sources.extensions.values() {
            for key in [GLOBAL, scope] {
                for snippet in bundle.get(key).into_iter().flatten() {
                    if !result.contains_key(&snippet.name) {
                        external
                            .entry((&snippet.name, &snippet.prefix))
                            .or_insert_with(|| snippet.clone());
                    }
                }
            }
        }
        result.into_values().chain(external.into_values()).collect()
    }

    pub fn install(&self, id: String, entries: Bundle) {
        self.0.borrow_mut().extensions.insert(id, entries);
    }

    pub fn uninstall(&self, id: &str) {
        self.0.borrow_mut().extensions.remove(id);
    }

    pub fn filtered(&self, scope: &str, query: &str) -> Entries {
        Self::matching(self.entries(scope), query)
    }

    pub fn matching(mut entries: Entries, query: &str) -> Entries {
        let query = query.to_lowercase();
        if !query.trim().is_empty() {
            entries.retain(|entry| {
                let key = format!(
                    "{} {} {}",
                    entry.name,
                    entry.prefix.join(" "),
                    entry.description.as_deref().unwrap_or_default()
                )
                .to_lowercase();
                query.split_whitespace().all(|word| key.contains(word))
            });
        }
        entries
    }

    pub fn reset_project(&self) {
        self.0.borrow_mut().project.clear();
    }

    pub fn active(&self, scope: &str) -> bool {
        self.0.borrow().project.contains_key(scope)
    }

    pub fn has_prefix(&self, scope: &str, word: &str) -> bool {
        if word.chars().take(2).count() < 2 {
            return false;
        }
        let sources = self.0.borrow();
        let word = word.to_lowercase();
        [&sources.personal, &sources.project]
            .into_iter()
            .chain(sources.extensions.values())
            .any(|map| {
                [GLOBAL, scope].into_iter().any(|key| {
                    map.get(key)
                        .into_iter()
                        .flatten()
                        .flat_map(|s| &s.prefix)
                        .any(|p| p.to_lowercase().starts_with(&word))
                })
            })
    }
}

pub(super) fn project_scope(path: &str) -> Option<&str> {
    path.strip_prefix(".zed/snippets/")?
        .strip_suffix(".json")
        .filter(|s| storage::valid(s))
}

impl Sheet {
    pub fn choices(&self, library: &Library, query: &str) -> Entries {
        if let Some((_, entries)) = &self.pack {
            Library::matching(entries.clone(), query)
        } else {
            library.filtered(&self.scope, query)
        }
    }
}

impl Workspace {
    pub(super) fn show_pack(
        &mut self,
        id: &str,
        scope: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.market.pending
            || self.snippet_sheet.is_some()
            || !self
                .tabs
                .get(self.active)
                .is_some_and(|tab| !tab.editor.read(cx).read_only(cx))
        {
            return;
        }
        let Some(package) = self.market.installed.get(id).filter(|p| p.enabled) else {
            return;
        };
        let Some(entries) = package.snippets.get(scope) else {
            return;
        };
        let pack = (format!("{} · {scope}", package.name), entries.clone());
        self.show_snippets(window, cx);
        if let Some(sheet) = &mut self.snippet_sheet {
            sheet.pack = Some(pack);
            sheet.error.clear();
        }
    }

    pub(super) fn show_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() || self.snippet_sheet.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let scope = scope(tab.language.as_deref());
        let error = self
            .snippets
            .load(&scope)
            .err()
            .map(|e| format!("{e:#}"))
            .unwrap_or_default();
        let filter = cx.new(|cx| {
            let mut field = Editor::single_line(window, cx);
            field.set_placeholder_text("Nom, préfixe ou description", window, cx);
            field
        });
        let scroll = gpui::ScrollHandle::new();
        let subscription = cx.subscribe(&filter, |w, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited)
                && let Some(sheet) = &w.snippet_sheet
            {
                sheet.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        self.snippet_sheet = Some(Sheet {
            scope,
            filter,
            scroll,
            _subscription: subscription,
            target: tab.editor.clone(),
            pack: None,
            draft: None,
            error,
        });
        self.file_menu_open = false;
        self.menu_open = false;
        window.blur(cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
    }

    pub(super) fn close_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.snippet_sheet = None;
        self.focus(window, cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
    }

    pub(super) fn toggle_project_snippets(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.snippet_sheet.as_mut() else {
            return;
        };
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.editor == sheet.target)
        else {
            return;
        };
        let Some(key) = project_scope(&tab.path) else {
            return;
        };
        sheet.error.clear();
        let mut sources = self.snippets.0.borrow_mut();
        if sources.project.remove(key).is_none() {
            match parse(&tab.editor.read(cx).text(cx)) {
                Ok(list) => {
                    sources.project.insert(key.into(), list);
                }
                Err(e) => sheet.error = format!("{e:#}"),
            }
        }
        cx.notify();
    }

    pub(super) fn edit_snippets(
        &mut self,
        global: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sheet) = self.snippet_sheet.as_mut() else {
            return;
        };
        let key = if global {
            GLOBAL.to_owned()
        } else {
            sheet.scope.clone()
        };
        let base = match read(&key) {
            Ok(base) => base,
            Err(e) => {
                sheet.error = e.to_string();
                cx.notify();
                return;
            }
        };
        let text = base.as_deref().unwrap_or(
            "{\n  // \"Exemple\": { \"prefix\": \"ex\", \"body\": \"Bonjour, $1 !$0\" }\n}\n",
        );
        let language = languages::load("snippets.json", cx).ok().flatten();
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(text, cx);
            if let Some(language) = language {
                buffer.set_language_async(Some(language), cx);
            }
            buffer
        });
        let editor = cx.new(|cx| Editor::for_buffer(buffer, None, window, cx));
        window.focus(&editor.focus_handle(cx), cx);
        window.request_virtual_keyboard();
        sheet.draft = Some(Draft {
            editor,
            scope: key,
            base,
        });
        sheet.error.clear();
        cx.notify();
    }

    pub(super) fn finish_snippets(
        &mut self,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sheet) = self.snippet_sheet.as_mut() else {
            return;
        };
        let Some(draft) = &sheet.draft else { return };
        if save {
            let commit = || -> Result<()> {
                let text = draft.editor.read(cx).text(cx);
                let items = parse(&text)?;
                let dir = directory();
                fs::create_dir_all(&dir)?;
                ensure!(
                    read(&draft.scope)? == draft.base,
                    "Le fichier a changé depuis son ouverture"
                );
                storage::atomic(&dir.join(format!("{}.json", draft.scope)), text.as_bytes())?;
                self.snippets
                    .0
                    .borrow_mut()
                    .personal
                    .insert(draft.scope.clone(), items);
                Ok(())
            };
            if let Err(e) = commit() {
                sheet.error = format!("{e:#}");
                cx.notify();
                return;
            }
        }
        sheet.draft = None;
        sheet.error.clear();
        window.blur(cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
    }

    pub(super) fn expand_snippet(
        &mut self,
        item: &Snippet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sheet) = self.snippet_sheet.as_ref() else {
            return;
        };
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|t| t.editor == sheet.target && !t.editor.read(cx).read_only(cx))
        else {
            return;
        };
        let editor = tab.editor.clone();
        self.compact_panel = false;
        self.close_snippets(window, cx);
        editor.update(cx, |e, cx| {
            e.insert_snippet_at_selections(
                &editor::actions::InsertSnippet {
                    snippet: Some(item.body.clone()),
                    ..Default::default()
                },
                window,
                cx,
            );
        });
        window.request_virtual_keyboard();
        cx.notify();
    }
}
