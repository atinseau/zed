#import <UIKit/UIKit.h>
#include <stdbool.h>

// Keep these values in sync with Command in editor_commands.rs.
typedef NS_ENUM(uint8_t, ZedEditorCommand) {
    ZedSave = 1,
    ZedUndo = 2,
    ZedRedo = 3,
};

@interface ZedEditorController : UIViewController
@property(nonatomic, copy) void (^performCommand)(ZedEditorCommand);
@property(nonatomic, copy) NSArray<UIKeyCommand *> *editorCommands;
@property(nonatomic) BOOL editorEnabled;
@end

@implementation ZedEditorController

- (UIViewController *)childViewControllerForStatusBarStyle {
    return self.childViewControllers.firstObject;
}

- (BOOL)zedCanEdit {
    return self.editorEnabled && self.viewIfLoaded.window.isKeyWindow &&
           !self.presentedViewController && !self.childViewControllers.firstObject.presentedViewController;
}

- (BOOL)canPerformAction:(SEL)action withSender:(id)sender {
    if (action == @selector(zedSave:) || action == @selector(zedUndo:) || action == @selector(zedRedo:)) {
        return [self zedCanEdit];
    }
    return [super canPerformAction:action withSender:sender];
}

- (void)zedSave:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedSave);
}

- (void)zedUndo:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedUndo);
}

- (void)zedRedo:(id)sender {
    if ([self zedCanEdit]) self.performCommand(ZedRedo);
}

- (void)setEditorEnabled:(BOOL)enabled {
    if (_editorEnabled == enabled) return;
    _editorEnabled = enabled;
    for (UIKeyCommand *command in self.editorCommands) {
        if (enabled) [self addKeyCommand:command];
        else [self removeKeyCommand:command];
    }
}

@end

static UIKeyCommand *editorCommand(NSString *title, SEL action, NSString *input, UIKeyModifierFlags flags) {
    UIKeyCommand *command = [UIKeyCommand commandWithTitle:title image:nil action:action
                                                    input:input modifierFlags:flags propertyList:nil];
    // UIKit otherwise gives its own text-editing commands priority over undo and redo.
    command.wantsPriorityOverSystemBehavior = YES;
    return command;
}

bool zed_install_editor_commands(UIView *view, void (^perform)(ZedEditorCommand)) {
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

void zed_enable_editor_commands(UIView *view, bool enabled) {
    editorController(view).editorEnabled = enabled;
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

bool zed_editor_responder_ready(UIView *view) {
    // Exercise target lookup from GPUI's actual text responder, not a direct call
    // to the container, which would also work if it fell out of the chain.
    for (UIView *child in view.subviews) {
        if (child.isFirstResponder && [child conformsToProtocol:@protocol(UIKeyInput)]) return true;
    }
    return false;
}

bool zed_send_editor_command(UIView *view, ZedEditorCommand command) {
    if (!zed_editor_responder_ready(view) || !zed_check_editor_commands(view, true)) return false;

    SEL action = command == ZedSave ? @selector(zedSave:) :
        (command == ZedUndo ? @selector(zedUndo:) : @selector(zedRedo:));
    NSString *input = command == ZedSave ? @"s" : @"z";
    UIKeyModifierFlags flags = UIKeyModifierCommand;
    if (command == ZedRedo) flags |= UIKeyModifierShift;
    ZedEditorController *controller = editorController(view);
    for (UIKeyCommand *key in controller.keyCommands) {
        if ([key.input isEqualToString:input] && key.modifierFlags == flags &&
            key.action == action && key.wantsPriorityOverSystemBehavior) {
            void (^perform)(ZedEditorCommand) = controller.performCommand;
            __block unsigned deliveries = 0;
            __block ZedEditorCommand received = 0;
            controller.performCommand = ^(ZedEditorCommand value) {
                deliveries++;
                received = value;
                perform(value);
            };
            BOOL sent = [UIApplication.sharedApplication sendAction:key.action to:nil from:key forEvent:nil];
            controller.performCommand = perform;
            return sent && deliveries == 1 && received == command;
        }
    }
    return false;
}
#endif
