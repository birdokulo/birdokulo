// SPDX-License-Identifier: AGPL-3.0-or-later
// What every host program here shares (docs/map.md, "Drawing into a surface"): reading a tile archive (.bmap)
// through the C ABI, feeding the map the tiles it asks for, drawing until nothing is left to load, reading the
// presented frame back from the surface (birdokulo_map_present_read, ABI 1.3) and checking it is not blank.
// Plain C99; the platform code (a window or view, its handle) lives in each host.
#ifndef BIRDOKULO_HOST_H
#define BIRDOKULO_HOST_H

#include <stddef.h>
#include <stdint.h>

#include "birdokulo_map.h"

#ifdef __cplusplus
extern "C" {
#endif

// Reads len bytes at offset into buf; 0 on success.
typedef int (*host_read_fn)(void *ctx, uint64_t offset, void *buf, size_t len);

typedef struct {
    host_read_fn read;
    void *ctx;
    BirdokuloArchive *archive;
} host_archive;

// Where to look and what to call the result.
typedef struct {
    double lon, lat, zoom;
    const char *theme; // NULL: the default
    const char *out;   // where to write the frame read back (binary PPM), or NULL
    int max_frames;    // frames to draw at most while tiles load (0: 240)
    // Called after every frame (the platform's events: Wayland pings, AppKit), or NULL.
    void (*between_frames)(void *ctx);
    void *ctx;
} host_view;

// The view of the synthetic town in tests/fixtures/map/musterstadt.osm (as scripts/render-fixtures.sh draws it).
host_view host_default_view(void);

// Where messages go (default: stderr). Android sets the log.
extern void (*host_log)(const char *line);
void host_logf(const char *format, ...);

// Opens an archive read through `read`; 0 on success.
int host_archive_open(host_archive *archive, host_read_fn read, void *ctx);
// Opens an archive file; 0 on success.
int host_archive_open_file(host_archive *archive, const char *path);
void host_archive_close(host_archive *archive);

// Gives the map the tiles it asks for from the archive; returns how many it asked for, -1 on a read error.
int host_feed(BirdokuloMap *map, host_archive *archive);

// What host_run does first: checks the ABI, sets the archive's meta.json, the theme and the view; 0 on success.
// For hosts that draw another way (the IOSurfaces of the macOS host).
int host_start(BirdokuloMap *map, host_archive *archive, host_view view);

// The whole check on a surface map: checks the ABI, sets the archive's meta.json and the view, draws until the tiles
// are in, reads the frame back from the surface, writes it (view.out) and checks that it is not blank. 0 passed,
// 1 failed (the reason is logged), HOST_UNREADABLE the frames were presented with tiles drawn, but this backend cannot
// read a surface back (wgpu's OpenGL backend) – the host checks the window another way where it can.
#define HOST_UNREADABLE 2
int host_run(BirdokuloMap *map, host_archive *archive, host_view view);

// 0 if the RGBA frame shows a map: enough pixels away from the background colour (0xRRGGBBAA) and enough distinct
// colours; the numbers are logged.
int host_check_pixels(const uint8_t *rgba, uint32_t width, uint32_t height, uint32_t background);

// Writes RGBA as a binary PPM (P6, alpha dropped); 0 on success.
int host_write_ppm(const char *path, const uint8_t *rgba, uint32_t width, uint32_t height);

#ifdef __cplusplus
}
#endif

#endif
