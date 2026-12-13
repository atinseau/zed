//! UIKit delivers printable keys through UITextInput, including normal-mode
//! commands. Feed them through the desktop keymap without simulating a second
//! text insertion for unmatched keys.
use super::*;
use gpui::{KeyDownEvent, Keystroke, Modifiers, PlatformInput};

/// Compact label for the attached modal editor, including a pending operator.
pub fn ios_mode(editor: &Editor, cx: &App) -> Option<&'static str> {
    let vim = editor.addon::<VimAddon>()?.entity.read(cx);
    Some(if vim.active_operator().is_some() {
        "…"
    } else {
        match vim.mode {
            Mode::Normal | Mode::HelixNormal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Replace => "REPLACE",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::VisualBlock => "V-BLOCK",
            Mode::HelixSelect => "SELECT",
        }
    })
}

impl Vim {
    pub(super) fn dispatch_ios_command(
        &self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.expects_character_input() || self.mode == Mode::Replace {
            return false;
        }
        let mut chars = text.chars();
        let Some(ch) = chars.next() else {
            return true;
        };
        // Don't interpret a paste, a completion, or a dictation result as a macro.
        if chars.next().is_some() {
            return true;
        }
        let key = match ch {
            '\n' | '\r' => "enter".to_owned(),
            ' ' => "space".to_owned(),
            '\t' => "tab".to_owned(),
            '\u{1b}' => "escape".to_owned(),
            _ if ch.is_ascii_graphic() => ch.to_ascii_lowercase().to_string(),
            _ => return true,
        };
        let keystroke = Keystroke {
            key,
            key_char: None,
            modifiers: Modifiers {
                shift: ch.is_ascii_uppercase(),
                ..Default::default()
            },
        };
        let vim = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let Some(vim) = vim.upgrade() else { return };
            let Some(editor) = vim.read(cx).editor.upgrade() else {
                return;
            };
            if !editor.read(cx).is_focused(window)
                || editor
                    .read(cx)
                    .addon::<VimAddon>()
                    .is_none_or(|a| a.entity != vim)
            {
                return;
            }
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        });
        true
    }
}

/// Consume the prefix just as the workspace tab actions do on the desktop.
pub fn ios_tab_count(cx: &mut App) -> Option<usize> {
    take_prefix(cx)
}

fn take_prefix(cx: &mut App) -> Option<usize> {
    let count = Vim::take_count(cx);
    Vim::take_forced_motion(cx);
    count
}

/// The iOS workspace owns the search field and the asynchronous match list.
/// Vim retains ownership of modes, registers, counts and operator semantics.
#[derive(Clone, Debug, PartialEq)]
pub enum IosQuery {
    Prompt {
        regex: bool,
        case: bool,
    },
    Word {
        query: String,
        regex: bool,
        case: bool,
        whole_word: bool,
        move_cursor: bool,
    },
    Repeat,
    Pattern(String),
}

#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = vim, no_json, no_register)]
pub struct IosSearch {
    pub query: IosQuery,
    pub backwards: bool,
    pub count: usize,
    editor: gpui::EntityId,
}

impl Vim {
    pub(crate) fn ios_search(
        &mut self,
        backwards: bool,
        query: IosQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor() else { return };
        let count = take_prefix(cx).unwrap_or(1).max(1);
        window.dispatch_action(
            Box::new(IosSearch {
                editor: editor.entity_id(),
                query,
                backwards,
                count,
            }),
            cx,
        );
    }
}

pub struct IosSearchMotion {
    vim: Entity<Vim>,
    mode: Mode,
    operator: Option<Operator>,
    prior: Vec<Range<Anchor>>,
    revision: usize,
}

impl IosSearchMotion {
    pub fn begin(
        action: &IosSearch,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Self> {
        if action.editor != editor.entity_id() {
            return None;
        }
        let entity = editor.read(cx).addon::<VimAddon>()?.entity.clone();
        let revision = editor.read(cx).buffer().read(cx).read(cx).edit_count();
        Some(entity.update(cx, |vim, cx| {
            let operator = vim.active_operator();
            vim.clear_operator(window, cx);
            Self {
                vim: cx.entity(),
                mode: vim.mode,
                operator,
                prior: vim.editor_selections(window, cx),
                revision,
            }
        }))
    }

    pub fn current(&self, editor: &Entity<Editor>, cx: &App) -> bool {
        let e = editor.read(cx);
        let vim = self.vim.read(cx);
        e.addon::<VimAddon>().is_some_and(|a| a.entity == self.vim)
            && e.buffer().read(cx).read(cx).edit_count() == self.revision
            && vim.mode == self.mode
            && vim.active_operator().is_none()
            && e.selections
                .disjoint_anchors()
                .iter()
                .map(|s| s.tail()..s.head())
                .eq(self.prior.iter().cloned())
    }

    /// The caller checks focus and the selected match before this synchronous commit.
    pub fn finish(
        self,
        action: &IosSearch,
        query: String,
        hit: Range<Anchor>,
        window: &mut Window,
        cx: &mut App,
    ) {
        use workspace::searchable::Direction;
        self.vim.update(cx, |vim, cx| {
            if action.query != IosQuery::Repeat {
                vim.search.direction = if action.backwards {
                    Direction::Prev
                } else {
                    Direction::Next
                };
                Vim::globals(cx).registers.insert('/', query.into());
            }
            if let IosQuery::Word { move_cursor, .. } = action.query {
                if vim.mode.is_visual() {
                    vim.switch_mode(Mode::Normal, false, window, cx);
                }
                if !move_cursor {
                    return;
                }
            }
            if matches!(vim.mode, Mode::HelixNormal | Mode::HelixSelect) {
                let append = vim.mode == Mode::HelixSelect;
                vim.update_editor(cx, |_, editor, cx| {
                    editor.change_selections(
                        SelectionEffects::default().unfold(),
                        window,
                        cx,
                        |s| s.select_ranges(self.prior.into_iter().filter(|_| append).chain([hit])),
                    );
                });
                return;
            }
            if let Some(operator) = self.operator {
                vim.push_operator(operator, window, cx);
            }
            // Desktop moves the caret through BufferSearchBar before search_motion.
            // Here the preview never changes selections, so run the motion directly.
            vim.motion(
                Motion::ZedSearchResult {
                    prior_selections: self.prior,
                    new_selections: vec![hit.start..hit.start],
                },
                window,
                cx,
            );
        });
    }
}

pub fn ios_substituted(editor: &Entity<Editor>, query: String, window: &mut Window, cx: &mut App) {
    if let Some(addon) = editor.read(cx).addon::<VimAddon>().cloned() {
        addon.entity.update(cx, |v, cx| {
            if v.mode.is_visual() {
                v.switch_mode(Mode::Normal, false, window, cx);
            }
            v.search.direction = workspace::searchable::Direction::Next;
            Vim::globals(cx).registers.insert('/', query.into());
        });
    }
}
