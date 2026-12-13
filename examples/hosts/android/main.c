// SPDX-License-Identifier: AGPL-3.0-or-later
// An Android host without an SDK and without Java: a NativeActivity whose window (an ANativeWindow, kind 4) the map
// draws into through the C ABI, tiles from the archive in the APK's assets, the frame read back from the surface and
// checked (../common/host.h). Results go to the log under the tag birdokulo-host ("PASS" or "FAIL: …"); the frame
// read back is written to files/frame.ppm. The map then stays on screen for a screenshot (run-emulator.sh).
#include <android/asset_manager.h>
#include <android/configuration.h>
#include <android/log.h>
#include <android/native_activity.h>
#include <android/native_window.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#include "host.h"

static void log_line(const char *line) {
    __android_log_print(ANDROID_LOG_INFO, "birdokulo-host", "%s", line);
}

static int asset_read(void *ctx, uint64_t offset, void *buf, size_t len) {
    AAsset *asset = ctx;
    if (AAsset_seek64(asset, (off64_t)offset, SEEK_SET) != (off64_t)offset) return -1;
    size_t got = 0;
    while (got < len) {
        int n = AAsset_read(asset, (char *)buf + got, len - got);
        if (n <= 0) return -1;
        got += (size_t)n;
    }
    return 0;
}

typedef struct {
    ANativeActivity *activity;
    ANativeWindow *window;
    BirdokuloMap *map;
    pthread_t thread;
    int started;
} host_state;

static host_state state;

static void *run(void *arg) {
    host_state *s = arg;
    AAsset *asset = AAssetManager_open(s->activity->assetManager, "musterstadt.bmap", AASSET_MODE_RANDOM);
    host_archive archive;
    if (asset == NULL || host_archive_open(&archive, asset_read, asset) != 0) {
        host_logf("FAIL: no archive in the assets");
        if (asset != NULL) AAsset_close(asset);
        return NULL;
    }
    AConfiguration *config = AConfiguration_new();
    AConfiguration_fromAssetManager(config, s->activity->assetManager);
    int density = AConfiguration_getDensity(config);
    AConfiguration_delete(config);
    double ratio = density > 0 && density < ACONFIGURATION_DENSITY_ANY ? density / 160.0 : 1.0;
    uint32_t width = (uint32_t)ANativeWindow_getWidth(s->window);
    uint32_t height = (uint32_t)ANativeWindow_getHeight(s->window);
    host_logf("surface: ANativeWindow, %u x %u at ratio %.2f", width, height, ratio);
    s->map = birdokulo_map_new_for_surface(NULL, 4, s->window, NULL, width, height, ratio, 14);
    if (s->map == NULL) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
    } else {
        char out[512];
        mkdir(s->activity->internalDataPath, 0700);
        snprintf(out, sizeof out, "%s/frame.ppm", s->activity->internalDataPath);
        host_view view = host_default_view();
        view.out = out;
        host_run(s->map, &archive, view); // logs PASS or FAIL
    }
    host_archive_close(&archive);
    AAsset_close(asset);
    return NULL;
}

static void on_window_created(ANativeActivity *activity, ANativeWindow *window) {
    (void)activity;
    if (state.started) return; // one check per launch
    ANativeWindow_acquire(window);
    state.window = window;
    state.started = 1;
    pthread_create(&state.thread, NULL, run, &state);
}

static void on_window_destroyed(ANativeActivity *activity, ANativeWindow *window) {
    (void)activity;
    if (window != state.window) return;
    // The map draws into the window: wait for the check, then free both before the window goes.
    pthread_join(state.thread, NULL);
    birdokulo_map_free(state.map);
    state.map = NULL;
    ANativeWindow_release(window);
    state.window = NULL;
}

void ANativeActivity_onCreate(ANativeActivity *activity, void *saved, size_t saved_size) {
    (void)saved;
    (void)saved_size;
    host_log = log_line;
    memset(&state, 0, sizeof state);
    state.activity = activity;
    activity->callbacks->onNativeWindowCreated = on_window_created;
    activity->callbacks->onNativeWindowDestroyed = on_window_destroyed;
}
