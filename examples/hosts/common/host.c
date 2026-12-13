// SPDX-License-Identifier: AGPL-3.0-or-later
// The shared part of the host programs (host.h).
#include "host.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void log_stderr(const char *line) {
    fprintf(stderr, "%s\n", line);
    fflush(stderr);
}

void (*host_log)(const char *line) = log_stderr;

void host_logf(const char *format, ...) {
    char line[1024];
    va_list args;
    va_start(args, format);
    vsnprintf(line, sizeof line, format, args);
    va_end(args);
    host_log(line);
}

host_view host_default_view(void) {
    host_view v;
    v.lon = 13.1025;
    v.lat = 52.1000;
    v.zoom = 15.0;
    v.theme = NULL;
    v.out = NULL;
    v.max_frames = 240;
    v.between_frames = NULL;
    v.ctx = NULL;
    return v;
}

static int file_read(void *ctx, uint64_t offset, void *buf, size_t len) {
    FILE *f = (FILE *)ctx;
    // fseek takes a long: enough for the test archives; large archives on 32-bit hosts are not a case here.
    if (fseek(f, (long)offset, SEEK_SET) != 0) return -1;
    return fread(buf, 1, len, f) == len ? 0 : -1;
}

int host_archive_open(host_archive *archive, host_read_fn read, void *ctx) {
    archive->read = read;
    archive->ctx = ctx;
    archive->archive = NULL;
    size_t want = birdokulo_archive_first_fetch();
    uint8_t *start = malloc(want);
    if (start == NULL) return -1;
    // The archive may be shorter than the first fetch: read what there is, halving until a read succeeds.
    size_t got = want;
    while (got > 0 && read(ctx, 0, start, got) != 0) got /= 2;
    if (got > 0) archive->archive = birdokulo_archive_new(start, got);
    free(start);
    if (archive->archive == NULL) {
        host_logf("not a tile archive (.bmap)");
        return -1;
    }
    return 0;
}

int host_archive_open_file(host_archive *archive, const char *path) {
    FILE *f = fopen(path, "rb");
    if (f == NULL) {
        host_logf("cannot open %s", path);
        return -1;
    }
    // A file shorter than the first fetch: read it whole.
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    size_t want = birdokulo_archive_first_fetch();
    if (size > 0 && (size_t)size < want) {
        uint8_t *all = malloc((size_t)size);
        int ok = all != NULL && file_read(f, 0, all, (size_t)size) == 0;
        archive->read = file_read;
        archive->ctx = f;
        archive->archive = ok ? birdokulo_archive_new(all, (size_t)size) : NULL;
        free(all);
        if (archive->archive == NULL) {
            host_logf("%s is not a tile archive (.bmap)", path);
            fclose(f);
            return -1;
        }
        return 0;
    }
    if (host_archive_open(archive, file_read, f) != 0) {
        fclose(f);
        return -1;
    }
    return 0;
}

void host_archive_close(host_archive *archive) {
    birdokulo_archive_free(archive->archive);
    archive->archive = NULL;
    if (archive->read == file_read && archive->ctx != NULL) fclose((FILE *)archive->ctx);
    archive->ctx = NULL;
}

// Looks a tile up, reading the leaf directory first where the archive needs it: 0 tile at out, 2 none, -1 error.
static int lookup(host_archive *a, uint32_t z, uint32_t x, uint32_t y, uint64_t out[2]) {
    for (int round = 0; round < 3; round++) {
        int32_t kind = birdokulo_archive_lookup(a->archive, (uint8_t)z, x, y, out);
        if (kind != 1) return kind == 0 || kind == 2 ? kind : -1;
        uint8_t *dir = malloc((size_t)out[1]);
        if (dir == NULL) return -1;
        int ok = a->read(a->ctx, out[0], dir, (size_t)out[1]) == 0 &&
                 birdokulo_archive_add_directory(a->archive, out[0], dir, (size_t)out[1]) == 0;
        free(dir);
        if (!ok) return -1;
    }
    return -1;
}

int host_feed(BirdokuloMap *map, host_archive *a) {
    // The request list is valid until the next call on the map: copy it first.
    const uint32_t *wanted = birdokulo_map_requests(map);
    uint32_t n = wanted == NULL ? 0 : wanted[0];
    if (n == 0) return 0;
    uint32_t *tiles = malloc(sizeof(uint32_t) * 3 * n);
    if (tiles == NULL) return -1;
    memcpy(tiles, wanted + 1, sizeof(uint32_t) * 3 * n);
    for (uint32_t i = 0; i < n; i++) {
        uint32_t z = tiles[3 * i], x = tiles[3 * i + 1], y = tiles[3 * i + 2];
        uint64_t at[2];
        int kind = lookup(a, z, x, y, at);
        if (kind == 0) {
            uint8_t *staging = birdokulo_map_staging(map, (size_t)at[1]);
            if (staging == NULL || a->read(a->ctx, at[0], staging, (size_t)at[1]) != 0) {
                free(tiles);
                return -1;
            }
            birdokulo_map_tile_loaded(map, z, x, y, (size_t)at[1]);
        } else if (kind == 2) {
            birdokulo_map_tile_missing(map, z, x, y);
        } else {
            free(tiles);
            return -1;
        }
    }
    free(tiles);
    return (int)n;
}

static void set_meta(BirdokuloMap *map, host_archive *a) {
    uint64_t at[2] = {0, 0};
    birdokulo_archive_meta(a->archive, at);
    if (at[1] == 0) return;
    uint8_t *json = malloc((size_t)at[1]);
    if (json != NULL && a->read(a->ctx, at[0], json, (size_t)at[1]) == 0 &&
        birdokulo_map_set_meta(map, json, (size_t)at[1]) != 0) {
        host_logf("meta.json not taken: %s", birdokulo_map_meta_text(map, 2));
    }
    free(json);
}

int host_start(BirdokuloMap *map, host_archive *a, host_view view) {
    uint32_t abi = birdokulo_map_abi_version();
    if (abi >> 16 != BIRDOKULO_MAP_ABI_MAJOR || (abi & 0xffff) < BIRDOKULO_MAP_ABI_MINOR) {
        host_logf("FAIL: the library has ABI %u.%u, this host needs %d.%d", abi >> 16, abi & 0xffff,
                  BIRDOKULO_MAP_ABI_MAJOR, BIRDOKULO_MAP_ABI_MINOR);
        return 1;
    }
    host_logf("adapter: %s", birdokulo_map_adapter(map));
    set_meta(map, a);
    if (view.theme != NULL && birdokulo_map_set_theme(map, view.theme) != 0) {
        host_logf("FAIL: no theme %s", view.theme);
        return 1;
    }
    birdokulo_map_set_view(map, view.lon, view.lat, view.zoom);
    return 0;
}

int host_run(BirdokuloMap *map, host_archive *a, host_view view) {
    if (host_start(map, a, view) != 0) return 1;
    int max = view.max_frames > 0 ? view.max_frames : 240;
    int frame = 0, quiet = 0, busy = 0;
    for (; frame < max && quiet < 3; frame++) {
        int32_t drawn = birdokulo_map_present(map);
        if (drawn < 0) {
            host_logf("FAIL: present: error %u: %s", birdokulo_map_error(map), birdokulo_map_error_text(map));
            return 1;
        }
        busy += drawn == 1;
        if (view.between_frames != NULL) view.between_frames(view.ctx);
        int asked = host_feed(map, a);
        if (asked < 0) {
            host_logf("FAIL: reading the archive");
            return 1;
        }
        quiet = asked == 0 && drawn == 0 && birdokulo_map_stat(map, 6) == 0 ? quiet + 1 : 0;
    }
    host_logf("frames: %d (%d busy), tiles drawn: %.0f, loaded: %.0f", frame, busy, birdokulo_map_stat(map, 2),
              birdokulo_map_memory(map, 0));
    uint32_t width = 0, height = 0;
    const uint8_t *rgba = NULL;
    for (int i = 0; i < 20 && rgba == NULL; i++) {
        rgba = birdokulo_map_present_read(map, &width, &height);
        if (rgba == NULL && (birdokulo_map_error(map) != 0 || birdokulo_map_error(NULL) != 0)) break;
    }
    if (rgba == NULL && birdokulo_map_error(map) == 0 && birdokulo_map_error(NULL) == 3 &&
        birdokulo_map_stat(map, 2) >= 1) {
        host_logf("presented, but the surface cannot be read back on this backend: %s", birdokulo_map_error_text(NULL));
        return HOST_UNREADABLE;
    }
    if (rgba == NULL) {
        if (birdokulo_map_error(map) != 0) {
            host_logf("FAIL: present_read: error %u: %s", birdokulo_map_error(map), birdokulo_map_error_text(map));
        } else {
            host_logf("FAIL: present_read: %s", birdokulo_map_error_text(NULL));
        }
        return 1;
    }
    double tiles = birdokulo_map_stat(map, 2);
    host_logf("read back %u x %u from the surface (%.2f ms)", width, height, birdokulo_map_stat(map, 0));
    if (view.out != NULL && host_write_ppm(view.out, rgba, width, height) != 0) {
        host_logf("cannot write %s", view.out);
    }
    if (tiles < 1) {
        host_logf("FAIL: no tiles drawn");
        return 1;
    }
    return host_check_pixels(rgba, width, height, birdokulo_map_theme_info(map, 0));
}

int host_check_pixels(const uint8_t *rgba, uint32_t width, uint32_t height, uint32_t background) {
    size_t n = (size_t)width * height, away = 0, colours = 0;
    if (n == 0) {
        host_logf("FAIL: an empty frame");
        return 1;
    }
    // Colours counted at 5 bits a channel.
    uint8_t *seen = calloc(32768 / 8, 1);
    if (seen == NULL) return 1;
    int br = (int)(background >> 24 & 0xff), bg = (int)(background >> 16 & 0xff), bb = (int)(background >> 8 & 0xff);
    for (size_t i = 0; i < n; i++) {
        const uint8_t *p = rgba + 4 * i;
        if (abs(p[0] - br) > 8 || abs(p[1] - bg) > 8 || abs(p[2] - bb) > 8) away++;
        unsigned key = (unsigned)(p[0] >> 3) << 10 | (unsigned)(p[1] >> 3) << 5 | (unsigned)(p[2] >> 3);
        if (!(seen[key >> 3] & 1u << (key & 7))) {
            seen[key >> 3] |= (uint8_t)(1u << (key & 7));
            colours++;
        }
    }
    free(seen);
    double share = 100.0 * (double)away / (double)n;
    host_logf("pixels away from the background #%06x: %.1f %%, distinct colours: %zu", background >> 8, share,
              colours);
    if (share < 2.0 || colours < 16) {
        host_logf("FAIL: the frame is blank");
        return 1;
    }
    host_logf("PASS");
    return 0;
}

int host_write_ppm(const char *path, const uint8_t *rgba, uint32_t width, uint32_t height) {
    FILE *f = fopen(path, "wb");
    if (f == NULL) return -1;
    fprintf(f, "P6\n%u %u\n255\n", width, height);
    for (size_t i = 0; i < (size_t)width * height; i++) fwrite(rgba + 4 * i, 1, 3, f);
    return fclose(f) == 0 ? 0 : -1;
}
