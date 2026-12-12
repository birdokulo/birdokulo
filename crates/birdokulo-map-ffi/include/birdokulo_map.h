// SPDX-License-Identifier: MIT
// C ABI of the birdokulo map engine (crates/birdokulo-map-ffi/src/lib.rs). One thread at a time per map; returned pointers stay
// valid until the next call on the same map.
#ifndef BIRDOKULO_MAP_H
#define BIRDOKULO_MAP_H

#include <stddef.h>
#include <stdint.h>

typedef struct BirdokuloMap BirdokuloMap;

BirdokuloMap *birdokulo_map_new(uint32_t width, uint32_t height, double pixel_ratio, uint8_t max_zoom);
void birdokulo_map_free(BirdokuloMap *map);
const char *birdokulo_map_adapter(BirdokuloMap *map);
const char *birdokulo_map_attribution(void);
void birdokulo_map_resize(BirdokuloMap *map, uint32_t width, uint32_t height, double pixel_ratio);
void birdokulo_map_set_view(BirdokuloMap *map, double lon, double lat, double zoom);
double birdokulo_map_view(BirdokuloMap *map, uint32_t what); // 0 lon, 1 lat, 2 zoom, 3 pitch, 4 bearing
void birdokulo_map_set_orientation(BirdokuloMap *map, double pitch, double bearing); // degrees; pitch 0..60
void birdokulo_map_rotate_tilt(BirdokuloMap *map, double bearing, double pitch);   // by degrees
const char *birdokulo_map_attribution_now(BirdokuloMap *map); // of the last frame; valid until the next call
// Label layers: 1 places, 2 street names, 4 water names, 8 stations and points of interest, 16 house numbers.
uint32_t birdokulo_map_set_label_mask(BirdokuloMap *map, uint32_t mask); // returns the mask in effect
void birdokulo_map_set_bounds(BirdokuloMap *map, double west, double south, double east, double north);
void birdokulo_map_pan(BirdokuloMap *map, double dx, double dy);
void birdokulo_map_zoom_around(BirdokuloMap *map, double delta, double x, double y);
void birdokulo_map_set_marker(BirdokuloMap *map, int32_t show, double lon, double lat);
void birdokulo_map_set_data_colours(BirdokuloMap *map, float mix); // 0: style colours only, 1: data colours (default)
double birdokulo_map_set_terrain(BirdokuloMap *map, double exaggeration); // 0 flat, 1 true heights (default), max 10
int32_t birdokulo_map_set_footprints(BirdokuloMap *map, int32_t on); // 2D: 1 flat footprints, flat terrain; 0 3D (default)
const uint32_t *birdokulo_map_requests(BirdokuloMap *map); // n, then n × (z, x, y)
uint8_t *birdokulo_map_staging(BirdokuloMap *map, size_t len);
int32_t birdokulo_map_tile_loaded(BirdokuloMap *map, uint32_t z, uint32_t x, uint32_t y, size_t len);
void birdokulo_map_tile_missing(BirdokuloMap *map, uint32_t z, uint32_t x, uint32_t y);
int32_t birdokulo_map_needs_redraw(BirdokuloMap *map);
const uint8_t *birdokulo_map_render(BirdokuloMap *map); // RGBA, width × height × 4
double birdokulo_map_stat(BirdokuloMap *map, uint32_t what); // 0 frame ms, 1 CPU ms, 2 tiles, 3 draws, 4 triangles, 5 labels, 6 loading, 7 GPU ms


// Tile archives (.bmap): the host reads the byte ranges these name (file or HTTP range requests).
typedef struct BirdokuloArchive BirdokuloArchive;
uint32_t birdokulo_archive_first_fetch(void); // bytes to read from the start for birdokulo_archive_new
BirdokuloArchive *birdokulo_archive_new(const uint8_t *bytes, size_t len); // null if not an archive
void birdokulo_archive_free(BirdokuloArchive *archive);
// 0: tile at out[0], length out[1]; 1: read that directory and pass it to birdokulo_archive_add_directory first; 2: none
int32_t birdokulo_archive_lookup(const BirdokuloArchive *archive, uint8_t z, uint32_t x, uint32_t y, uint64_t *out);
void birdokulo_archive_meta(const BirdokuloArchive *archive, uint64_t *out); // offset, length of meta.json
int32_t birdokulo_archive_add_directory(BirdokuloArchive *archive, uint64_t offset, const uint8_t *bytes, size_t len);

// Themes (docs/map.md, "Styles and themes").
const char *birdokulo_map_themes(void);                         // static; lines of "id\tdisplay name"
int32_t birdokulo_map_set_theme(BirdokuloMap *map, const char *id); // built-in theme; 0 or -1 (unknown id)
int32_t birdokulo_map_load_theme(BirdokuloMap *map, const uint8_t *json, size_t len); // style JSON; 0 or -1
const char *birdokulo_map_theme_error(BirdokuloMap *map);          // why the last load failed; valid until the next call
uint32_t birdokulo_map_theme_info(BirdokuloMap *map, uint32_t what); // 0 background 0xRRGGBBAA, 1 dark (0/1)
const char *birdokulo_map_theme_text(BirdokuloMap *map, uint32_t what); // 0 id, 1 name; valid until the next call
const char *birdokulo_map_theme_json(const char *id);           // static JSON of a built-in theme, or NULL

#endif
