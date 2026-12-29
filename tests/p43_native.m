// Run in a disposable macOS login. Use only synthetic selections and a unique pasteboard.
#import "../crates/at-desktop/src/macos/native.m"
#include <assert.h>

static int locked;
static void onLock(void) { ++locked; }

static int checkPreview(pid_t pid) {
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:25];
    while ([deadline timeIntervalSinceNow] > 0) {
        NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (app.isFinishedLaunching && !app.isTerminated &&
            [app.bundleIdentifier isEqualToString:@"com.aigistype.preview"] &&
            app.activationPolicy == NSApplicationActivationPolicyAccessory) {
            puts("PASS unpacked preview launched with menu bar policy");
            return 0;
        }
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.005]];
    }
    return 1;
}

// A separate process owns the synthetic foreground window. Exercise the
// explicit clipboard path and the actual panel, without a chat app or key tap.
static int backgroundCheck(pid_t foreground) {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    assert(at_init_panel());
    ATFocus before, after;
    assert(at_clipboard_focus(&before) && before.pid == foreground && before.element != 0);
    assert(at_show((const uint8_t *)"test", 4, (const uint8_t *)"sample", 6));
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.15]];
    assert(!panel.isKeyWindow && panel.visible && at_clipboard_focus(&after));
    assert(after.pid == before.pid && after.window == before.window && after.element == before.element);
    at_hide();
    puts("PASS background clipboard window identity and non-activating reveal");
    return 0;
}

static void externalWindow(NSWindow *window, const char *binary) {
    [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
    [NSApp finishLaunching];
    [window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
    NSDate *limit = [NSDate dateWithTimeIntervalSinceNow:4];
    while (limit.timeIntervalSinceNow > 0 &&
           NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != getpid()) {
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
    }
    if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != getpid()) {
        puts("SKIP background clipboard window: no interactive login focus");
        return;
    }
    NSTask *child = [NSTask new];
    child.executableURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:binary]];
    child.arguments = @[@"background", [@(getpid()) stringValue]];
    assert([child launchAndReturnError:nil]);
    [child waitUntilExit];
    assert(child.terminationStatus == 0);
}

int main(int argc, char *argv[]) {
    @autoreleasepool {
        if (argc == 3) return backgroundCheck(atoi(argv[2]));
        if (argc == 2) return checkPreview(atoi(argv[1]));
        [NSApplication sharedApplication];
        assert(virtualKey('V') == 9 && virtualKey('D') == 2 && virtualKey('0') == 29);
        assert(!at_held('V', 0) && !at_held(124, 0));
        at_key_event('V', 10, true);
        assert(atomic_load(&keyState['V'][10]) != ATReleased);
        at_key_event('V', 10, false);
        assert(!at_held('V', 10));
        assert(virtualKey(112) == 122 && virtualKey(123) == 111 && virtualKey(0) < 0);
        NSDictionary *(^entry)(int, int, int) = ^NSDictionary *(int pid, int layer, int wid) {
            return @{(__bridge NSString *)kCGWindowOwnerPID: @(pid),
                     (__bridge NSString *)kCGWindowLayer: @(layer),
                     (__bridge NSString *)kCGWindowAlpha: @1,
                     (__bridge NSString *)kCGWindowNumber: @(wid)};
        };
        NSArray *windows = @[entry(42,3,1), entry(7,0,2), entry(42,0,3), entry(42,0,4)];
        assert(frontWindow(windows, 42) == 3 && frontWindow(windows, 22) == 0);
        assert(frontWindow(windows.reverseObjectEnumerator.allObjects, 42) == 4);
        CFRange r = CFRangeMake(7, 5), got;
        id range = CFBridgingRelease(AXValueCreate(kAXValueCFRangeType, &r));
        assert(singleRange(@[range], nil, &got) == 0 && got.location == 7 && got.length == 5);
        assert(singleRange(@[], nil, &got) == -2);
        assert(singleRange((@[range, range]), nil, &got) == -3);
        assert(singleRange(nil, @"not a range", &got) == -1);
        assert(singleRange(nil, range, &got) == 0);
        uint8_t bytes[64];
        NSString *sample = @" 中文 👋\r\n ";
        int n = utf8(sample, bytes, sizeof(bytes));
        assert(n > 0 && [stringFrom(bytes, n) isEqual:sample]);
        assert(utf8(sample, bytes, n-1) == -4);
        NSPasteboard *board = [NSPasteboard pasteboardWithUniqueName];
        uint32_t original = (uint32_t)board.changeCount;
        assert(!writePacket(board, sample, original));
        assert(writePacket(board, @"AT2.fixture", original));
        assert(!writePacket(board, @"AT2.stale", original));
        assert([[board stringForType:NSPasteboardTypeString] isEqual:@"AT2.fixture"]);
        [board releaseGlobally];
        assert(at_init_panel());
        NSWindow *main = [[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,300,200)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        assert(at_watch((intptr_t)(__bridge void *)main, onLock));
        assert(at_show((const uint8_t *)"test", 4, bytes, n));
        assert(!panel.isKeyWindow && !panel.canBecomeKeyWindow && [body.text isEqual:sample]);
        [NSWorkspace.sharedWorkspace.notificationCenter
            postNotificationName:NSWorkspaceScreensDidSleepNotification object:nil];
        assert(locked == 1 && !panel.visible && !body.text && !heading.stringValue.length);
        assert(at_show((const uint8_t *)"notice", 6, NULL, 0));
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:2.4]];
        assert(!panel.visible && !heading.stringValue.length);
        assert(at_show((const uint8_t *)"test", 4, bytes, n));
        [NSWorkspace.sharedWorkspace.notificationCenter
            postNotificationName:NSWorkspaceDidActivateApplicationNotification object:nil];
        assert(!panel.visible && !body.text);
        assert(at_show((const uint8_t *)"test", 4, bytes, n));
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:15.6]];
        assert(!panel.visible && !body.text && !heading.stringValue.length);
        externalWindow(main, argv[0]);
        puts("PASS AppKit focus loss and 15-second reveal expiry");
        puts("PASS AppKit single ranges, UTF-8, private pasteboard, non-key panel, lock and notice expiry");
    }
    return 0;
}
