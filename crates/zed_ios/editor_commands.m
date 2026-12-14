#import <UIKit/UIKit.h>
#include <stdbool.h>

// Keep these values in sync with Command in editor_commands.rs.
typedef NS_ENUM(uint8_t, ZedEditorCommand) {
    ZedSave = 1,
    ZedUndo = 2,
    ZedRedo = 3,
    ZedPalette = 4,
    ZedPrevious = 5,
    ZedNext = 6,
    ZedConfirm = 7,
    ZedDismiss = 8,
    ZedFindProject = 9,
    ZedQuickOpen = 10,
    ZedGoToLine = 11,
    ZedReplaceProject = 12,
    ZedBack = 13,
    ZedForward = 14,
    ZedOutline = 15,
    ZedProjectSymbols = 16,
    ZedDefinition = 17,
    ZedReferences = 18,
    ZedTypeDefinition = 19,
    ZedImplementation = 20,
    ZedRename = 21,
    ZedSaveAll = 22,
    ZedSaveAs = 23,
    ZedNextDiagnostic = 24,
    ZedPreviousDiagnostic = 25,
    ZedCompletions = 26,
    ZedWordCompletions = 27,
    ZedNextPlaceholder = 28,
    ZedPreviousPlaceholder = 29,
    ZedSignatureHelp = 30,
    ZedCodeActions = 31,
    ZedInlayHints = 32,
    ZedFormat = 33,
    ZedNextTab = 34,
    ZedPreviousTab = 35,
    ZedCloseTab = 36,
    ZedReleaseTabs = 37,
    ZedFinderNext = 38,
    ZedFinderPrevious = 39,
    ZedFinderStay = 40,
    ZedFinderMulti = 41,
    ZedFinderMark = 42,
    ZedFinderIgnored = 43,
    ZedFinderMenu = 44,
    ZedFinderLeft = 45,
    ZedFinderRight = 46,
    ZedFinderUp = 47,
    ZedFinderDown = 48,
    ZedReleaseFinder = 49,
};

@class ZedEditorController;

@interface ZedUndoManager : NSUndoManager
@property(nonatomic, weak) ZedEditorController *owner;
@property(nonatomic) uint64_t editorID;
@property(nonatomic) BOOL undoAvailable;
@property(nonatomic) BOOL redoAvailable;
@end

typedef void (^ZedPerformCommand)(ZedEditorCommand, uint64_t);

@interface ZedEditorController : UIViewController
@property(nonatomic, copy) ZedPerformCommand performCommand;
@property(nonatomic, strong) UIPinchGestureRecognizer *imagePinch;
@property(nonatomic, copy) void (^zoomImage)(double, double, double);
@property(nonatomic, copy) NSArray<UIKeyCommand *> *editorCommands;
@property(nonatomic, strong) ZedUndoManager *editorHistory;
@property(nonatomic, copy) NSArray<UIKeyCommand *> *paletteCommands;
@property(nonatomic) uint64_t paletteID;
@property(nonatomic) uint8_t navigationMask;
@property(nonatomic, copy) NSArray<UIKeyCommand *> *snippetCommands;
@property(nonatomic) BOOL inSnippet;
@property(nonatomic, copy) NSArray<UIKeyCommand *> *tabCommands;
@property(nonatomic) uint64_t tabTarget;
@property(nonatomic) uint64_t heldTabTarget;
@property(nonatomic) BOOL switching;
@property(nonatomic, copy) NSArray<UIKeyCommand *> *finderCommands;
@property(nonatomic) uint64_t finderTarget;
@property(nonatomic) uint64_t heldFinderTarget;
@end

@implementation ZedEditorController

- (UIViewController *)childViewControllerForStatusBarStyle {
    return self.childViewControllers.firstObject;
}

- (BOOL)zedActive {
    return self.viewIfLoaded.window.isKeyWindow &&
           !self.presentedViewController && !self.childViewControllers.firstObject.presentedViewController;
}

- (void)zedPinch:(UIPinchGestureRecognizer *)pinch {
    if (pinch.state != UIGestureRecognizerStateChanged || !self.zoomImage || ![self zedActive]) return;
    CGPoint p = [pinch locationInView:pinch.view];
    double scale = pinch.scale;
    pinch.scale = 1;
    self.zoomImage(scale, p.x, p.y);
}

- (BOOL)zedCanEdit {
    return self.editorHistory && [self zedActive];
}

- (BOOL)zedCanNavigate {
    return self.paletteID && [self zedActive];
}

- (void)updateTabs:(uint64_t)target switching:(BOOL)switching {
    if (!target || (!switching && _switching)) _heldTabTarget = 0;
    for (UIKeyCommand *key in self.tabCommands) {
        BOOL onlyInPicker = key.action == @selector(zedCloseTab:);
        BOOL before = _tabTarget && (!onlyInPicker || _switching);
        BOOL after = target && (!onlyInPicker || switching);
        if (after && !before) [self addKeyCommand:key];
        if (!after && before) [self removeKeyCommand:key];
    }
    _tabTarget = target;
    _switching = switching;
}

- (void)zedSwitchTab:(UIKeyCommand *)sender {
    if (![self zedActive] || !self.tabTarget) return;
    self.heldTabTarget = self.tabTarget;
    self.performCommand(sender.modifierFlags & UIKeyModifierShift ? ZedPreviousTab : ZedNextTab, self.tabTarget);
}

- (void)zedCloseTab:(UIKeyCommand *)sender {
    if (self.switching && self.tabTarget && [self zedActive]) self.performCommand(ZedCloseTab, self.tabTarget);
}

- (void)zedFinishSwitch {
    uint64_t target = self.heldTabTarget;
    self.heldTabTarget = 0;
    if (target && [self zedActive]) self.performCommand(ZedReleaseTabs, target);
}

- (void)setFinderTarget:(uint64_t)target {
    if (target == _finderTarget) return;
    _heldFinderTarget = 0;
    if (!target || !_finderTarget) {
        for (UIKeyCommand *key in self.finderCommands) {
            if (target) [self addKeyCommand:key];
            else [self removeKeyCommand:key];
        }
    }
    _finderTarget = target;
}

- (void)zedFinder:(UIKeyCommand *)sender {
    if (!self.finderTarget || ![self zedCanNavigate]) return;
    for (NSUInteger i = 0; i < self.finderCommands.count; i++) {
        UIKeyCommand *key = self.finderCommands[i];
        if (![key.input isEqualToString:sender.input] || key.modifierFlags != sender.modifierFlags) continue;
        ZedEditorCommand command = (ZedEditorCommand)(ZedFinderNext + i);
        self.heldFinderTarget = (command == ZedFinderNext || command == ZedFinderPrevious) ? self.finderTarget : 0;
        self.performCommand(command, self.finderTarget);
        return;
    }
}

- (void)zedFinishFinder {
    uint64_t target = self.heldFinderTarget;
    self.heldFinderTarget = 0;
    if (target && target == self.finderTarget && [self zedCanNavigate]) self.performCommand(ZedReleaseFinder, target);
}

- (void)pressesEnded:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
    for (UIPress *press in presses) {
        UIKeyboardHIDUsage code = press.key.keyCode;
        if (code == UIKeyboardHIDUsageKeyboardLeftControl || code == UIKeyboardHIDUsageKeyboardRightControl)
            [self zedFinishSwitch];
        if (code == UIKeyboardHIDUsageKeyboardLeftGUI || code == UIKeyboardHIDUsageKeyboardRightGUI)
            [self zedFinishFinder];
    }
    [super pressesEnded:presses withEvent:event];
}

- (void)pressesCancelled:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
    self.heldTabTarget = 0;
    self.heldFinderTarget = 0;
    [super pressesCancelled:presses withEvent:event];
}

- (void)setInSnippet:(BOOL)value {
    if (_inSnippet == value) return;
    _inSnippet = value;
    for (UIKeyCommand *key in self.snippetCommands) {
        if (value) [self addKeyCommand:key];
        else [self removeKeyCommand:key];
    }
}

- (void)zedPlaceholder:(UIKeyCommand *)sender {
    if (!self.inSnippet || ![self zedCanEdit]) return;
    self.performCommand((sender.modifierFlags & UIKeyModifierShift) ? ZedPreviousPlaceholder : ZedNextPlaceholder, self.editorHistory.editorID);
}

- (void)updateNavigation:(uint64_t)value signatures:(uint8_t)count {
    _paletteID = value;
    // A signature never captures Return. A single signature only needs Escape.
    uint8_t mask = !value ? 0 : count > 1 ? 0b1011 : count ? 0b1000 : 0b1111;
    if (mask == _navigationMask) return;
    for (NSUInteger i = 0; i < self.paletteCommands.count; ++i) {
        uint8_t bit = 1u << i;
        if (!((mask ^ _navigationMask) & bit)) continue;
        UIKeyCommand *key = self.paletteCommands[i];
        if (mask & bit) [self addKeyCommand:key];
        else [self removeKeyCommand:key];
    }
    _navigationMask = mask;
}

- (void)zedSelectResult:(UIKeyCommand *)sender {
    if (![self zedCanNavigate]) return;
    for (NSUInteger index = 0; index < self.paletteCommands.count; index++) {
        UIKeyCommand *key = self.paletteCommands[index];
        if ((_navigationMask & (1u << index)) && [key.input isEqualToString:sender.input] && key.modifierFlags == sender.modifierFlags) {
            self.performCommand((ZedEditorCommand)(ZedPrevious + index), self.paletteID);
            break;
        }
    }
}

// UIKit can route the standard shortcuts through the text responder's
// undo manager even when the container has priority key commands.
- (NSUndoManager *)undoManager {
    return [self zedCanEdit] ? self.editorHistory : [super undoManager];
}

- (BOOL)canPerformAction:(SEL)action withSender:(id)sender {
    if (action == @selector(zedSave:) || action == @selector(zedUndo:) || action == @selector(zedRedo:) ||
        action == @selector(zedPalette:) || action == @selector(zedFindProject:) ||
        action == @selector(zedQuickOpen:) || action == @selector(zedGoToLine:) || action == @selector(zedReplaceProject:) ||
        action == @selector(zedSaveAll:) || action == @selector(zedSaveAs:) ||
        action == @selector(zedNextDiagnostic:) ||
        action == @selector(zedPreviousDiagnostic:) ||
        action == @selector(zedCompletions:) || action == @selector(zedWordCompletions:) ||
        action == @selector(zedFormat:) || action == @selector(zedInlayHints:) || action == @selector(zedCodeActions:) || action == @selector(zedSignatureHelp:) || action == @selector(zedRename:) ||
        action == @selector(zedDefinition:) ||
        action == @selector(zedReferences:) ||
        action == @selector(zedTypeDefinition:) ||
        action == @selector(zedImplementation:) ||
        action == @selector(zedOutline:) || action == @selector(zedProjectSymbols:) ||
        action == @selector(zedBack:) || action == @selector(zedForward:)) {
        return [self zedCanEdit];
    }
    if (action == @selector(zedFinder:)) return self.finderTarget && [self zedCanNavigate];
    if (action == @selector(zedSwitchTab:)) return self.tabTarget && [self zedActive];
    if (action == @selector(zedCloseTab:)) return self.switching && self.tabTarget && [self zedActive];
    if (action == @selector(zedPlaceholder:)) return self.inSnippet && [self zedCanEdit];
    if (action == @selector(zedSelectResult:)) return [self zedCanNavigate];
    return [super canPerformAction:action withSender:sender];
}

- (void)zedSave:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedSave, self.editorHistory.editorID);
}

- (void)zedUndo:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedUndo, self.editorHistory.editorID);
}

- (void)zedRedo:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedRedo, self.editorHistory.editorID);
}

- (void)zedSaveAll:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedSaveAll, self.editorHistory.editorID);
}

- (void)zedSaveAs:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedSaveAs, self.editorHistory.editorID);
}

- (void)zedNextDiagnostic:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedNextDiagnostic, self.editorHistory.editorID);
}

- (void)zedPreviousDiagnostic:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedPreviousDiagnostic, self.editorHistory.editorID);
}

- (void)zedFormat:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedFormat, self.editorHistory.editorID);
}
- (void)zedInlayHints:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedInlayHints, self.editorHistory.editorID);
}

- (void)zedCodeActions:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedCodeActions, self.editorHistory.editorID);
}

- (void)zedSignatureHelp:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedSignatureHelp, self.editorHistory.editorID);
}

- (void)zedCompletions:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedCompletions, self.editorHistory.editorID);
}

- (void)zedWordCompletions:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedWordCompletions, self.editorHistory.editorID);
}

- (void)zedRename:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedRename, self.editorHistory.editorID);
}

- (void)zedDefinition:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedDefinition, self.editorHistory.editorID);
}

- (void)zedReferences:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedReferences, self.editorHistory.editorID);
}

- (void)zedTypeDefinition:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedTypeDefinition, self.editorHistory.editorID);
}

- (void)zedImplementation:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedImplementation, self.editorHistory.editorID);
}

- (void)zedOutline:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedOutline, self.editorHistory.editorID);
}

- (void)zedProjectSymbols:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedProjectSymbols, self.editorHistory.editorID);
}

- (void)zedQuickOpen:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedQuickOpen, self.editorHistory.editorID);
}

- (void)zedGoToLine:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedGoToLine, self.editorHistory.editorID);
}

- (void)zedBack:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedBack, self.editorHistory.editorID);
}

- (void)zedForward:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedForward, self.editorHistory.editorID);
}

- (void)zedReplaceProject:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedReplaceProject, self.editorHistory.editorID);
}

- (void)zedFindProject:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedFindProject, self.editorHistory.editorID);
}

- (void)zedPalette:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedPalette, self.editorHistory.editorID);
}

- (void)setEditorHistory:(ZedUndoManager *)history {
    BOOL wasEnabled = _editorHistory != nil;
    _editorHistory = history;
    if (wasEnabled == (history != nil)) return;
    for (UIKeyCommand *command in self.editorCommands) {
        if (history) [self addKeyCommand:command];
        else [self removeKeyCommand:command];
    }
}

@end

@implementation ZedUndoManager

- (BOOL)canUndo {
    return self.undoAvailable && self.owner.editorHistory == self && [self.owner zedCanEdit];
}

- (BOOL)canRedo {
    return self.redoAvailable && self.owner.editorHistory == self && [self.owner zedCanEdit];
}

- (void)undo {
    if (self.canUndo) [self.owner zedUndo:self];
}

- (void)redo {
    if (self.canRedo) [self.owner zedRedo:self];
}

@end

static UIKeyCommand *editorCommand(NSString *title, SEL action, NSString *input, UIKeyModifierFlags flags) {
    UIKeyCommand *command = [UIKeyCommand commandWithTitle:title image:nil action:action
                                                    input:input modifierFlags:flags propertyList:nil];
    command.wantsPriorityOverSystemBehavior = YES;
    return command;
}

bool zed_install_editor_commands(UIView *view, ZedPerformCommand perform) {
    UIWindow *window = view.window;
    UIViewController *child = window.rootViewController;
    if (!child || child.viewIfLoaded != view || child.presentedViewController ||
        child.parentViewController || [child isKindOfClass:ZedEditorController.class]) return false;

    ZedEditorController *controller = [ZedEditorController new];
    controller.performCommand = perform;
    controller.editorCommands = @[
        editorCommand(@"Enregistrer", @selector(zedSave:), @"s", UIKeyModifierCommand),
        editorCommand(@"Annuler", @selector(zedUndo:), @"z", UIKeyModifierCommand),
        editorCommand(@"Rétablir", @selector(zedRedo:), @"z", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Chercher dans le projet", @selector(zedFindProject:), @"f", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Remplacer dans le projet", @selector(zedReplaceProject:), @"h", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Position précédente", @selector(zedBack:), @"-", UIKeyModifierControl),
        editorCommand(@"Position suivante", @selector(zedForward:), @"-", UIKeyModifierControl | UIKeyModifierShift),
        editorCommand(@"Tout enregistrer", @selector(zedSaveAll:), @"s", UIKeyModifierCommand | UIKeyModifierAlternate),
        editorCommand(@"Enregistrer sous…", @selector(zedSaveAs:), @"s", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Diagnostic suivant", @selector(zedNextDiagnostic:), UIKeyInputF8, 0),
        editorCommand(@"Diagnostic précédent", @selector(zedPreviousDiagnostic:), UIKeyInputF8, UIKeyModifierShift),
        editorCommand(@"Compléter", @selector(zedCompletions:), @" ", UIKeyModifierControl),
        editorCommand(@"Formater le fichier", @selector(zedFormat:), @"i", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Indices de type et de paramètre", @selector(zedInlayHints:), @":", UIKeyModifierControl),
        editorCommand(@"Corrections rapides", @selector(zedCodeActions:), @".", UIKeyModifierCommand),
        editorCommand(@"Signature de la fonction", @selector(zedSignatureHelp:), @"i", UIKeyModifierCommand),
        editorCommand(@"Compléter avec les mots du fichier", @selector(zedWordCompletions:), @" ", UIKeyModifierControl | UIKeyModifierShift),
        editorCommand(@"Renommer le symbole", @selector(zedRename:), UIKeyInputF2, 0),
        editorCommand(@"Aller à la définition", @selector(zedDefinition:), UIKeyInputF12, 0),
        editorCommand(@"Trouver les références", @selector(zedReferences:), UIKeyInputF12, UIKeyModifierAlternate | UIKeyModifierShift),
        editorCommand(@"Définition du type", @selector(zedTypeDefinition:), UIKeyInputF12, UIKeyModifierCommand),
        editorCommand(@"Implémentations", @selector(zedImplementation:), UIKeyInputF12, UIKeyModifierShift),
        editorCommand(@"Plan du fichier", @selector(zedOutline:), @"o", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Symboles du projet", @selector(zedProjectSymbols:), @"t", UIKeyModifierCommand),
        editorCommand(@"Ouverture rapide", @selector(zedQuickOpen:), @"p", UIKeyModifierCommand),
        editorCommand(@"Aller à la ligne", @selector(zedGoToLine:), @"g", UIKeyModifierControl),
        editorCommand(@"Palette de commandes", @selector(zedPalette:), @"p", UIKeyModifierCommand | UIKeyModifierShift),
    ];

    // Order matches ZedFinderNext through ZedFinderDown.
    controller.finderCommands = @[
        editorCommand(@"Résultat suivant", @selector(zedFinder:), @"p", UIKeyModifierCommand),
        editorCommand(@"Résultat précédent", @selector(zedFinder:), @"p", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Ouvrir et continuer", @selector(zedFinder:), @"\r", UIKeyModifierCommand),
        editorCommand(@"Sélection multiple", @selector(zedFinder:), @"s", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Cocher et avancer", @selector(zedFinder:), @"\t", 0),
        editorCommand(@"Fichiers ignorés", @selector(zedFinder:), @"i", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Options d’ouverture", @selector(zedFinder:), @"a", UIKeyModifierCommand | UIKeyModifierShift),
        editorCommand(@"Ouvrir à gauche", @selector(zedFinder:), @"h", UIKeyModifierCommand),
        editorCommand(@"Ouvrir à droite", @selector(zedFinder:), @"l", UIKeyModifierCommand),
        editorCommand(@"Ouvrir au-dessus", @selector(zedFinder:), @"k", UIKeyModifierCommand),
        editorCommand(@"Ouvrir en dessous", @selector(zedFinder:), @"j", UIKeyModifierCommand),
    ];
    controller.tabCommands = @[
        editorCommand(@"Changer d’onglet", @selector(zedSwitchTab:), @"\t", UIKeyModifierControl),
        editorCommand(@"Parcourir les onglets en sens inverse", @selector(zedSwitchTab:), @"\t", UIKeyModifierControl | UIKeyModifierShift),
        editorCommand(@"Fermer la sélection", @selector(zedCloseTab:), UIKeyInputDelete, UIKeyModifierControl),
    ];

    controller.snippetCommands = @[
        editorCommand(@"Champ suivant", @selector(zedPlaceholder:), @"\t", 0),
        editorCommand(@"Champ précédent", @selector(zedPlaceholder:), @"\t", UIKeyModifierShift),
    ];

    // Order matches ZedPrevious through ZedDismiss.
    controller.paletteCommands = @[
        editorCommand(@"Résultat précédent", @selector(zedSelectResult:), UIKeyInputUpArrow, 0),
        editorCommand(@"Résultat suivant", @selector(zedSelectResult:), UIKeyInputDownArrow, 0),
        editorCommand(@"Exécuter", @selector(zedSelectResult:), @"\r", 0),
        editorCommand(@"Fermer la palette", @selector(zedSelectResult:), UIKeyInputEscape, 0),
    ];

    // Keep GPUI's controller and text input subtree together. Their responder chain
    // passes through the container even when the hidden text view has focus.
    window.rootViewController = nil;
    [controller addChildViewController:child];
    controller.view.frame = window.bounds;
    view.frame = controller.view.bounds;
    view.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    [controller.view addSubview:view];
    [child didMoveToParentViewController:controller];
    window.rootViewController = controller;
    return true;
}

static ZedEditorController *editorController(UIView *view) {
    UIViewController *root = view.window.rootViewController;
    if (![root isKindOfClass:ZedEditorController.class] ||
        root.childViewControllers.firstObject.viewIfLoaded != view) return nil;
    return (ZedEditorController *)root;
}

// Install only while inspecting an image. Ordinary text views keep their gestures.
void zed_image_pinch(UIView *view, void (^callback)(double, double, double)) {
    ZedEditorController *controller = editorController(view);
    if (!controller) return;
    controller.zoomImage = callback;
    if (callback && !controller.imagePinch) {
        controller.imagePinch = [[UIPinchGestureRecognizer alloc] initWithTarget:controller action:@selector(zedPinch:)];
        [view addGestureRecognizer:controller.imagePinch];
    } else if (!callback && controller.imagePinch) {
        [view removeGestureRecognizer:controller.imagePinch];
        controller.imagePinch = nil;
    }
}

#if TARGET_OS_SIMULATOR
bool zed_simulate_image_pinch(UIView *view, double scale, double x, double y) {
    ZedEditorController *controller = editorController(view);
    if (controller.imagePinch.view != view || !controller.zoomImage) return false;
    controller.zoomImage(scale, x, y);
    return true;
}
#endif

void zed_update_editor_commands(UIView *view, uint64_t editorID, uint64_t paletteID, bool canUndo, bool canRedo, bool inSnippet, uint8_t signatures, bool switching, bool finder) {
    ZedEditorController *controller = editorController(view);
    if (!controller) return;
    [controller updateNavigation:paletteID signatures:signatures];
    [controller updateTabs:switching ? paletteID : editorID switching:switching];
    controller.inSnippet = editorID && inSnippet;
    // Remove conflicting editor shortcuts before registering picker shortcuts.
    if (!editorID) controller.editorHistory = nil;
    controller.finderTarget = finder ? paletteID : 0;
    if (!editorID) return;
    ZedUndoManager *history = controller.editorHistory;
    if (history.editorID != editorID) {
        // A retained manager must never apply an old tab's action to its replacement.
        history = [ZedUndoManager new];
        history.owner = controller;
        history.editorID = editorID;
    }
    history.undoAvailable = canUndo;
    history.redoAvailable = canRedo;
    if (history != controller.editorHistory) controller.editorHistory = history;
}

#if TARGET_OS_SIMULATOR
bool zed_check_editor_commands(UIView *view, bool enabled) {
    ZedEditorController *controller = editorController(view);
    if (controller.editorCommands.count != 27) return false;
    for (UIKeyCommand *command in controller.editorCommands) {
        if ([controller canPerformAction:command.action withSender:command] != enabled) return false;
        NSUInteger matches = 0;
        for (UIKeyCommand *key in controller.keyCommands) {
            if (key.action == command.action) matches++;
        }
        if (matches != (enabled ? 1 : 0)) return false;
    }
    return true;
}

uint64_t zed_editor_responder_target(UIView *view) {
    // Exercise target lookup from GPUI's actual text responder, not a direct call
    // to the container, which would also work if it fell out of the chain.
    for (UIView *child in view.subviews) {
        if (child.isFirstResponder && [child conformsToProtocol:@protocol(UIKeyInput)]) {
            ZedEditorController *controller = editorController(view);
            if (controller.zedCanNavigate) return controller.paletteID;
            return controller.editorHistory.editorID;
        }
    }
    return 0;
}

bool zed_insert_editor_text(UIView *view, const char *utf8) {
    for (UIView *child in view.subviews) {
        if (child.isFirstResponder && [child conformsToProtocol:@protocol(UIKeyInput)]) {
            [(id<UIKeyInput>)child insertText:[NSString stringWithUTF8String:utf8]];
            return true;
        }
    }
    return false;
}

bool zed_send_editor_command(UIView *view, ZedEditorCommand command) {
    ZedEditorController *controller = editorController(view);
    if (command == ZedReleaseTabs) {
        if (!controller.heldTabTarget) return false;
        [controller zedFinishSwitch];
        return true;
    }
    if (command == ZedReleaseFinder) {
        if (!controller.heldFinderTarget) return false;
        [controller zedFinishFinder];
        return true;
    }
    BOOL finder = command >= ZedFinderNext && command <= ZedFinderDown;
    BOOL palette = finder || (command >= ZedPrevious && command <= ZedDismiss) ||
        (controller.switching && command >= ZedNextTab && command <= ZedCloseTab);
    if (!zed_check_editor_commands(view, !palette || controller.zedCanEdit)) return false;
    if (!zed_editor_responder_target(view) || (palette && !controller.zedCanNavigate)) return false;
    SEL action;
    NSString *input;
    UIKeyModifierFlags flags = UIKeyModifierCommand;
    if (finder) {
        UIKeyCommand *key = controller.finderCommands[command - ZedFinderNext];
        action = key.action;
        input = key.input;
        flags = key.modifierFlags;
    } else switch (command) {
        case ZedNextTab: action = @selector(zedSwitchTab:); input = @"\t"; flags = UIKeyModifierControl; break;
        case ZedPreviousTab: action = @selector(zedSwitchTab:); input = @"\t"; flags = UIKeyModifierControl | UIKeyModifierShift; break;
        case ZedCloseTab: action = @selector(zedCloseTab:); input = UIKeyInputDelete; flags = UIKeyModifierControl; break;
        case ZedSaveAll: action = @selector(zedSaveAll:); input = @"s"; flags |= UIKeyModifierAlternate; break;
        case ZedSaveAs: action = @selector(zedSaveAs:); input = @"s"; flags |= UIKeyModifierShift; break;
        case ZedNextDiagnostic: action = @selector(zedNextDiagnostic:); input = UIKeyInputF8; flags = 0; break;
        case ZedPreviousDiagnostic: action = @selector(zedPreviousDiagnostic:); input = UIKeyInputF8; flags = UIKeyModifierShift; break;
        case ZedFormat: action = @selector(zedFormat:); input = @"i"; flags = UIKeyModifierCommand | UIKeyModifierShift; break;
        case ZedInlayHints: action = @selector(zedInlayHints:); input = @":"; flags = UIKeyModifierControl; break;
        case ZedCodeActions: action = @selector(zedCodeActions:); input = @"."; break;
        case ZedSignatureHelp: action = @selector(zedSignatureHelp:); input = @"i"; break;
        case ZedCompletions: action = @selector(zedCompletions:); input = @" "; flags = UIKeyModifierControl; break;
        case ZedNextPlaceholder: action = @selector(zedPlaceholder:); input = @"\t"; flags = 0; break;
        case ZedPreviousPlaceholder: action = @selector(zedPlaceholder:); input = @"\t"; flags = UIKeyModifierShift; break;
        case ZedWordCompletions: action = @selector(zedWordCompletions:); input = @" "; flags = UIKeyModifierControl | UIKeyModifierShift; break;
        case ZedRename: action = @selector(zedRename:); input = UIKeyInputF2; flags = 0; break;
        case ZedDefinition: action = @selector(zedDefinition:); input = UIKeyInputF12; flags = 0; break;
        case ZedReferences: action = @selector(zedReferences:); input = UIKeyInputF12; flags = UIKeyModifierAlternate | UIKeyModifierShift; break;
        case ZedTypeDefinition: action = @selector(zedTypeDefinition:); input = UIKeyInputF12; flags = UIKeyModifierCommand; break;
        case ZedImplementation: action = @selector(zedImplementation:); input = UIKeyInputF12; flags = UIKeyModifierShift; break;
        case ZedOutline: action = @selector(zedOutline:); input = @"o"; flags |= UIKeyModifierShift; break;
        case ZedProjectSymbols: action = @selector(zedProjectSymbols:); input = @"t"; break;
        case ZedQuickOpen: action = @selector(zedQuickOpen:); input = @"p"; break;
        case ZedGoToLine: action = @selector(zedGoToLine:); input = @"g"; flags = UIKeyModifierControl; break;
        case ZedBack: action = @selector(zedBack:); input = @"-"; flags = UIKeyModifierControl; break;
        case ZedForward: action = @selector(zedForward:); input = @"-"; flags = UIKeyModifierControl | UIKeyModifierShift; break;
        case ZedReplaceProject: action = @selector(zedReplaceProject:); input = @"h"; flags |= UIKeyModifierShift; break;
        case ZedFindProject: action = @selector(zedFindProject:); input = @"f"; flags |= UIKeyModifierShift; break;
        case ZedPalette: action = @selector(zedPalette:); input = @"p"; flags |= UIKeyModifierShift; break;
        case ZedSave: action = @selector(zedSave:); input = @"s"; break;
        case ZedUndo: action = @selector(zedUndo:); input = @"z"; break;
        case ZedRedo: action = @selector(zedRedo:); input = @"z"; flags |= UIKeyModifierShift; break;
        default:
            if (!palette) return false;
            action = @selector(zedSelectResult:);
            input = @[UIKeyInputUpArrow, UIKeyInputDownArrow, @"\r", UIKeyInputEscape][command - ZedPrevious];
            flags = 0;
    }
    for (UIKeyCommand *key in controller.keyCommands) {
        if ([key.input isEqualToString:input] && key.modifierFlags == flags &&
            key.action == action && key.wantsPriorityOverSystemBehavior) {
            ZedPerformCommand perform = controller.performCommand;
            __block unsigned deliveries = 0;
            __block ZedEditorCommand received = 0;
            controller.performCommand = ^(ZedEditorCommand value, uint64_t editorID) {
                deliveries++;
                received = value;
                perform(value, editorID);
            };
            BOOL sent = [UIApplication.sharedApplication sendAction:key.action to:nil from:key forEvent:nil];
            controller.performCommand = perform;
            return sent && deliveries == 1 && received == command;
        }
    }
    return false;
}
#endif
