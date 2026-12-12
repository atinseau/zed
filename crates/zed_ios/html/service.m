#import <JavaScriptCore/JavaScriptCore.h>
#import <string.h>

// The app supplies the bundled service. Documents cross the JS boundary as
// untrusted string arguments, never as source code.
char *zed_html_request(const char *source, const char *input) {
    @autoreleasepool {
        NSMutableDictionary *thread = NSThread.currentThread.threadDictionary;
        JSContext *context = thread[@"org.local.zed.html"];
        if (!context) {
            context = [[JSContext alloc] init];
            [context evaluateScript:[NSString stringWithUTF8String:source]];
            if (context.exception) return NULL;
            thread[@"org.local.zed.html"] = context;
        }
        context.exception = nil;
        JSValue *result = [context[@"htmlRequest"] callWithArguments:@[[NSString stringWithUTF8String:input]]];
        if (context.exception || !result.isString) return NULL;
        const char *value = [result toString].UTF8String;
        return value ? strdup(value) : NULL;
    }
}
void zed_html_free(char *result) { free(result); }
