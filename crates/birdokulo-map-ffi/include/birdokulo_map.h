// SPDX-License-Identifier: MIT
// C ABI of the birdokulo map engine (crates/birdokulo-map-ffi/src/lib.rs). One thread at a time per map; returned pointers stay
// valid until the next call on the same map.
//
// A public interface (docs/map.md, "Using the C ABI directly"): within a major version functions are only added,
// never changed or removed; the minor version counts the additions. Compare birdokulo_map_abi_version() with the
// version you built against: same major, minor at least yours. Numbers in this header are logical pixels unless
// they say physical; angles and coordinates are degrees.
#ifndef BIRDOKULO_MAP_H
#define BIRDOKULO_MAP_H

#include <stddef.h>
#include <stdint.h>

#define BIRDOKULO_MAP_ABI_MAJOR 1
#define BIRDOKULO_MAP_ABI_MINOR 2 // 1.0: birdokulo 0.1; 1.1: 0.2 (abi_version, error, project … set_appearance); 1.2: 0.2.1

typedef struct BirdokuloMap BirdokuloMap;

uint32_t birdokulo_map_abi_version(void); // major << 16 | minor
// Null if the GPU cannot draw the map; birdokulo_map_error(NULL) and birdokulo_map_error_text(NULL) say why.
BirdokuloMap *birdokulo_map_new(uint32_t width, uint32_t height, double pixel_ratio, uint8_t max_zoom);
// 0 none, 1 no GPU adapter, 2 GPU limits too small, 3 no device, 4 device lost, 5 frame failed. With NULL: why the
// last birdokulo_map_new on this thread failed. 1–3: this GPU will not draw the map – show something else; 4–5: a
// new map may work. A map with an error draws nothing (birdokulo_map_render returns NULL).
uint32_t birdokulo_map_error(BirdokuloMap *map);
const char *birdokulo_map_error_text(BirdokuloMap *map); // valid until the next call (NULL map: on this thread)
void birdokulo_map_free(BirdokuloMap *map);
const char *birdokulo_map_adapter(BirdokuloMap *map);
const char *birdokulo_map_attribution(void);
void birdokulo_map_resize(BirdokuloMap *map, uint32_t width, uint32_t height, double pixel_ratio);
void birdokulo_map_set_view(BirdokuloMap *map, double lon, double lat, double zoom);
// 0 lon, 1 lat, 2 zoom, 3 pitch, 4 bearing, 5 lowest and 6 highest zoom allowed, 7 1 in 2D
double birdokulo_map_view(BirdokuloMap *map, uint32_t what);
uint64_t birdokulo_map_view_revision(BirdokuloMap *map); // grows with every change of the view: project again
// 2 × n doubles the library owns (for hosts without an allocator), valid until the next call: input and output below
double *birdokulo_map_points(BirdokuloMap *map, size_t n);
// n points lon, lat → x, y (out may be the input); NaN behind the camera; at the ground's height where known
size_t birdokulo_map_project(BirdokuloMap *map, const double *lon_lat, size_t n, double *out);
size_t birdokulo_map_unproject(BirdokuloMap *map, const double *xy, size_t n, double *out); // NaN above the horizon
// The box as large as it fits, padding from the edges, at the current pitch and bearing; returns the zoom
double birdokulo_map_fit_bounds(BirdokuloMap *map, double west, double south, double east, double north, double padding);
void birdokulo_map_set_zoom_range(BirdokuloMap *map, double min, double max); // within 0..22; default 2..19
// 1: flat footprints, flat terrain, straight down with north up, turning and tilting locked; 0: free, 3D
int32_t birdokulo_map_set_2d(BirdokuloMap *map, int32_t on);
void birdokulo_map_set_orientation(BirdokuloMap *map, double pitch, double bearing); // pitch 0..60; ignored in 2D
void birdokulo_map_rotate_tilt(BirdokuloMap *map, double bearing, double pitch);   // by degrees
const char *birdokulo_map_attribution_now(BirdokuloMap *map); // of the last frame; valid until the next call
// The same as data: lines of "id\tlicence\turl\ttext", OpenStreetMap first; valid until the next call
const char *birdokulo_map_sources(BirdokuloMap *map);
// meta.json of the tile set: bounds (tiles outside are not fetched), data date, sources; 0 or -1
int32_t birdokulo_map_set_meta(BirdokuloMap *map, const uint8_t *json, size_t len);
// 0 data date (ISO 8601, empty if none), 1 sources (lines as birdokulo_map_sources), 2 why set_meta failed
const char *birdokulo_map_meta_text(BirdokuloMap *map, uint32_t what);
// Label layers: 1 places, 2 street names, 4 water names, 8 stations and points of interest, 16 house numbers.
uint32_t birdokulo_map_set_label_mask(BirdokuloMap *map, uint32_t mask); // returns the mask in effect
void birdokulo_map_set_bounds(BirdokuloMap *map, double west, double south, double east, double north);
void birdokulo_map_pan(BirdokuloMap *map, double dx, double dy);
void birdokulo_map_zoom_around(BirdokuloMap *map, double delta, double x, double y);
void birdokulo_map_set_marker(BirdokuloMap *map, int32_t show, double lon, double lat);
void birdokulo_map_set_data_colours(BirdokuloMap *map, float mix); // 0: style colours only, 1: data colours (default)
double birdokulo_map_set_terrain(BirdokuloMap *map, double exaggeration); // 0 flat, 1 true heights (default), max 10
int32_t birdokulo_map_set_footprints(BirdokuloMap *map, int32_t on); // 1 flat footprints, flat terrain; 0 3D (default); camera free
const uint32_t *birdokulo_map_requests(BirdokuloMap *map); // n, then n × (z, x, y)
uint8_t *birdokulo_map_staging(BirdokuloMap *map, size_t len);
int32_t birdokulo_map_tile_loaded(BirdokuloMap *map, uint32_t z, uint32_t x, uint32_t y, size_t len);
void birdokulo_map_tile_missing(BirdokuloMap *map, uint32_t z, uint32_t x, uint32_t y);
int32_t birdokulo_map_needs_redraw(BirdokuloMap *map);
const uint8_t *birdokulo_map_render(BirdokuloMap *map); // RGBA, width × height × 4
// 0 frame ms (surface maps: CPU ms of present), 1 CPU ms, 2 tiles, 3 draws, 4 triangles, 5 labels, 6 loading, 7 GPU ms,
// 8 labels hidden by buildings or hills (1.2), 9 ms placing labels (1.2)
double birdokulo_map_stat(BirdokuloMap *map, uint32_t what);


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
int32_t birdokulo_map_set_theme(BirdokuloMap *map, const char *id); // built-in or added; 0 or -1 (unknown id)
int32_t birdokulo_map_load_theme(BirdokuloMap *map, const uint8_t *json, size_t len); // style JSON; 0 or -1
int32_t birdokulo_map_add_style(BirdokuloMap *map, const uint8_t *json, size_t len);  // to extend later, by id; 0 or -1
int32_t birdokulo_map_set_appearance(BirdokuloMap *map, int32_t dark); // the pair's member: 1 switched, 0 not, -1 error
const char *birdokulo_map_theme_error(BirdokuloMap *map);          // why the last load failed; valid until the next call
uint32_t birdokulo_map_theme_info(BirdokuloMap *map, uint32_t what); // 0 background 0xRRGGBBAA, 1 dark (0/1)
const char *birdokulo_map_theme_text(BirdokuloMap *map, uint32_t what); // 0 id, 1 name, 2/3 pair light/dark; until the next call
const char *birdokulo_map_theme_json(const char *id);           // static JSON of a built-in theme, or NULL

// 1.2 (birdokulo 0.2.1) – docs/map.md, "Embedding".
// Several maps on one GPU device.
typedef struct BirdokuloContext BirdokuloContext;
BirdokuloContext *birdokulo_map_context_new(void); // null: birdokulo_map_error(NULL) says why
void birdokulo_map_context_free(BirdokuloContext *context); // maps made in it live on
const char *birdokulo_map_context_adapter(const BirdokuloContext *context);
BirdokuloMap *birdokulo_map_new_in(const BirdokuloContext *context, uint32_t width, uint32_t height, double pixel_ratio, uint8_t max_zoom);
// Drawing into a surface the host owns (no RGBA copy). kind and handle (display where named, else NULL):
//  1 CAMetalLayer*  2 NSView*  3 UIView*  4 ANativeWindow*  5 HWND (display: HINSTANCE or NULL)
//  6 wl_surface* (display: wl_display*)  7 Xlib Window id (display: Display*)  8 XCB window id (display:
//  xcb_connection_t*)  9 SwapChainPanel  10 IDCompositionVisual*. Window ids are passed cast to a pointer.
// context may be NULL (a device of its own for this surface). The handles must outlive the map. Such a map draws
// with birdokulo_map_present; birdokulo_map_render returns NULL for it; birdokulo_map_resize reconfigures it.
BirdokuloMap *birdokulo_map_new_for_surface(const BirdokuloContext *context, uint32_t kind, void *handle, void *display,
                                            uint32_t width, uint32_t height, double pixel_ratio, uint8_t max_zoom);
int32_t birdokulo_map_present(BirdokuloMap *map); // 0 drawn, 1 surface busy or outdated (draw again), -1 error
// Gestures and flights (logical pixels, degrees, milliseconds).
void birdokulo_map_rotate_tilt_around(BirdokuloMap *map, double bearing, double pitch, double x, double y);
void birdokulo_map_fling(BirdokuloMap *map, double vx, double vy); // pointer velocity in px/s at release
// duration 0: at once; < 0: from the distance. Long moves fly along an arc. Direct camera calls cancel it.
void birdokulo_map_ease_to(BirdokuloMap *map, double lon, double lat, double zoom, double pitch, double bearing, double duration_ms);
double birdokulo_map_fit_bounds_animated(BirdokuloMap *map, double west, double south, double east, double north, double padding, double duration_ms);
void birdokulo_map_cancel_animation(BirdokuloMap *map);
int32_t birdokulo_map_is_animating(BirdokuloMap *map);
// Advances animations (from then on the host's clock rules; else each frame advances them); 1 while running
int32_t birdokulo_map_tick(BirdokuloMap *map, double dt_ms);
// Memory. 0 keeps a default (400 tiles cached, no byte limit, 160 drawn).
void birdokulo_map_set_limits(BirdokuloMap *map, uint32_t cache_tiles, double cache_mb, uint32_t max_tiles);
// 0 tiles loaded, 1 empty, 2 in flight, 3 tile bytes, 4 fixed bytes, 5 cache tiles, 6 cache bytes, 7 max tiles,
// 8 bytes of the library's buffers for the host
double birdokulo_map_memory(BirdokuloMap *map, uint32_t what);
double birdokulo_map_trim_memory(BirdokuloMap *map, uint32_t level); // 1 unused tiles, 2 everything; bytes freed
// The current view as PNG; *len bytes, valid until the next call; NULL on error
const uint8_t *birdokulo_map_screenshot_png(BirdokuloMap *map, size_t *len);
int32_t birdokulo_map_set_label_occlusion(BirdokuloMap *map, int32_t on); // 1 hide labels behind buildings/hills (default)

#endif
