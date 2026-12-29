// AppKit owns the panel. AX reads run only for a user-initiated action.
#import <Cocoa/Cocoa.h>
#import <ApplicationServices/ApplicationServices.h>
#include <stdatomic.h>
#include <unistd.h>

typedef struct { intptr_t window, element, pid; } ATFocus;
static _Atomic(intptr_t) mainWindow;
static atomic_bool mainKey;
static _Atomic(intptr_t) activation = 1;

bool at_trusted(bool prompt) {
    if (!prompt) return AXIsProcessTrusted();
    NSDictionary *opts = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)opts);
}

static id attribute(AXUIElementRef node, CFStringRef name) {
    CFTypeRef result = NULL;
    if (AXUIElementCopyAttributeValue(node, name, &result) != kAXErrorSuccess) return nil;
    return CFBridgingRelease(result);
}

static bool elementOf(id item, pid_t pid) {
    if (!item || CFGetTypeID((__bridge CFTypeRef)item) != AXUIElementGetTypeID()) return false;
    pid_t actual = 0;
    return AXUIElementGetPid((__bridge AXUIElementRef)item, &actual) == kAXErrorSuccess && actual == pid;
}

// CFEqual compares the actual AX identities. Do not use window titles, screen
// enumeration, or a hash that could collapse two different chat windows.
static intptr_t identity(id value, id __strong *previous, intptr_t *number) {
    if (!value) return 0;
    if (!*previous || !CFEqual((__bridge CFTypeRef)*previous, (__bridge CFTypeRef)value)) {
        *previous = value;
        --*number;
    }
    return *number;
}

static bool capture(ATFocus *out, id __autoreleasing *selected) {
    pid_t pid = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    if (pid <= 0) return false;
    if (pid == getpid()) {
        if (!atomic_load(&mainKey)) return false;
        *out = (ATFocus){atomic_load(&mainWindow), 0, pid};
        return out->window != 0;
    }
    *out = (ATFocus){pid, 0, pid};
    if (!at_trusted(false)) return true; // No external reveal with only a PID.
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) return false;
    AXUIElementSetMessagingTimeout(app, 0.06f);
    id window = attribute(app, kAXFocusedWindowAttribute);
    id child = attribute(app, kAXFocusedUIElementAttribute);
    CFRelease(app);
    if (!elementOf(window, pid)) return true;
    if (!elementOf(child, pid)) child = nil;
    static id previousWindow, previousChild;
    static intptr_t windowToken, childToken;
    @synchronized ([NSWorkspace class]) {
        out->window = identity(window, &previousWindow, &windowToken);
        out->element = identity(child, &previousChild, &childToken);
    }
    if (selected) *selected = child;
    return true;
}

bool at_focus(ATFocus *out) {
    @autoreleasepool { return capture(out, NULL); }
}

// Only for an explicit clipboard hold when AX cannot identify the focused
// element. No screenshots, titles or text. Never identify a window by PID alone.
static intptr_t frontWindow(NSArray *windows, pid_t pid) {
    for (NSDictionary *entry in windows) {
        if ([entry[(__bridge NSString *)kCGWindowOwnerPID] intValue] != pid ||
            [entry[(__bridge NSString *)kCGWindowLayer] intValue] != 0 ||
            [entry[(__bridge NSString *)kCGWindowAlpha] doubleValue] <= 0) continue;
        return [entry[(__bridge NSString *)kCGWindowNumber] unsignedIntValue];
    }
    return 0;
}

bool at_clipboard_focus(ATFocus *out) {
    @autoreleasepool {
        intptr_t epoch = atomic_load(&activation);
        if (!capture(out, NULL)) return false;
        if (out->pid == getpid() || (out->window < 0 && out->element < 0)) return true;
        if (NSEvent.pressedMouseButtons != 0) return false;
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        intptr_t number = frontWindow(windows, (pid_t)out->pid);
        if (number <= 0 || epoch != atomic_load(&activation) ||
            NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != out->pid) return false;
        *out = (ATFocus){number, epoch, out->pid};
        return true;
    }
}

static int32_t utf8(NSString *value, uint8_t *out, size_t cap) {
    if (![value isKindOfClass:NSString.class] || !value.length) return -2;
    if (value.length > cap) return -4;
    NSUInteger bytes = [value lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if (bytes > cap) return -4;
    NSUInteger used = 0;
    if (!bytes || ![value getBytes:out maxLength:cap usedLength:&used encoding:NSUTF8StringEncoding
                             options:0 range:NSMakeRange(0, value.length) remainingRange:NULL]
        || used != bytes) return -6;
    return (int32_t)used;
}

static int32_t singleRange(id ranges, id fallback, CFRange *out) {
    if (ranges) {
        if (![ranges isKindOfClass:NSArray.class]) return -1;
        if (![ranges count]) return -2;
        if ([ranges count] != 1) return -3;
        fallback = [ranges firstObject];
    }
    AXValueRef value = (__bridge AXValueRef)fallback;
    if (!value || CFGetTypeID(value) != AXValueGetTypeID() ||
        AXValueGetType(value) != kAXValueCFRangeType ||
        !AXValueGetValue(value, kAXValueCFRangeType, out) || out->location < 0) return -1;
    return out->length > 0 ? 0 : -2;
}

static int32_t selectionRange(AXUIElementRef node, CFRange *out) {
    CFTypeRef ranges = NULL;
    AXError error = AXUIElementCopyAttributeValue(node, kAXSelectedTextRangesAttribute, &ranges);
    if (error == kAXErrorSuccess) return singleRange(CFBridgingRelease(ranges), nil, out);
    if (error != kAXErrorAttributeUnsupported) return -1;
    return singleRange(nil, attribute(node, kAXSelectedTextRangeAttribute), out);
}

int32_t at_selected(ATFocus expected, bool draft, uint8_t *out, size_t cap) {
    @autoreleasepool {
        if (!at_trusted(false)) return -1;
        ATFocus actual;
        id child = nil;
        if (!capture(&actual, &child) || actual.pid != expected.pid ||
            actual.window != expected.window || actual.element != expected.element) return -5;
        if (!child || !actual.element) return -1;
        AXUIElementRef node = (__bridge AXUIElementRef)child;
        AXUIElementSetMessagingTimeout(node, 0.10f);
        if ([attribute(node, kAXSubroleAttribute) isEqual:(__bridge NSString *)kAXSecureTextFieldSubrole]) return -1;
        if (draft) {
            Boolean writable = false;
            if (AXUIElementIsAttributeSettable(node, kAXValueAttribute, &writable) != kAXErrorSuccess ||
                !writable) return -1;
        }
        CFRange before, after;
        int32_t status = selectionRange(node, &before);
        if (status) return status;
        if ((size_t)before.length > cap) return -4;
        NSString *text = attribute(node, kAXSelectedTextAttribute);
        if (![text isKindOfClass:NSString.class] || text.length != (NSUInteger)before.length) return -1;
        if (selectionRange(node, &after) || before.location != after.location ||
            before.length != after.length) return -5;
        return utf8(text, out, cap);
    }
}

// Match the physical positions used by Carbon RegisterEventHotKey.
static int virtualKey(uint8_t key) {
    static const uint8_t letters[] = {0,11,8,2,14,3,5,4,34,38,40,37,46,45,31,35,12,15,1,17,32,9,13,7,16,6};
    static const uint8_t digits[] = {29,18,19,20,21,23,22,26,28,25};
    static const uint8_t functions[] = {122,120,99,118,96,97,98,100,101,109,103,111};
    if (key >= 'A' && key <= 'Z') return letters[key - 'A'];
    if (key >= '0' && key <= '9') return digits[key - '0'];
    if (key >= 112 && key <= 123) return functions[key - 112];
    return -1;
}

// Each Carbon shortcut is tracked separately, including different modifiers
// on the same key. If physical state is observable, require it for this hold.
enum { ATReleased, ATEventOnly, ATPhysical };
static atomic_int keyState[124][16];

void at_key_event(uint8_t key, uint8_t mods, bool pressed) {
    int code = virtualKey(key);
    if (code < 0 || mods > 15) return;
    bool observable = pressed && (CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState,
        (CGKeyCode)code) || at_trusted(false) || CGPreflightListenEventAccess());
    atomic_store(&keyState[key][mods], !pressed ? ATReleased : (observable ? ATPhysical : ATEventOnly));
}

bool at_held(uint8_t key, uint8_t mods) {
    int code = virtualKey(key);
    if (code < 0 || mods > 15) return false;
    CGEventSourceStateID state = kCGEventSourceStateCombinedSessionState;
    CGEventFlags flags = CGEventSourceFlagsState(state);
    CGEventFlags required = 0;
    if (mods & 1) required |= kCGEventFlagMaskControl;
    if (mods & 2) required |= kCGEventFlagMaskAlternate;
    if (mods & 4) required |= kCGEventFlagMaskShift;
    if (mods & 8) required |= kCGEventFlagMaskCommand;
    if ((flags & required) != required) return false;
    int observation = atomic_load(&keyState[key][mods]);
    if (observation == ATReleased) return false;
    if (!CGEventSourceKeyState(state, (CGKeyCode)code)) return observation == ATEventOnly;
    if (observation == ATEventOnly) {
        atomic_compare_exchange_strong(&keyState[key][mods], &observation, ATPhysical);
    }
    return observation != ATReleased;
}

bool at_button(bool keyboard) {
    CGEventSourceStateID state = kCGEventSourceStateCombinedSessionState;
    return keyboard ? CGEventSourceKeyState(state, 49) : CGEventSourceButtonState(state, kCGMouseButtonLeft);
}

static NSString *stringFrom(const uint8_t *data, size_t len) {
    return [[NSString alloc] initWithBytes:data length:len encoding:NSUTF8StringEncoding];
}

static bool writePacket(NSPasteboard *board, NSString *text, uint32_t expected) {
    if (![text hasPrefix:@"AT2."] || text.length > 1500 || (uint32_t)board.changeCount != expected) return false;
    NSInteger cleared = [board clearContents];
    return board.changeCount == cleared && [board setString:text forType:NSPasteboardTypeString];
}

uint32_t at_version(void) {
    @autoreleasepool { return (uint32_t)NSPasteboard.generalPasteboard.changeCount; }
}

int32_t at_read(uint8_t *out, size_t cap) {
    @autoreleasepool {
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        NSInteger version = board.changeCount;
        NSString *text = [board stringForType:NSPasteboardTypeString];
        return board.changeCount == version ? utf8(text, out, cap) : -5;
    }
}

bool at_write(const uint8_t *data, size_t len, uint32_t expected) {
    @autoreleasepool {
        return writePacket(NSPasteboard.generalPasteboard, stringFrom(data, len), expected);
    }
}

@interface ATPanel : NSPanel
@end
@implementation ATPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

// Plain drawing only. No editable field, contextual menu, WebView, or link detection.
@interface ATBody : NSView
@property(nonatomic, copy) NSString *text;
@end
@implementation ATBody
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    [self.text drawWithRect:self.bounds options:NSStringDrawingUsesLineFragmentOrigin
        attributes:@{NSFontAttributeName: [NSFont systemFontOfSize:16],
                     NSForegroundColorAttributeName: NSColor.labelColor}];
}
@end

static ATPanel *panel;
static NSTextField *heading;
static NSScrollView *scroll;
static ATBody *body;
static uint64_t generation;

bool at_init_panel(void) {
    if (!NSThread.isMainThread) return false;
    panel = [[ATPanel alloc] initWithContentRect:NSMakeRect(0, 0, 416, 214)
        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered defer:NO];
    panel.releasedWhenClosed = NO;
    panel.hidesOnDeactivate = NO;
    panel.canHide = NO;
    panel.level = NSFloatingWindowLevel;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
        NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorTransient;
    panel.sharingType = NSWindowSharingNone;
    panel.backgroundColor = NSColor.windowBackgroundColor;
    panel.excludedFromWindowsMenu = YES;
    heading = [NSTextField labelWithString:@""];
    heading.font = [NSFont boldSystemFontOfSize:14];
    heading.lineBreakMode = NSLineBreakByTruncatingTail;
    heading.textColor = NSColor.systemTealColor;
    [panel.contentView addSubview:heading];
    scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(16, 12, 384, 158)];
    scroll.drawsBackground = NO;
    scroll.hasVerticalScroller = YES;
    body = [[ATBody alloc] initWithFrame:scroll.bounds];
    scroll.documentView = body;
    [panel.contentView addSubview:scroll];
    return panel && heading && scroll && body;
}

void at_hide(void) {
    generation++;
    [panel orderOut:nil];
    heading.stringValue = @"";
    body.text = nil;
    body.needsDisplay = YES;
    [body scrollPoint:NSZeroPoint];
}

bool at_show(const uint8_t *title, size_t titleLen, const uint8_t *text, size_t len) {
    @autoreleasepool {
        if (!panel || !NSThread.isMainThread) return false;
        at_hide();
        NSPoint mouse = NSEvent.mouseLocation;
        NSScreen *screen = NSScreen.mainScreen;
        for (NSScreen *candidate in NSScreen.screens) {
            if (NSPointInRect(mouse, candidate.frame)) { screen = candidate; break; }
        }
        if (!screen) return false;
        NSRect work = screen.visibleFrame;
        CGFloat height = len ? 214 : 42, width = 416;
        CGFloat x = MAX(NSMinX(work), MIN(mouse.x + 14, NSMaxX(work) - width));
        CGFloat y = MAX(NSMinY(work), MIN(mouse.y - height - 16, NSMaxY(work) - height));
        [panel setFrame:NSMakeRect(x, y, width, height) display:NO];
        heading.frame = NSMakeRect(16, height - 31, width - 32, 21);
        heading.stringValue = stringFrom(title, titleLen);
        scroll.hidden = !len;
        if (len) {
            body.text = stringFrom(text, len);
            CGFloat w = scroll.contentSize.width - 4;
            NSRect bounds = [body.text boundingRectWithSize:NSMakeSize(w, CGFLOAT_MAX)
                options:NSStringDrawingUsesLineFragmentOrigin
                attributes:@{NSFontAttributeName: [NSFont systemFontOfSize:16]}];
            [body setFrameSize:NSMakeSize(w, MAX(158, ceil(bounds.size.height) + 4))];
            [body scrollPoint:NSZeroPoint];
            body.needsDisplay = YES;
        }
        [panel orderFrontRegardless];
        uint64_t version = generation;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (len ? 15 : 2) * NSEC_PER_SEC),
                       dispatch_get_main_queue(), ^{
            if (version == generation) at_hide();
        });
        if (panel.visible) return true;
        at_hide();
        return false;
    }
}

bool at_watch(intptr_t window, void (*lock)(void)) {
    NSWindow *main = (__bridge NSWindow *)(void *)window;
    if (!main || !lock || !NSThread.isMainThread) return false;
    atomic_store(&mainWindow, window);
    atomic_store(&mainKey, main.isKeyWindow);
    NSNotificationCenter *local = NSNotificationCenter.defaultCenter;
    NSOperationQueue *queue = NSOperationQueue.mainQueue;
    [local addObserverForName:NSWindowDidBecomeKeyNotification object:main queue:queue
                   usingBlock:^(NSNotification *note){ (void)note; atomic_store(&mainKey, true); }];
    [local addObserverForName:NSWindowDidResignKeyNotification object:main queue:queue
                   usingBlock:^(NSNotification *note){ (void)note; atomic_store(&mainKey, false); }];
    void (^secure)(NSNotification *) = ^(NSNotification *note){ (void)note; at_hide(); lock(); };
    NSNotificationCenter *workspace = NSWorkspace.sharedWorkspace.notificationCenter;
    for (NSString *name in @[NSWorkspaceSessionDidResignActiveNotification,
                              NSWorkspaceWillSleepNotification, NSWorkspaceScreensDidSleepNotification,
                              NSWorkspaceWillPowerOffNotification]) {
        if (![workspace addObserverForName:name object:nil queue:queue usingBlock:secure]) return false;
    }
    [workspace addObserverForName:NSWorkspaceDidActivateApplicationNotification object:nil queue:queue
                        usingBlock:^(NSNotification *note){
        (void)note;
        atomic_fetch_add(&activation, 1);
        if (panel.visible && body.text.length) at_hide();
    }];
    return [NSDistributedNotificationCenter.defaultCenter
        addObserverForName:@"com.apple.screenIsLocked" object:nil queue:queue usingBlock:secure] != nil;
}

void at_error(const uint8_t *data, size_t len) {
    @autoreleasepool {
        NSAlert *alert = [NSAlert new];
        alert.messageText = @"AigisType 无法启动";
        alert.informativeText = stringFrom(data, len);
        [alert runModal];
    }
}
