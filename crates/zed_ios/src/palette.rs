use super::view::PanelAction;
use super::*;
use std::collections::BTreeMap;

// Availability is a property of the painted editor, not the filter field.
// Keep the default action instances GPUI constructed for that dispatch path.
#[derive(Default)]
pub(super) struct Palette {
    pub(super) selector: Option<document_selectors::Selector>,
    owner: Option<gpui::EntityId>,
    actions: BTreeMap<&'static str, Box<dyn gpui::Action>>,
    pub(super) expanded: Option<&'static str>,
    pub(super) selected: Option<PanelAction>,
}

impl Workspace {
    // Use the filter entity ID as the UIKit target. Never deliver a queued
    // confirmation to a newly opened filter, or intercept IME composition.
    pub(super) fn palette_target(&self, window: &mut Window, cx: &mut App) -> u64 {
        if self.accepts_editor_commands(window, cx)
            && let Some(tab) = self.tabs.get(self.active)
            && (tab.editor.read(cx).context_menu_visible()
                || tab.editor.read(cx).signature_help_popover().is_some()
                || vim::ios_mode(tab.editor.read(cx), cx).is_some())
            && tab
                .editor
                .update(cx, |e, cx| e.marked_text_range(window, cx))
                .is_none()
        {
            return tab.editor.entity_id().as_u64();
        }
        if matches!(
            self.form,
            Some(Form::ActionFilter | Form::Recents | Form::SwitchTabs | Form::QuickOpen | Form::Symbols)
        ) && self.input.focus_handle(cx).is_focused(window)
            && !self.menu_open
            && !self.file_menu_open
            && self
                .input
                .update(cx, |input, cx| input.marked_text_range(window, cx))
                .is_none()
        {
            self.input.entity_id().as_u64()
        } else {
            0
        }
    }

    pub(super) fn highlighted(
        &self,
        rows: &[(&str, PanelAction)],
        cx: &App,
    ) -> Option<PanelAction> {
        if !matches!(self.form, Some(Form::ActionFilter)) {
            return None;
        }
        self.palette
            .selected
            .filter(|item| rows.iter().any(|(_, a)| a == item))
            .or_else(|| {
                if self.input.read(cx).text(cx).trim().is_empty() {
                    return None;
                }
                rows.iter()
                    .map(|(_, a)| *a)
                    .find(|a| *a != PanelAction::Heading)
            })
    }

    pub(super) fn palette_key(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_none() {
            if let Some(tab) = self.tabs.get(self.active)
                && tab.editor.read(cx).context_menu_visible()
            {
                tab.editor.update(cx, |editor, cx| match command {
                    Command::Previous => {
                        editor.context_menu_prev(&editor::actions::ContextMenuPrevious, window, cx)
                    }
                    Command::Next => {
                        editor.context_menu_next(&editor::actions::ContextMenuNext, window, cx)
                    }
                    Command::Confirm if editor.has_visible_code_actions_menu() => {
                        if let Some(task) =
                            editor.confirm_code_action(&Default::default(), window, cx)
                        {
                            task.detach_and_log_err(cx);
                        }
                    }
                    Command::Confirm => {
                        if let Some(task) =
                            editor.confirm_completion(&Default::default(), window, cx)
                        {
                            task.detach_and_log_err(cx);
                        }
                    }
                    Command::Dismiss => {
                        editor.dismiss_menus_and_popups(true, window, cx);
                    }
                    _ => {}
                });
            } else if let Some(tab) = self.tabs.get(self.active)
                && tab.editor.read(cx).signature_help_popover().is_some()
            {
                tab.editor.update(cx, |e, cx| match command {
                    Command::Previous => {
                        e.signature_help_prev(&editor::actions::SignatureHelpPrevious, window, cx)
                    }
                    Command::Next => {
                        e.signature_help_next(&editor::actions::SignatureHelpNext, window, cx)
                    }
                    Command::Dismiss => e.cancel(&editor::actions::Cancel, window, cx),
                    _ => {}
                });
            } else if command == Command::Dismiss {
                self.modal_key("escape", window, cx);
            }
            return;
        }
        if matches!(self.form, Some(Form::Symbols)) {
            self.symbol_key(command, window, cx);
            return;
        }
        if matches!(self.form, Some(Form::Recents)) {
            self.recent_key(command, window, cx);
            return;
        }
        if matches!(self.form, Some(Form::SwitchTabs)) {
            return self.tab_key(command, window, cx);
        }
        if matches!(self.form, Some(Form::QuickOpen)) {
            self.finder_key(command, window, cx);
            return;
        }
        if command == Command::Dismiss {
            self.compact_panel = false;
            self.dismiss(window, cx);
            return;
        }
        let rows = self.action_rows(cx);
        let selected = self.highlighted(&rows, cx);
        if command == Command::Confirm {
            if let Some(action) = selected {
                self.command(action, window, cx);
            }
            return;
        }
        let options: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, (_, a))| *a != PanelAction::Heading)
            .collect();
        if options.is_empty() {
            return;
        }
        let current = options.iter().position(|(_, (_, a))| Some(*a) == selected);
        let index = if command == Command::Previous {
            current
                .unwrap_or(0)
                .checked_sub(1)
                .unwrap_or(options.len() - 1)
        } else {
            current.map_or(0, |i| (i + 1) % options.len())
        };
        let (row, (_, action)) = options[index];
        self.palette.selected = Some(*action);
        self.action_scroll.scroll_to_item(row);
        cx.notify();
    }

    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() || self.form.is_some() {
            return;
        }
        self.capture_palette(window, cx);
        self.present(Form::ActionFilter, window, cx);
    }

    pub(super) fn prepare_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accepts_editor_commands(window, cx)
            && self.palette.owner != Some(self.tabs[self.active].editor.entity_id())
        {
            cx.on_next_frame(window, |workspace, window, cx| {
                workspace.capture_palette(window, cx);
            });
        }
    }

    pub(super) fn capture_palette(&mut self, window: &Window, cx: &App) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let focus = tab.editor.focus_handle(cx);
        if !focus.is_focused(window) || !focus.is_rendered(window) {
            return;
        }
        let actions = window
            .available_actions(cx)
            .into_iter()
            .filter_map(|action| {
                let name = action.name().strip_prefix("editor::")?;
                Some((name, action))
            })
            .collect();
        self.palette.actions = actions;
        self.palette.owner = Some(tab.editor.entity_id());
    }

    pub(super) fn palette_actions(&self) -> Option<&BTreeMap<&'static str, Box<dyn gpui::Action>>> {
        let tab = self.tabs.get(self.active)?;
        (self.palette.owner == Some(tab.editor.entity_id())).then_some(&self.palette.actions)
    }
}

pub(super) fn needs_write(name: &str) -> bool {
    name.starts_with("Convert")
        || name.starts_with("Delete")
        || name.starts_with("Insert")
        || name.starts_with("Duplicate")
        || name.starts_with("Sort")
        || name.starts_with("Unique")
        || name.starts_with("Rotate")
        || name.starts_with("Newline")
        || matches!(
            name,
            "Cut"
                | "CutToEndOfLine"
                | "Paste"
                | "Indent"
                | "Outdent"
                | "AutoIndent"
                | "Transpose"
                | "ToggleComments"
                | "ToggleBlockComments"
                | "Rewrap"
                | "AlignSelections"
                | "MoveLineUp"
                | "MoveLineDown"
                | "ReverseLines"
                | "ShuffleLines"
                | "JoinLines"
        )
}

// Map GPUI identifiers to localized touch groups. Only local editor operations
// belong here. Handlers that require a project backend must be wired separately.
type Group = (&'static str, &'static [(&'static str, &'static str)]);
pub(super) const GROUPS: &[Group] = &[
    (
        "Curseurs et sélections",
        &[
            ("Ajouter un curseur au-dessus", "AddSelectionAbove"),
            ("Ajouter un curseur au-dessous", "AddSelectionBelow"),
            ("Ajouter l’occurrence précédente", "SelectPrevious"),
            ("Sélectionner toutes les occurrences", "SelectAllMatches"),
            ("Un curseur par ligne", "SplitSelectionIntoLines"),
            ("Inverser les extrémités de sélection", "SwapSelectionEnds"),
            ("Annuler la sélection", "UndoSelection"),
            ("Rétablir la sélection", "RedoSelection"),
            ("Sélectionner le symbole parent", "SelectEnclosingSymbol"),
            ("Nœud syntaxique suivant", "SelectNextSyntaxNode"),
            ("Nœud syntaxique précédent", "SelectPreviousSyntaxNode"),
            (
                "Sélectionner entre les délimiteurs",
                "SelectInsideDelimiters",
            ),
            (
                "Sélectionner avec les délimiteurs",
                "SelectAroundDelimiters",
            ),
        ],
    ),
    (
        "Opérations sur les lignes",
        &[
            ("Joindre les lignes", "JoinLines"),
            ("Dupliquer la ligne au-dessus", "DuplicateLineUp"),
            ("Dupliquer la sélection", "DuplicateSelection"),
            ("Insérer une ligne au-dessus", "NewlineAbove"),
            ("Insérer une ligne au-dessous", "NewlineBelow"),
            ("Trier les lignes", "SortLinesCaseSensitive"),
            (
                "Trier les lignes sans tenir compte de la casse",
                "SortLinesCaseInsensitive",
            ),
            ("Trier par longueur", "SortLinesByLength"),
            ("Retirer les lignes en double", "UniqueLinesCaseSensitive"),
            (
                "Retirer les doublons sans tenir compte de la casse",
                "UniqueLinesCaseInsensitive",
            ),
            ("Inverser les lignes", "ReverseLines"),
            ("Mélanger les lignes", "ShuffleLines"),
            ("Aligner les sélections", "AlignSelections"),
            (
                "Permuter les sélections vers l’avant",
                "RotateSelectionsForward",
            ),
            (
                "Permuter les sélections vers l’arrière",
                "RotateSelectionsBackward",
            ),
        ],
    ),
    (
        "Casse et conversions",
        &[
            ("Passer en majuscules", "ConvertToUpperCase"),
            ("Passer en minuscules", "ConvertToLowerCase"),
            ("Inverser la casse", "ConvertToOppositeCase"),
            ("Majuscules de titre", "ConvertToTitleCase"),
            ("Majuscule de début de phrase", "ConvertToSentenceCase"),
            ("Convertir en camelCase", "ConvertToLowerCamelCase"),
            ("Convertir en PascalCase", "ConvertToUpperCamelCase"),
            ("Convertir en snake_case", "ConvertToSnakeCase"),
            ("Convertir en kebab-case", "ConvertToKebabCase"),
            ("Encoder en Base64", "ConvertToBase64"),
            ("Décoder le Base64", "ConvertFromBase64"),
            ("Appliquer ROT13", "ConvertToRot13"),
            ("Appliquer ROT47", "ConvertToRot47"),
        ],
    ),
    (
        "Texte et indentation",
        &[
            ("Indenter automatiquement", "AutoIndent"),
            (
                "Convertir les tabulations en espaces",
                "ConvertIndentationToSpaces",
            ),
            (
                "Convertir les espaces en tabulations",
                "ConvertIndentationToTabs",
            ),
            ("Commenter le bloc", "ToggleBlockComments"),
            ("Redistribuer le paragraphe", "Rewrap"),
            ("Intervertir les caractères", "Transpose"),
            ("Copier sans espaces périphériques", "CopyAndTrim"),
            ("Insérer un UUID v4", "InsertUuidV4"),
            ("Insérer un UUID v7", "InsertUuidV7"),
            ("Couper jusqu’à la fin de ligne", "CutToEndOfLine"),
            (
                "Supprimer jusqu’au début de ligne",
                "DeleteToBeginningOfLine",
            ),
            ("Supprimer jusqu’à la fin de ligne", "DeleteToEndOfLine"),
            ("Supprimer jusqu’à la fin du mot", "DeleteToNextWordEnd"),
            (
                "Supprimer jusqu’au début du mot",
                "DeleteToPreviousWordStart",
            ),
            (
                "Supprimer jusqu’à la fin du sous-mot",
                "DeleteToNextSubwordEnd",
            ),
            (
                "Supprimer jusqu’au début du sous-mot",
                "DeleteToPreviousSubwordStart",
            ),
        ],
    ),
    (
        "Navigation",
        &[
            ("Début du fichier", "MoveToBeginning"),
            ("Fin du fichier", "MoveToEnd"),
            ("Début de ligne", "MoveToBeginningOfLine"),
            ("Fin de ligne", "MoveToEndOfLine"),
            ("Début du mot précédent", "MoveToPreviousWordStart"),
            ("Fin du mot suivant", "MoveToNextWordEnd"),
            ("Début du sous-mot précédent", "MoveToPreviousSubwordStart"),
            ("Fin du sous-mot suivant", "MoveToNextSubwordEnd"),
            ("Début du paragraphe", "MoveToStartOfParagraph"),
            ("Fin du paragraphe", "MoveToEndOfParagraph"),
            ("Atteindre le délimiteur associé", "MoveToEnclosingBracket"),
            ("Début du nœud parent", "MoveToStartOfLargerSyntaxNode"),
            ("Fin du nœud parent", "MoveToEndOfLargerSyntaxNode"),
            ("Commentaire suivant", "MoveToNextCommentParagraph"),
            ("Commentaire précédent", "MoveToPreviousCommentParagraph"),
            ("Déplacer le curseur d’une page vers le bas", "MovePageDown"),
            ("Déplacer le curseur d’une page vers le haut", "MovePageUp"),
        ],
    ),
    (
        "Sélection par déplacement",
        &[
            (
                "Sélectionner jusqu’au début du fichier",
                "SelectToBeginning",
            ),
            ("Sélectionner jusqu’à la fin du fichier", "SelectToEnd"),
            (
                "Sélectionner jusqu’au début de ligne",
                "SelectToBeginningOfLine",
            ),
            ("Sélectionner jusqu’à la fin de ligne", "SelectToEndOfLine"),
            (
                "Sélectionner jusqu’au début du paragraphe",
                "SelectToStartOfParagraph",
            ),
            (
                "Sélectionner jusqu’à la fin du paragraphe",
                "SelectToEndOfParagraph",
            ),
            (
                "Sélectionner jusqu’au début du mot précédent",
                "SelectToPreviousWordStart",
            ),
            (
                "Sélectionner jusqu’à la fin du mot suivant",
                "SelectToNextWordEnd",
            ),
            (
                "Sélectionner jusqu’au début du sous-mot précédent",
                "SelectToPreviousSubwordStart",
            ),
            (
                "Sélectionner jusqu’à la fin du sous-mot suivant",
                "SelectToNextSubwordEnd",
            ),
            (
                "Sélectionner jusqu’au début du nœud parent",
                "SelectToStartOfLargerSyntaxNode",
            ),
            (
                "Sélectionner jusqu’à la fin du nœud parent",
                "SelectToEndOfLargerSyntaxNode",
            ),
            ("Étendre d’une page vers le bas", "SelectPageDown"),
            ("Étendre d’une page vers le haut", "SelectPageUp"),
            ("Étendre à gauche", "SelectLeft"),
            ("Étendre à droite", "SelectRight"),
            ("Étendre vers le haut", "SelectUp"),
            ("Étendre vers le bas", "SelectDown"),
        ],
    ),
    (
        "Pliage et défilement",
        &[
            ("Replier le bloc", "Fold"),
            ("Déplier les lignes", "UnfoldLines"),
            ("Replier récursivement", "FoldRecursive"),
            ("Déplier récursivement", "UnfoldRecursive"),
            ("Replier les sélections", "FoldSelectedRanges"),
            ("Centrer sur le curseur", "ScrollCursorCenter"),
            ("Placer le curseur en haut", "ScrollCursorTop"),
            ("Placer le curseur en bas", "ScrollCursorBottom"),
            ("Descendre d’une demi-page", "HalfPageDown"),
            ("Remonter d’une demi-page", "HalfPageUp"),
            ("Descendre d’une page", "PageDown"),
            ("Remonter d’une page", "PageUp"),
            (
                "Afficher ou masquer les numéros de ligne",
                "ToggleLineNumbers",
            ),
            ("Numérotation relative", "ToggleRelativeLineNumbers"),
            ("Guides d’indentation", "ToggleIndentGuides"),
        ],
    ),
];
