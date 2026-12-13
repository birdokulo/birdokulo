// SPDX-License-Identifier: AGPL-3.0-or-later
// A macOS host without an SDK: a window, the map drawing into its view through the C ABI – kind 2 (the NSView; wgpu
// puts a CAMetalLayer on it) or kind 1 (a CAMetalLayer the host makes and sets as the view's layer) – tiles from an
// archive, the frame read back from the surface and checked (../common/host.h). With `--kind iosurface` (ABI 1.4) the
// map draws into three IOSurfaces the host makes, the one drawn last is the view's layer contents (Core Animation
// shows it without a copy), and the check reads that IOSurface's pixels on the CPU.
//   host [--kind nsview|metal-layer|iosurface] [--out frame.ppm] <archive.bmap> [lon lat zoom]
// Built and run by run.sh.
#import <AppKit/AppKit.h>
#import <IOSurface/IOSurfaceRef.h>
#import <QuartzCore/CAMetalLayer.h>

#include <stdlib.h>
#include <string.h>

#include "host.h"

// Pumps AppKit's events for up to `seconds`.
static void pump(double seconds) {
    NSEvent *event;
    while ((event = [NSApp nextEventMatchingMask:NSEventMaskAny
                                       untilDate:[NSDate dateWithTimeIntervalSinceNow:seconds]
                                          inMode:NSDefaultRunLoopMode
                                         dequeue:YES]) != nil) {
        [NSApp sendEvent:event];
    }
}

// An IOSurface of width × height in 8-bit BGRA, as the map takes them.
static IOSurfaceRef make_iosurface(uint32_t width, uint32_t height) {
    NSDictionary *properties = @{
        (__bridge NSString *)kIOSurfaceWidth : @(width),
        (__bridge NSString *)kIOSurfaceHeight : @(height),
        (__bridge NSString *)kIOSurfaceBytesPerElement : @4,
        (__bridge NSString *)kIOSurfacePixelFormat : @((uint32_t)'BGRA'),
    };
    return IOSurfaceCreate((__bridge CFDictionaryRef)properties);
}

// The check with IOSurfaces (ABI 1.4): draws until the tiles are in, each frame shown as the layer's contents, then
// reads the IOSurface drawn last on the CPU – the engine's frame, with no copy in between.
static int run_iosurfaces(NSView *content, double ratio, uint32_t width, uint32_t height, host_archive *archive,
                          host_view view) {
    IOSurfaceRef surfaces[3];
    for (int i = 0; i < 3; i++) surfaces[i] = make_iosurface(width, height);
    BirdokuloMap *map = birdokulo_map_new_for_iosurfaces(NULL, (void *const *)surfaces, 3, ratio, 14);
    int failed = 1;
    CALayer *layer = [CALayer layer];
    if (map == NULL) {
        host_logf("FAIL: no map for the IOSurfaces: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
        goto done;
    }
    host_logf("surface: iosurface, 3 × %u x %u at ratio %.1f", width, height, ratio);
    if (host_start(map, archive, view) != 0) goto done;
    content.layer = layer;
    content.wantsLayer = YES;
    int shown = -1, frame = 0, quiet = 0;
    double total = 0;
    for (; frame < 240 && quiet < 3; frame++) {
        shown = birdokulo_map_present_iosurface(map);
        if (shown < 0) {
            host_logf("FAIL: present_iosurface: error %u: %s", birdokulo_map_error(map),
                      birdokulo_map_error(map) != 0 ? birdokulo_map_error_text(map) : birdokulo_map_error_text(NULL));
            goto done;
        }
        total += birdokulo_map_stat(map, 0);
        layer.contents = (__bridge id)surfaces[shown];
        pump(0.001);
        int asked = host_feed(map, archive);
        if (asked < 0) {
            host_logf("FAIL: reading the archive");
            goto done;
        }
        quiet = asked == 0 && birdokulo_map_stat(map, 6) == 0 ? quiet + 1 : 0;
    }
    host_logf("frames: %d (%.2f ms each, until the GPU was done), tiles drawn: %.0f", frame, total / frame,
              birdokulo_map_stat(map, 2));
    if (birdokulo_map_stat(map, 2) < 1) {
        host_logf("FAIL: no tiles drawn");
        goto done;
    }
    // The pixels of the surface shown, BGRA with rows of IOSurfaceGetBytesPerRow, as RGBA for the check.
    IOSurfaceRef last = surfaces[shown];
    IOSurfaceLock(last, kIOSurfaceLockReadOnly, NULL);
    const uint8_t *base = IOSurfaceGetBaseAddress(last);
    size_t row = IOSurfaceGetBytesPerRow(last);
    uint8_t *rgba = malloc((size_t)width * height * 4);
    for (uint32_t y = 0; rgba != NULL && y < height; y++) {
        for (uint32_t x = 0; x < width; x++) {
            const uint8_t *p = base + y * row + 4 * x;
            uint8_t *q = rgba + 4 * ((size_t)y * width + x);
            q[0] = p[2], q[1] = p[1], q[2] = p[0], q[3] = p[3];
        }
    }
    IOSurfaceUnlock(last, kIOSurfaceLockReadOnly, NULL);
    if (rgba == NULL) goto done;
    host_logf("read %u x %u from IOSurface %d on the CPU", width, height, shown);
    if (view.out != NULL && host_write_ppm(view.out, rgba, width, height) != 0) host_logf("cannot write %s", view.out);
    failed = host_check_pixels(rgba, width, height, birdokulo_map_theme_info(map, 0));
    free(rgba);
done:
    birdokulo_map_free(map);
    for (int i = 0; i < 3; i++) CFRelease(surfaces[i]);
    return failed;
}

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
            (strcmp(kind_name, "nsview") != 0 && strcmp(kind_name, "metal-layer") != 0 &&
             strcmp(kind_name, "iosurface") != 0)) {
            fprintf(stderr, "usage: host [--kind nsview|metal-layer|iosurface] [--out frame.ppm] <archive.bmap> "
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
        if (strcmp(kind_name, "iosurface") == 0) {
            [window makeKeyAndOrderFront:nil];
            [NSApp activateIgnoringOtherApps:YES];
            pump(0.2);
            int failed = run_iosurfaces(content, ratio, width, height, &archive, view);
            host_archive_close(&archive);
            [window close];
            return failed;
        }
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
