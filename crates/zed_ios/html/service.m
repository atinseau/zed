#import <JavaScriptCore/JavaScriptCore.h>
#import <string.h>

// The app supplies the bundled service. Documents cross the JS boundary as
// untrusted string arguments, never as source code.
char *zed_html_request(const char *source, const char *input) {
    @autoreleasepool {
        // GPUI workers can migrate between dispatch threads. Serialize access
        // to one VM, including direct requests made by the integration checks.
        static JSContext *context;
        @synchronized ([JSContext class]) {
            if (!context) {
                context = [[JSContext alloc] init];
                [context evaluateScript:[NSString stringWithUTF8String:source]];
                if (context.exception) {
                    context = nil;
                    return NULL;
                }
            }
            context.exception = nil;
            JSValue *result = [context[@"htmlRequest"] callWithArguments:@[[NSString stringWithUTF8String:input]]];
            if (context.exception || !result.isString) return NULL;
            const char *value = [result toString].UTF8String;
            return value ? strdup(value) : NULL;
        }
    }
}
void zed_html_free(char *result) { free(result); }
