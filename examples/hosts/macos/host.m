// SPDX-License-Identifier: AGPL-3.0-or-later
// A macOS host without an SDK: a window, the map drawing into its view through the C ABI – kind 2 (the NSView; wgpu
// puts a CAMetalLayer on it) or kind 1 (a CAMetalLayer the host makes and sets as the view's layer) – tiles from an
// archive, the frame read back from the surface and checked (../common/host.h).
//   host [--kind nsview|metal-layer] [--out frame.ppm] <archive.bmap> [lon lat zoom]
// Built and run by run.sh.
#import <AppKit/AppKit.h>
#import <QuartzCore/CAMetalLayer.h>

#include <stdlib.h>
#include <string.h>

#include "host.h"

int main(int argc, char **argv) {
    @autoreleasepool {
        const char *kind_name = "nsview", *archive_path = NULL;
        host_view view = host_default_view();
        int rest = 0;
        double numbers[3];
        for (int i = 1; i < argc; i++) {
            if (strcmp(argv[i], "--kind") == 0 && i + 1 < argc) {
                kind_name = argv[++i];
            } else if (strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
                view.out = argv[++i];
            } else if (archive_path == NULL) {
                archive_path = argv[i];
            } else if (rest < 3) {
                numbers[rest++] = atof(argv[i]);
            }
        }
        if (archive_path == NULL || (rest != 0 && rest != 3) ||
            (strcmp(kind_name, "nsview") != 0 && strcmp(kind_name, "metal-layer") != 0)) {
            fprintf(stderr, "usage: host [--kind nsview|metal-layer] [--out frame.ppm] <archive.bmap> "
                            "[lon lat zoom]\n");
            return 2;
        }
        if (rest == 3) {
            view.lon = numbers[0];
            view.lat = numbers[1];
            view.zoom = numbers[2];
        }
        host_archive archive;
        if (host_archive_open_file(&archive, archive_path) != 0) return 1;

        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        [NSApp finishLaunching];
        NSRect frame = NSMakeRect(80, 80, 512, 384);
        NSWindow *window = [[NSWindow alloc] initWithContentRect:frame
                                                       styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
                                                         backing:NSBackingStoreBuffered
                                                           defer:NO];
        window.releasedWhenClosed = NO;
        window.title = [NSString stringWithFormat:@"birdokulo host (%s)", kind_name];
        NSView *content = window.contentView;
        double ratio = window.backingScaleFactor;
        uint32_t width = (uint32_t)(512 * ratio), height = (uint32_t)(384 * ratio);
        uint32_t kind;
        void *handle;
        if (strcmp(kind_name, "metal-layer") == 0) {
            CAMetalLayer *layer = [CAMetalLayer layer];
            layer.contentsScale = ratio;
            content.layer = layer;
            content.wantsLayer = YES;
            kind = 1;
            handle = (__bridge void *)layer;
        } else {
            kind = 2;
            handle = (__bridge void *)content;
        }
        [window makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];

        BirdokuloMap *map = birdokulo_map_new_for_surface(NULL, kind, handle, NULL, width, height, ratio, 14);
        if (map == NULL) {
            host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                      birdokulo_map_error_text(NULL));
            host_archive_close(&archive);
            return 1;
        }
        host_logf("surface: %s, %u x %u at ratio %.1f", kind_name, width, height, ratio);
        // Let AppKit show the window first: wgpu skips frames of an occluded window (a hidden one too), and such a
        // frame is reported as busy (birdokulo_map_present returns 1).
        for (int i = 0; i < 60 && !(window.occlusionState & NSWindowOcclusionStateVisible); i++) {
            NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny
                                                untilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]
                                                   inMode:NSDefaultRunLoopMode
                                                  dequeue:YES];
            if (event != nil) [NSApp sendEvent:event];
        }
        host_logf("window visible: %s", (window.occlusionState & NSWindowOcclusionStateVisible) ? "yes" : "no");
        int failed = host_run(map, &archive, view);
        birdokulo_map_free(map);
        host_archive_close(&archive);
        [window close];
        return failed;
    }
}
