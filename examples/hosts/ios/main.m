// SPDX-License-Identifier: AGPL-3.0-or-later
// An iOS host without an SDK: one full-screen UIView, the map drawing into it through the C ABI – kind 3 (the
// UIView; wgpu puts a CAMetalLayer on it) or, with the launch argument `--kind metal-layer`, kind 1 (a CAMetalLayer
// the host adds as a sublayer) – tiles from the archive in the app bundle, the frame read back from the surface and
// checked (../common/host.h). The result goes to stderr and to tmp/host.log in the app's data container ("PASS" or
// "FAIL: …"); the app then stays on screen so that a screenshot can be taken (run-simulator.sh).
#import <QuartzCore/CAMetalLayer.h>
#import <UIKit/UIKit.h>

#include <string.h>

#include "host.h"

@interface MapViewController : UIViewController
@end

static FILE *log_file;

// stderr, and a file in the app's container that run-simulator.sh reads (simctl's own redirection of stderr is not
// to be relied on).
static void log_line(const char *line) {
    fprintf(stderr, "%s\n", line);
    if (log_file == NULL) {
        NSString *path = [NSTemporaryDirectory() stringByAppendingPathComponent:@"host.log"];
        log_file = fopen(path.fileSystemRepresentation, "w");
    }
    if (log_file != NULL) {
        fprintf(log_file, "%s\n", line);
        fflush(log_file);
    }
}

@implementation MapViewController {
    BirdokuloMap *_map;
    CAMetalLayer *_layer;
    BOOL _ran;
}

- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    if (_ran) return;
    _ran = YES;
    // Once the view is on screen and laid out.
    dispatch_async(dispatch_get_main_queue(), ^{
        [self run];
    });
}

- (void)run {
    host_log = log_line;
    NSArray<NSString *> *args = NSProcessInfo.processInfo.arguments;
    NSUInteger k = [args indexOfObject:@"--kind"];
    BOOL useLayer = k != NSNotFound && k + 1 < args.count && [args[k + 1] isEqualToString:@"metal-layer"];
    UIView *view = self.view;
    double ratio = view.traitCollection.displayScale;
    CGSize size = view.bounds.size;
    uint32_t width = (uint32_t)(size.width * ratio), height = (uint32_t)(size.height * ratio);
    uint32_t kind = 3;
    void *handle = (__bridge void *)view;
    if (useLayer) {
        _layer = [CAMetalLayer layer];
        _layer.frame = view.bounds;
        _layer.contentsScale = ratio;
        [view.layer addSublayer:_layer];
        kind = 1;
        handle = (__bridge void *)_layer;
    }
    host_logf("surface: %s, %u x %u at ratio %.1f", useLayer ? "metal-layer" : "uiview", width, height, ratio);
    NSString *path = [NSBundle.mainBundle pathForResource:@"musterstadt" ofType:@"bmap"];
    host_archive archive;
    if (path == nil || host_archive_open_file(&archive, path.fileSystemRepresentation) != 0) {
        host_logf("FAIL: no archive in the bundle");
        return;
    }
    _map = birdokulo_map_new_for_surface(NULL, kind, handle, NULL, width, height, ratio, 14);
    if (_map == NULL) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
        host_archive_close(&archive);
        return;
    }
    host_view v = host_default_view();
    NSString *out = [NSTemporaryDirectory() stringByAppendingPathComponent:@"frame.ppm"];
    v.out = out.fileSystemRepresentation;
    host_run(_map, &archive, v); // logs PASS or FAIL
    host_archive_close(&archive);
    // The map stays, so the screen keeps showing its last frame for the screenshot.
}

@end

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@end

@implementation AppDelegate
@end

// The scene life cycle (required by the SDK): one window with the map's view controller.
@interface SceneDelegate : UIResponder <UIWindowSceneDelegate>
@property(strong, nonatomic) UIWindow *window;
@end

@implementation SceneDelegate

- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)options {
    self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    self.window.rootViewController = [MapViewController new];
    [self.window makeKeyAndVisible];
}

@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass([AppDelegate class]));
    }
}
