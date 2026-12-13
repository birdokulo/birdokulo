// SPDX-License-Identifier: AGPL-3.0-or-later
// A Linux host without an SDK: a window on X11 (Xlib, kind 7, or XCB, kind 8) or a Wayland toplevel (kind 6), the map
// drawing into it through the C ABI, tiles from an archive, the frame read back from the surface and checked
// (../common/host.h). On X11 the window's content is also read back from the X server (XGetImage / xcb_get_image) and
// checked: the frame reached the window, not only the swap chain.
//   host --kind xlib|xcb|wayland [--out frame.ppm] <archive.bmap> [lon lat zoom]
// Built and run by run.sh (Xvfb and a headless weston, Mesa's lavapipe or llvmpipe).
#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <wayland-client.h>
#include <xcb/xcb.h>

#include "host.h"
#include "xdg-shell-client-protocol.h"

enum { WIDTH = 512, HEIGHT = 384 };

static int parse(int argc, char **argv, const char **kind, const char **archive, host_view *view) {
    int rest = 0;
    double numbers[3];
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--kind") == 0 && i + 1 < argc) {
            *kind = argv[++i];
        } else if (strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
            view->out = argv[++i];
        } else if (*archive == NULL) {
            *archive = argv[i];
        } else if (rest < 3) {
            numbers[rest++] = atof(argv[i]);
        }
    }
    if (rest == 3) {
        view->lon = numbers[0];
        view->lat = numbers[1];
        view->zoom = numbers[2];
    }
    return *kind != NULL && *archive != NULL && (rest == 0 || rest == 3) ? 0 : -1;
}

// Checks a 32-bit ZPixmap from the X server (24-bit depth, little-endian BGRX, as Xvfb gives it).
static int check_x_pixels(const uint8_t *bgrx, uint32_t bytes_per_line, uint32_t background) {
    uint8_t *rgba = malloc((size_t)WIDTH * HEIGHT * 4);
    if (rgba == NULL) return 1;
    for (uint32_t y = 0; y < HEIGHT; y++) {
        for (uint32_t x = 0; x < WIDTH; x++) {
            const uint8_t *p = bgrx + y * bytes_per_line + 4 * x;
            uint8_t *q = rgba + 4 * ((size_t)y * WIDTH + x);
            q[0] = p[2];
            q[1] = p[1];
            q[2] = p[0];
            q[3] = 255;
        }
    }
    host_logf("the window's content, from the X server:");
    int failed = host_check_pixels(rgba, WIDTH, HEIGHT, background);
    free(rgba);
    return failed;
}

static int run_xlib(host_archive *archive, host_view view) {
    Display *display = XOpenDisplay(NULL);
    if (display == NULL) {
        host_logf("FAIL: no X display");
        return 1;
    }
    Window window = XCreateSimpleWindow(display, DefaultRootWindow(display), 0, 0, WIDTH, HEIGHT, 0, 0, 0);
    XStoreName(display, window, "birdokulo host (Xlib)");
    XSelectInput(display, window, StructureNotifyMask);
    XMapWindow(display, window);
    for (XEvent e;;) {
        XNextEvent(display, &e);
        if (e.type == MapNotify) break;
    }
    BirdokuloMap *map =
        birdokulo_map_new_for_surface(NULL, 7, (void *)(uintptr_t)window, display, WIDTH, HEIGHT, 1.0, 14);
    int failed = 1;
    if (map == NULL) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
    } else {
        failed = host_run(map, archive, view);
        if (failed == 0 || failed == HOST_UNREADABLE) { // the X server's copy of the window is checked either way
            XSync(display, False);
            XImage *image = XGetImage(display, window, 0, 0, WIDTH, HEIGHT, AllPlanes, ZPixmap);
            if (image == NULL || image->bits_per_pixel != 32) {
                host_logf("FAIL: XGetImage gave %d bits a pixel", image == NULL ? 0 : image->bits_per_pixel);
                failed = 1;
            } else {
                failed = check_x_pixels((const uint8_t *)image->data, (uint32_t)image->bytes_per_line,
                                        birdokulo_map_theme_info(map, 0));
            }
            if (image != NULL) XDestroyImage(image);
        }
        birdokulo_map_free(map);
    }
    XDestroyWindow(display, window);
    XCloseDisplay(display);
    return failed;
}

static int run_xcb(host_archive *archive, host_view view) {
    int screen_number = 0;
    xcb_connection_t *c = xcb_connect(NULL, &screen_number);
    if (xcb_connection_has_error(c)) {
        host_logf("FAIL: no X display (XCB)");
        return 1;
    }
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(c));
    for (int i = 0; i < screen_number; i++) xcb_screen_next(&it);
    xcb_screen_t *screen = it.data;
    xcb_window_t window = xcb_generate_id(c);
    uint32_t events = XCB_EVENT_MASK_STRUCTURE_NOTIFY;
    xcb_create_window(c, XCB_COPY_FROM_PARENT, window, screen->root, 0, 0, WIDTH, HEIGHT, 0,
                      XCB_WINDOW_CLASS_INPUT_OUTPUT, screen->root_visual, XCB_CW_EVENT_MASK, &events);
    xcb_map_window(c, window);
    xcb_flush(c);
    for (xcb_generic_event_t *e; (e = xcb_wait_for_event(c)) != NULL;) {
        int mapped = (e->response_type & ~0x80) == XCB_MAP_NOTIFY;
        free(e);
        if (mapped) break;
    }
    BirdokuloMap *map = birdokulo_map_new_for_surface(NULL, 8, (void *)(uintptr_t)window, c, WIDTH, HEIGHT, 1.0, 14);
    int failed = 1;
    if (map == NULL) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
    } else {
        failed = host_run(map, archive, view);
        if (failed == 0 || failed == HOST_UNREADABLE) { // the X server's copy of the window is checked either way
            xcb_get_image_reply_t *image = xcb_get_image_reply(
                c, xcb_get_image(c, XCB_IMAGE_FORMAT_Z_PIXMAP, window, 0, 0, WIDTH, HEIGHT, UINT32_MAX), NULL);
            int len = image == NULL ? 0 : xcb_get_image_data_length(image);
            if (len < WIDTH * HEIGHT * 4) {
                host_logf("FAIL: xcb_get_image gave %d bytes", len);
                failed = 1;
            } else {
                failed = check_x_pixels(xcb_get_image_data(image), (uint32_t)len / HEIGHT,
                                        birdokulo_map_theme_info(map, 0));
            }
            free(image);
        }
        birdokulo_map_free(map);
    }
    xcb_destroy_window(c, window);
    xcb_disconnect(c);
    return failed;
}

// Wayland: a toplevel through xdg-shell; the compositor's first configure must be acked before the first frame.
typedef struct {
    struct wl_compositor *compositor;
    struct xdg_wm_base *wm_base;
    int configured;
} wayland;

static void ping(void *data, struct xdg_wm_base *wm_base, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(wm_base, serial);
}
static const struct xdg_wm_base_listener wm_base_listener = {.ping = ping};

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
    wayland *w = data;
    (void)version;
    if (strcmp(interface, wl_compositor_interface.name) == 0) {
        w->compositor = wl_registry_bind(registry, name, &wl_compositor_interface, 4);
    } else if (strcmp(interface, xdg_wm_base_interface.name) == 0) {
        w->wm_base = wl_registry_bind(registry, name, &xdg_wm_base_interface, 1);
        xdg_wm_base_add_listener(w->wm_base, &wm_base_listener, w);
    }
}
static void global_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}
static const struct wl_registry_listener registry_listener = {.global = global, .global_remove = global_remove};

static void surface_configure(void *data, struct xdg_surface *surface, uint32_t serial) {
    wayland *w = data;
    xdg_surface_ack_configure(surface, serial);
    w->configured = 1;
}
static const struct xdg_surface_listener surface_listener = {.configure = surface_configure};

static void toplevel_configure(void *data, struct xdg_toplevel *toplevel, int32_t width, int32_t height,
                               struct wl_array *states) {
    (void)data;
    (void)toplevel;
    (void)width;
    (void)height;
    (void)states;
}
static void toplevel_close(void *data, struct xdg_toplevel *toplevel) {
    (void)data;
    (void)toplevel;
}
// Designated: newer protocol versions add members (configure_bounds, wm_capabilities) the toplevel is not bound for.
static const struct xdg_toplevel_listener toplevel_listener = {
    .configure = toplevel_configure,
    .close = toplevel_close,
};

// Answers the compositor's pings between frames (the engine's swap chain has an event queue of its own).
static void dispatch(void *ctx) {
    struct wl_display *display = ctx;
    wl_display_dispatch_pending(display);
    wl_display_flush(display);
}

static int run_wayland(host_archive *archive, host_view view) {
    struct wl_display *display = wl_display_connect(NULL);
    if (display == NULL) {
        host_logf("FAIL: no Wayland display");
        return 1;
    }
    wayland w;
    memset(&w, 0, sizeof w);
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_listener, &w);
    wl_display_roundtrip(display);
    if (w.compositor == NULL || w.wm_base == NULL) {
        host_logf("FAIL: the compositor has no wl_compositor or xdg_wm_base");
        return 1;
    }
    struct wl_surface *surface = wl_compositor_create_surface(w.compositor);
    struct xdg_surface *xdg = xdg_wm_base_get_xdg_surface(w.wm_base, surface);
    xdg_surface_add_listener(xdg, &surface_listener, &w);
    struct xdg_toplevel *toplevel = xdg_surface_get_toplevel(xdg);
    xdg_toplevel_add_listener(toplevel, &toplevel_listener, &w);
    xdg_toplevel_set_title(toplevel, "birdokulo host (Wayland)");
    wl_surface_commit(surface);
    while (!w.configured && wl_display_dispatch(display) != -1) {
    }
    BirdokuloMap *map = birdokulo_map_new_for_surface(NULL, 6, surface, display, WIDTH, HEIGHT, 1.0, 14);
    int failed = 1;
    if (map == NULL) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
    } else {
        view.between_frames = dispatch;
        view.ctx = display;
        failed = host_run(map, archive, view);
        if (failed == HOST_UNREADABLE) {
            host_logf("SKIP: Wayland gives no copy of the window to check");
            failed = 77;
        }
        birdokulo_map_free(map);
    }
    xdg_toplevel_destroy(toplevel);
    xdg_surface_destroy(xdg);
    wl_surface_destroy(surface);
    wl_display_disconnect(display);
    return failed;
}

int main(int argc, char **argv) {
    const char *kind = NULL, *archive_path = NULL;
    host_view view = host_default_view();
    if (parse(argc, argv, &kind, &archive_path, &view) != 0) {
        fprintf(stderr, "usage: host --kind xlib|xcb|wayland [--out frame.ppm] <archive.bmap> [lon lat zoom]\n");
        return 2;
    }
    host_archive archive;
    if (host_archive_open_file(&archive, archive_path) != 0) return 1;
    host_logf("surface: %s, %d x %d", kind, WIDTH, HEIGHT);
    int failed;
    if (strcmp(kind, "xlib") == 0) {
        failed = run_xlib(&archive, view);
    } else if (strcmp(kind, "xcb") == 0) {
        failed = run_xcb(&archive, view);
    } else if (strcmp(kind, "wayland") == 0) {
        failed = run_wayland(&archive, view);
    } else {
        fprintf(stderr, "unknown kind %s\n", kind);
        failed = 2;
    }
    host_archive_close(&archive);
    return failed;
}
