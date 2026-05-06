// macOS NSApp shim — see macos_app_shim.hpp.
//
// Modeled on cefsimple_mac.mm from the CEF distribution. Without this, AppKit's
// default [NSApplication terminate:] calls exit() directly which skips the
// CefShutdown call in main()'s shutdown path, triggering a CEF DCHECK.

#if defined(__APPLE__) && defined(KEPLER_HAS_CEF)

#include "kepler/editor/macos_app_shim.hpp"

#import <Cocoa/Cocoa.h>

#include "include/cef_app.h"
#include "include/cef_application_mac.h"
#include "include/cef_browser.h"

@interface KeplerAppDelegate : NSObject <NSApplicationDelegate>
- (void)tryToTerminateApplication:(NSApplication*)app;
@end

@interface KeplerApplication : NSApplication <CefAppProtocol> {
 @private
  BOOL handlingSendEvent_;
}
@end

@implementation KeplerApplication
- (BOOL)isHandlingSendEvent { return handlingSendEvent_; }
- (void)setHandlingSendEvent:(BOOL)v { handlingSendEvent_ = v; }

- (void)sendEvent:(NSEvent*)event {
    CefScopedSendingEvent sendingEventScoper;
    [super sendEvent:event];
}

// Cmd-Q, Apple menu Quit, system shutdown, etc. all land here. The default
// implementation calls exit() — fatal for CEF. Instead, ask the delegate to
// close browsers; CefRunMessageLoop returns naturally and main() does the
// CefShutdown.
- (void)terminate:(id)sender {
    KeplerAppDelegate* delegate =
        static_cast<KeplerAppDelegate*>([NSApp delegate]);
    [delegate tryToTerminateApplication:self];
    // Do NOT call super; do NOT exit. Return and let CEF unwind.
}
@end

@implementation KeplerAppDelegate
- (void)tryToTerminateApplication:(NSApplication*)app {
    // Closing every browser triggers CefClientImpl::OnBeforeClose, which
    // calls CefQuitMessageLoop once the last browser is gone. CEF's
    // CefRunMessageLoop then returns to main()'s normal cleanup path.
    CefQuitMessageLoop();
}

- (NSApplicationTerminateReply)applicationShouldTerminate:
    (NSApplication*)sender {
    return NSTerminateNow;
}

- (BOOL)applicationSupportsSecureRestorableState:(NSApplication*)app {
    return YES;
}
@end

namespace kepler::editor {

void install_cef_app_shim() {
    @autoreleasepool {
        // sharedApplication on KeplerApplication installs it as NSApp before
        // anything else has a chance to instantiate the default NSApplication.
        [KeplerApplication sharedApplication];

        static KeplerAppDelegate* delegate = [[KeplerAppDelegate alloc] init];
        NSApp.delegate = delegate;
    }
}

} // namespace kepler::editor

#endif // __APPLE__ && KEPLER_HAS_CEF
