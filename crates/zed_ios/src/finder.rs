use super::*;
use editor::{MultiBufferOffset, SelectionEffects, ToOffset};
use fuzzy_nucleo::{MaxResults, PathMatchCandidate, PathMatchOptions};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use util::{
    paths::{PathStyle, PathWithPosition},
    rel_path::RelPath,
};

use tab_session::{LoadedTab, read_batch};
use workspace::SplitDirection;
pub(super) use workspace::ToggleFileFinder;

actions!(file_finder, [SelectPrevious, OpenWithoutDismiss]);

#[derive(Clone, Copy)]
pub(super) enum Destination {
    Stay,
    Open,
    Split(SplitDirection),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Position {
    Cursor(u32, u32),
    Lines(u32, u32),
    Forward(u32),
    Backward(u32),
}

impl Position {
    pub fn parse_line(input: &str) -> Result<Self> {
        let input = input.trim();
        let direction = input
            .chars()
            .take_while(|c| matches!(c, '+' | '-' | 'F' | 'f' | 'B' | 'b'))
            .last();
        let mut parts = input
            .trim_start_matches(['+', '-', 'F', 'f', 'B', 'b'])
            .split(':')
            .map(str::trim);
        let row = parts
            .next()
            .context("Ligne absente")?
            .parse::<u32>()
            .context("Ligne invalide")?;
        if let Some(direction) = direction {
            return Ok(if matches!(direction, '+' | 'f' | 'F') {
                Self::Forward(row)
            } else {
                Self::Backward(row)
            });
        }
        let column = parts
            .next()
            .filter(|s| !s.is_empty())
            .map(str::parse::<u32>)
            .transpose()
            .context("Colonne invalide")?
            .unwrap_or(1);
        ensure!(parts.next().is_none(), "Saisissez ligne ou ligne:colonne");
        Ok(Self::Cursor(row, column))
    }
}

fn parse_query(value: &str) -> (String, Option<Position>) {
    let raw = value.trim().trim_end_matches(':');
    if let Some((path, lines)) = raw.rsplit_once(':')
        && !path.is_empty()
        && let Some((start, end)) = lines.split_once('-')
        && let Ok(first) = start.parse::<u32>()
        && first > 0
    {
        let target = match end.parse::<u32>() {
            Ok(last) if last >= first => Position::Lines(first, last),
            _ => Position::Cursor(first, 1),
        };
        return (path.to_owned(), Some(target));
    }
    let parsed = PathWithPosition::parse_str(raw);
    (
        parsed
            .path
            .to_string_lossy()
            .trim_end_matches(':')
            .to_owned(),
        parsed
            .row
            .map(|row| Position::Cursor(row, parsed.column.unwrap_or(1))),
    )
}

#[derive(Default)]
pub(super) struct Finder {
    history: VecDeque<String>,
    previous: Option<(bool, bool)>,
    paths: Arc<Vec<String>>,
    scanning: Option<Arc<AtomicBool>>,
    scoring: Option<Arc<AtomicBool>>,
    pub rows: Vec<String>,
    pub selected: usize,
    pub message: String,
    pub ignored: bool,
    pub separate: bool,
    pub revision: usize,
    pub multi: bool,
    pub marked: Vec<String>,
    pub menu: bool,
    pub opening: Option<gpui::Task<()>>,
    pub failure: String,
    modifiers: Option<gpui::Modifiers>,
    moved: bool,
    input: String,
    position: Option<Position>,
}

impl Finder {
    pub(super) fn rename_entry(&mut self, change: &entry_rename::Change<'_>) {
        self.history.retain(|p| !change.occupied(p));
        for p in &mut self.history {
            change.rebase(p);
        }
    }
    #[cfg(target_env = "sim")]
    pub fn ready_for(&self, query: &str) -> bool {
        self.input == query
    }
    pub fn remember(&mut self, path: &str) {
        self.history.retain(|p| p != path);
        self.history.push_front(path.to_owned());
        self.history.truncate(50);
    }
    pub fn recent(&self, path: &str) -> bool {
        self.history.iter().any(|p| p == path)
    }
    pub fn pending(&self) -> bool {
        self.scanning.is_some() || self.scoring.is_some()
    }
    fn include_marked(&mut self) {
        if self.marked.is_empty() {
            return;
        }
        self.rows.retain(|p| !self.marked.contains(p));
        self.rows.splice(..0, self.marked.iter().cloned());
    }

    pub fn close(&mut self) -> Option<(bool, bool)> {
        self.multi = false;
        self.marked.clear();
        self.menu = false;
        self.opening = None;
        self.failure.clear();
        self.modifiers = None;
        self.moved = false;
        for token in [self.scanning.take(), self.scoring.take()]
            .into_iter()
            .flatten()
        {
            token.store(true, Ordering::Relaxed);
        }
        self.paths = Default::default();
        self.rows.clear();
        self.input.clear();
        self.previous.take()
    }
}
impl Drop for Finder {
    fn drop(&mut self) {
        self.close();
    }
}

fn rank(paths: &[String], query: &str, cancelled: &AtomicBool) -> Vec<String> {
    let candidates = paths
        .iter()
        .filter_map(|s| RelPath::from_unix_str(s).ok())
        .map(|path| PathMatchCandidate::new(path, false, None))
        .collect();
    fuzzy_nucleo::match_fixed_path_set(
        candidates,
        0,
        None,
        query,
        PathMatchOptions {
            max_results: MaxResults::limit::<100>(),
            cancel_flag: Some(cancelled),
            ..Default::default()
        },
        PathStyle::Unix,
    )
    .into_iter()
    .map(|m| m.path.as_unix_str().to_owned())
    .collect()
}

impl Workspace {
    pub(super) fn open_finder(
        &mut self,
        options: &ToggleFileFinder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.form, Some(Form::QuickOpen)) {
            self.cycle_finder(Command::Next, window, cx);
            return;
        }
        if self.project.is_none() || self.form.is_some() || self.busy {
            return;
        }
        self.finder.modifiers = window.modifiers().modified().then_some(window.modifiers());
        self.finder.previous = Some((self.sidebar, self.compact_panel));
        self.finder.separate = options.separate_history;
        self.finder.ignored = options.include_ignored.unwrap_or(false);
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::QuickOpen, window, cx);
        self.scan_paths(cx);
    }

    pub(super) fn scan_paths(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        if !matches!(self.form, Some(Form::QuickOpen)) {
            return;
        }
        if let Some(old) = self.finder.scanning.take() {
            old.store(true, Ordering::Relaxed);
        }
        self.finder.paths = Default::default();
        self.finder.message.clear();
        self.filter_paths(cx);
        if matches!(project, Project::Server(_))
            && let Err(error) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
        {
            self.finder.message = error.to_string();
            cx.notify();
            return;
        }
        let settings = matches!(project, Project::Server(_)).then(|| self.settings.snapshot());
        let cancelled = Arc::new(AtomicBool::new(false));
        self.finder.scanning = Some(cancelled.clone());
        let plan = crate::project_search::Plan::file_names(self.finder.ignored, cancelled.clone());
        let job = cx.background_spawn(async move {
            let pin = match (&project, settings) {
                (Project::Server(remote), Some(settings)) => storage::pin(remote, &settings),
                _ => None,
            };
            let Reply::Matches(mut result) =
                storage::perform(&project, "", &Operation::Search(Arc::new(plan)), pin)?
            else {
                anyhow::bail!("Connexion non vérifiée");
            };
            result.paths.sort_unstable();
            result.paths.dedup();
            anyhow::Ok(result)
        });
        cx.spawn(async move |view, cx| {
            let answer = job.await;
            if let Err(error) = view.update(cx, |workspace, cx| {
                let finder = &mut workspace.finder;
                if !finder
                    .scanning
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancelled))
                {
                    return;
                }
                finder.scanning = None;
                match answer {
                    Ok(report) => {
                        if report.truncated || report.skipped > 0 {
                            finder.message =
                                "Liste partielle · Certains dossiers n’ont pas été lus".into();
                        }
                        finder.paths = Arc::new(report.paths);
                    }
                    Err(error) => finder.message = error.to_string(),
                }
                workspace.filter_paths(cx);
            }) {
                eprintln!("File finder: {error}");
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn filter_paths(&mut self, cx: &mut Context<Self>) {
        let finder = &mut self.finder;
        if let Some(old) = finder.scoring.take() {
            old.store(true, Ordering::Relaxed);
        }
        finder.opening = None;
        finder.moved = false;
        finder.failure.clear();
        finder.menu = false;
        finder.revision = finder.revision.wrapping_add(1);
        finder.selected = 0;
        finder.input = self.input.read(cx).text(cx);
        let (query, position) = parse_query(&finder.input);
        finder.position = position;
        finder.rows.clear();
        self.action_scroll.scroll_to_item(0);
        cx.notify();
        if finder.input.len() > 1024 || finder.scanning.is_some() || finder.paths.is_empty() {
            if finder.scanning.is_none() {
                finder.include_marked();
            }
            return;
        }
        let current = self.tabs.get(self.active).map(|tab| tab.path.clone());
        if query.is_empty() {
            for path in finder.history.iter().chain(finder.paths.iter()) {
                if finder.paths.binary_search(path).is_ok()
                    && !finder.rows.contains(path)
                    && current.as_ref() != Some(path)
                {
                    finder.rows.push(path.clone());
                }
                if finder.rows.len() >= 99 {
                    break;
                }
            }
            if let Some(path) = current
                && finder.paths.binary_search(&path).is_ok()
            {
                if position.is_some() {
                    finder.rows.insert(0, path);
                } else {
                    finder.rows.push(path);
                }
            }
            finder.include_marked();
            return;
        }
        let paths = finder.paths.clone();
        let token = Arc::new(AtomicBool::new(false));
        finder.scoring = Some(token.clone());
        let flag = token.clone();
        let job = cx.background_spawn(async move { rank(&paths, &query, &flag) });
        cx.spawn(async move |view, cx| {
            let mut rows = job.await;
            if let Err(error) = view.update(cx, |workspace, cx| {
                let finder = &mut workspace.finder;
                if !finder
                    .scoring
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                finder.scoring = None;
                if finder.separate {
                    rows.sort_by_key(|path| !finder.recent(path));
                }
                finder.rows = rows;
                finder.include_marked();
                cx.notify();
            }) {
                eprintln!("File finder: {error}");
            }
        })
        .detach();
    }

    pub(super) fn finder_key(&mut self, key: Command, window: &mut Window, cx: &mut Context<Self>) {
        if key == Command::Dismiss {
            if self.finder.menu {
                self.finder.menu = false;
                cx.notify();
                return;
            }
            self.dismiss(window, cx);
            return;
        }
        if key == Command::Confirm && !self.finder.marked.is_empty() {
            self.open_matches(Destination::Open, window, cx);
            return;
        }
        let finder = &mut self.finder;
        if finder.rows.is_empty() || finder.input != self.input.read(cx).text(cx) {
            return;
        }
        let count = finder.rows.len();
        match key {
            Command::Previous => finder.selected = (finder.selected + count - 1) % count,
            Command::Next => finder.selected = (finder.selected + 1) % count,
            Command::Confirm => {
                finder.multi = false;
                let index = finder.selected;
                let revision = finder.revision;
                self.pick_path(revision, index, window, cx);
                return;
            }
            _ => return,
        }
        finder.moved = true;
        finder.menu = false;
        self.action_scroll.scroll_to_item(finder.selected);
        cx.notify();
    }

    pub(super) fn pick_path(
        &mut self,
        revision: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy
            || self.finder.opening.is_some()
            || !matches!(self.form, Some(Form::QuickOpen))
            || revision != self.finder.revision
            || self.finder.input != self.input.read(cx).text(cx)
        {
            return;
        }
        let Some(path) = self.finder.rows.get(index).cloned() else {
            return;
        };
        if self.finder.multi {
            self.mark_match(index, false, window, cx);
            return;
        }
        let position = self.finder.position;
        self.dismiss(window, cx);
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            if index == self.active && position.is_some() {
                self.record_location(cx);
            }
            self.activate(index, window, cx);
            if let Some(position) = position {
                self.jump(position, window, cx);
            }
        } else if let Some(project) = self.project.clone() {
            self.start(
                project,
                path,
                Operation::Read,
                position.map(Completion::Jump),
                window,
                cx,
            );
        }
    }

    pub(super) fn jump(&mut self, position: Position, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let snapshot = tab.buffer.read(cx).snapshot();
        tab.editor.update(cx, |editor, cx| {
            let offset = editor
                .selections
                .newest_anchor()
                .head()
                .to_offset(&editor.buffer().read(cx).read(cx));
            let row = snapshot.offset_to_point(offset.0).row;
            let (start, end) = if let Position::Lines(first, last) = position {
                let max = snapshot.max_point();
                (
                    language::Point::new(first.saturating_sub(1), 0).min(max),
                    language::Point::new(last, 0).min(max),
                )
            } else {
                let (line, column) = match position {
                    Position::Forward(n) => (row.saturating_add(n), 0),
                    Position::Backward(n) => (row.saturating_sub(n), 0),
                    Position::Cursor(line, column) => {
                        (line.saturating_sub(1), column.saturating_sub(1))
                    }
                    Position::Lines(..) => return,
                };
                let point = snapshot.point_from_external_input(line, column);
                (point, point)
            };
            let range = MultiBufferOffset(snapshot.point_to_offset(start))
                ..MultiBufferOffset(snapshot.point_to_offset(end));
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                window,
                cx,
                |selections| selections.select_ranges([range]),
            );
        });
        cx.notify();
    }
}

impl Workspace {
    pub(super) fn native_finder(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            Command::FinderNext => self.finder_key(Command::Next, window, cx),
            Command::FinderPrevious => self.finder_key(Command::Previous, window, cx),
            Command::ReleaseFinder if self.finder.moved => {
                self.finder_key(Command::Confirm, window, cx)
            }
            Command::FinderStay => self.open_matches(Destination::Stay, window, cx),
            Command::FinderMenu => self.finder_menu(cx),
            Command::FinderMulti => self.finder_multi(cx),
            Command::FinderMark => self.mark_match(self.finder.selected, true, window, cx),
            Command::FinderIgnored => self.finder_ignored(cx),
            Command::FinderRight => {
                self.open_matches(Destination::Split(SplitDirection::Right), window, cx)
            }
            Command::FinderLeft => {
                self.open_matches(Destination::Split(SplitDirection::Left), window, cx)
            }
            Command::FinderUp => {
                self.open_matches(Destination::Split(SplitDirection::Up), window, cx)
            }
            Command::FinderDown => {
                self.open_matches(Destination::Split(SplitDirection::Down), window, cx)
            }
            _ => {}
        }
    }

    pub(super) fn finder_menu(&mut self, cx: &mut Context<Self>) {
        self.finder.menu = !self.finder.menu;
        self.finder.modifiers = None;
        cx.notify();
    }

    pub(super) fn finder_ignored(&mut self, cx: &mut Context<Self>) {
        self.finder.ignored = !self.finder.ignored;
        self.scan_paths(cx);
    }

    pub(super) fn cycle_finder(
        &mut self,
        direction: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finder.modifiers = window.modifiers().modified().then_some(window.modifiers());
        self.finder_key(direction, window, cx);
    }

    pub(super) fn finder_modifiers(
        &mut self,
        event: &gpui::ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(start) = self.finder.modifiers.take()
            && self.finder.moved
            && (!event.modified() || !start.is_subset_of(event))
            && matches!(self.form, Some(Form::QuickOpen))
            && self.palette_target(window, cx) != 0
        {
            self.finder_key(Command::Confirm, window, cx);
        }
    }

    pub(super) fn finder_multi(&mut self, cx: &mut Context<Self>) {
        let finder = &mut self.finder;
        finder.menu = false;
        finder.multi = !finder.multi;
        finder.modifiers = None;
        if !finder.multi {
            finder.marked.clear();
            self.filter_paths(cx);
        }
        cx.notify();
    }

    pub(super) fn mark_match(
        &mut self,
        index: usize,
        advance: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let finder = &mut self.finder;
        if finder.opening.is_some() || finder.input != self.input.read(cx).text(cx) {
            return;
        }
        let Some(path) = finder.rows.get(index) else {
            return;
        };
        finder.multi = true;
        finder.menu = false;
        finder.modifiers = None;
        finder.selected = index;
        if let Some(mark) = finder.marked.iter().position(|p| p == path) {
            finder.marked.remove(mark);
        } else {
            finder.marked.push(path.clone());
        }
        if advance {
            self.finder_key(Command::Next, window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_matches(
        &mut self,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let finder = &mut self.finder;
        if self.busy
            || !matches!(self.form, Some(Form::QuickOpen))
            || finder.pending()
            || finder.opening.is_some()
            || finder.input != self.input.read(cx).text(cx)
        {
            return;
        }
        let paths = if finder.marked.is_empty() || matches!(destination, Destination::Stay) {
            let Some(path) = finder.rows.get(finder.selected) else {
                return;
            };
            vec![path.clone()]
        } else {
            finder.marked.clone()
        };
        let pin = if let Project::Server(server) = &project {
            if let Err(error) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
            {
                finder.failure = error.to_string();
                cx.notify();
                return;
            }
            storage::pin(server, &self.settings)
        } else {
            None
        };
        let owner = self.tabs.get(self.active).map(|t| t.editor.entity_id());
        let field = self.input.entity_id();
        let position = finder.position;
        finder.failure.clear();
        finder.menu = false;
        finder.modifiers = None;
        finder.opening = Some(cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let mut skipped = Vec::new();
                for chunk in paths.chunks(MAX_RESTORED_TABS) {
                    let already_open = view.read_with(cx, |w, _| {
                        w.tabs
                            .iter()
                            .filter(|t| t.draft_title.is_none())
                            .map(|t| t.path.clone())
                            .collect()
                    })?;
                    let (source, key, files) = (project.clone(), pin.clone(), chunk.to_vec());
                    let loaded = cx
                        .background_spawn(
                            async move { read_batch(&source, key, files, already_open) },
                        )
                        .await?;
                    view.update_in(cx, |w, win, cx| -> Result<()> {
                        ensure!(
                            w.project.as_ref() == Some(&project)
                                && w.input.entity_id() == field
                                && matches!(w.form, Some(Form::QuickOpen)),
                            "Recherche fermée"
                        );
                        for (path, document) in loaded {
                            if view::picture::supported(&path) {
                                skipped.push(path);
                                continue;
                            }
                            if let Some(i) = w
                                .tabs
                                .iter()
                                .position(|t| t.path == path && t.draft_title.is_none())
                            {
                                if i == w.active && position.is_some() {
                                    w.record_location(cx);
                                }
                                w.activate(i, win, cx);
                            } else if let LoadedTab::New(text) = document {
                                w.open_file(path, text, win, cx);
                            } else {
                                skipped.push(path);
                                continue;
                            }
                            if let Some(target) = position {
                                w.jump(target, win, cx);
                            }
                        }
                        // Switching tabs normally closes the compact sidebar. Keep the same input
                        // and the same result ordering while the picker owns keyboard focus.
                        w.compact_panel = true;
                        w.sidebar = true;
                        cx.notify();
                        Ok(())
                    })??;
                }
                Ok::<_, anyhow::Error>(skipped)
            }
            .await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                if w.input.entity_id() != field || !matches!(w.form, Some(Form::QuickOpen)) {
                    return;
                }
                w.finder.opening = None;
                cx.notify();
                let skipped = match result {
                    Ok(skipped) => skipped,
                    Err(error) => {
                        w.finder.failure = format!("Lecture · {error:#}");
                        return;
                    }
                };
                if !skipped.is_empty() {
                    let first = skipped.first().map(String::as_str).unwrap_or_default();
                    w.finder.failure = if view::picture::supported(first) {
                        format!("Ouvrez l’image séparément · {first}")
                    } else if paths.len() == 1 {
                        format!("Lecture impossible · {first}")
                    } else {
                        format!(
                            "{} sur {} ouverts · Lecture impossible · {first}",
                            paths.len() - skipped.len(),
                            paths.len()
                        )
                    };
                    if !matches!(destination, Destination::Stay) {
                        w.finder.marked.retain(|p| skipped.contains(p));
                    }
                    return;
                }
                if matches!(destination, Destination::Stay) {
                    return;
                }
                w.dismiss(win, cx);
                w.compact_panel = false;
                if let Destination::Split(direction) = destination
                    && let Some(other) = owner
                {
                    w.sidebar = false;
                    w.preview.view = None;
                    w.preview.embedded = None;
                    w.split_entry(direction, other, win, cx);
                    if let Some(tab) = w.tabs.get(w.active) {
                        w.dismiss_after_open(tab.editor.entity_id(), win, cx);
                    }
                }
                w.focus(win, cx);
                cx.notify();
            }) {
                eprintln!("File finder closed · {error}");
            }
        }));
        cx.notify();
    }
}

pub(super) fn bind(cx: &mut App) {
    use workspace::pane;
    let context = Some("FileFinder || (FileFinder > Editor)");
    cx.bind_keys([
        KeyBinding::new("cmd-shift-p", SelectPrevious, context),
        KeyBinding::new(
            "cmd-shift-i",
            zed_actions::search::ToggleIncludeIgnored,
            context,
        ),
        KeyBinding::new("cmd-shift-s", picker::ToggleMultiSelect, context),
        KeyBinding::new("cmd-shift-a", picker::ToggleActionsMenu, context),
        KeyBinding::new("tab", picker::MultiSelectNext, context),
        KeyBinding::new("cmd-enter", OpenWithoutDismiss, context),
        KeyBinding::new("cmd-j", pane::SplitDown::default(), context),
        KeyBinding::new("cmd-k", pane::SplitUp::default(), context),
        KeyBinding::new("cmd-h", pane::SplitLeft::default(), context),
        KeyBinding::new("cmd-l", pane::SplitRight::default(), context),
    ]);
}
