#import <UIKit/UIKit.h>
#include <stdbool.h>

// Keep these values in sync with Command in editor_commands.rs.
typedef NS_ENUM(uint8_t, ZedEditorCommand) {
    ZedSave = 1,
    ZedUndo = 2,
    ZedRedo = 3,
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
@property(nonatomic, copy) NSArray<UIKeyCommand *> *editorCommands;
@property(nonatomic, strong) ZedUndoManager *editorHistory;
@end

@implementation ZedEditorController

- (UIViewController *)childViewControllerForStatusBarStyle {
    return self.childViewControllers.firstObject;
}

- (BOOL)zedCanEdit {
    return self.editorHistory && self.viewIfLoaded.window.isKeyWindow &&
           !self.presentedViewController && !self.childViewControllers.firstObject.presentedViewController;
}

// UIKit can route the standard shortcuts through the text responder's
// undo manager even when the container has priority key commands.
- (NSUndoManager *)undoManager {
    return [self zedCanEdit] ? self.editorHistory : [super undoManager];
}

- (BOOL)canPerformAction:(SEL)action withSender:(id)sender {
    if (action == @selector(zedSave:) || action == @selector(zedUndo:) || action == @selector(zedRedo:)) {
        return [self zedCanEdit];
    }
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

void zed_update_editor_commands(UIView *view, uint64_t editorID, bool canUndo, bool canRedo) {
    ZedEditorController *controller = editorController(view);
    if (!controller) return;
    if (!editorID) {
        controller.editorHistory = nil;
        return;
    }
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
    if (controller.editorCommands.count != 3) return false;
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
            return editorController(view).editorHistory.editorID;
        }
    }
    return 0;
}

bool zed_send_editor_command(UIView *view, ZedEditorCommand command) {
    if (!zed_editor_responder_target(view) || !zed_check_editor_commands(view, true)) return false;

    SEL action = command == ZedSave ? @selector(zedSave:) :
        (command == ZedUndo ? @selector(zedUndo:) : @selector(zedRedo:));
    NSString *input = command == ZedSave ? @"s" : @"z";
    UIKeyModifierFlags flags = UIKeyModifierCommand;
    if (command == ZedRedo) flags |= UIKeyModifierShift;
    ZedEditorController *controller = editorController(view);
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
