// SPDX-License-Identifier: MIT
// Binding of the birdokulo map engine's C ABI (crates/birdokulo-map-ffi/include/birdokulo_map.h) with dart:ffi – no code generator,
// no packages: the surface is small, and the library owns every buffer, so Dart needs no native allocator.

@DefaultAsset('package:birdokulo_sdk/birdokulo_map_ffi')
library;

import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

part 'layers.dart';

typedef _VoidC = Void Function(Pointer<Void>);
typedef _VoidD = void Function(Pointer<Void>);

// The engine, bound by symbol: the build hook (hook/build.dart) bundles the library as this code asset.
@Native<Pointer<Void> Function(Uint32, Uint32, Double, Uint8)>(symbol: 'birdokulo_map_new')
external Pointer<Void> _mapNew(int a0, int a1, double a2, int a3);

@Native<Void Function(Pointer<Void>)>(symbol: 'birdokulo_map_free')
external void _mapFree(Pointer<Void> a0);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_adapter')
external Pointer<Uint8> _mapAdapter(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_adapter_type')
external int _mapAdapterType(Pointer<Void> a0);

@Native<Pointer<Uint8> Function()>(symbol: 'birdokulo_map_attribution')
external Pointer<Uint8> _mapAttribution();

@Native<Void Function(Pointer<Void>, Uint32, Uint32, Double)>(symbol: 'birdokulo_map_resize')
external void _mapResize(Pointer<Void> a0, int a1, int a2, double a3);

@Native<Void Function(Pointer<Void>, Double, Double, Double)>(symbol: 'birdokulo_map_set_view')
external void _mapSetView(Pointer<Void> a0, double a1, double a2, double a3);

@Native<Void Function(Pointer<Void>, Double, Double, Double, Double)>(symbol: 'birdokulo_map_set_bounds')
external void _mapSetBounds(Pointer<Void> a0, double a1, double a2, double a3, double a4);

@Native<Double Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_view')
external double _mapView(Pointer<Void> a0, int a1);

@Native<Void Function(Pointer<Void>, Double, Double)>(symbol: 'birdokulo_map_pan')
external void _mapPan(Pointer<Void> a0, double a1, double a2);

@Native<Void Function(Pointer<Void>, Double, Double, Double)>(symbol: 'birdokulo_map_zoom_around')
external void _mapZoomAround(Pointer<Void> a0, double a1, double a2, double a3);

@Native<Void Function(Pointer<Void>, Int32, Double, Double)>(symbol: 'birdokulo_map_set_marker')
external void _mapSetMarker(Pointer<Void> a0, int a1, double a2, double a3);

@Native<Pointer<Uint32> Function(Pointer<Void>)>(symbol: 'birdokulo_map_requests')
external Pointer<Uint32> _mapRequests(Pointer<Void> a0);

@Native<Pointer<Uint8> Function(Pointer<Void>, Size)>(symbol: 'birdokulo_map_staging')
external Pointer<Uint8> _mapStaging(Pointer<Void> a0, int a1);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint32, Uint32, Size)>(symbol: 'birdokulo_map_tile_loaded')
external int _mapLoaded(Pointer<Void> a0, int a1, int a2, int a3, int a4);

@Native<Void Function(Pointer<Void>, Uint32, Uint32, Uint32)>(symbol: 'birdokulo_map_tile_missing')
external void _mapMissing(Pointer<Void> a0, int a1, int a2, int a3);

// ABI 1.3 (0.2.2): 3D add-ons laid over the base.
@Native<Uint32 Function(Pointer<Void>, Pointer<Uint8>, Size)>(symbol: 'birdokulo_map_addon_add')
external int _mapAddonAdd(Pointer<Void> a0, Pointer<Uint8> a1, int a2);

@Native<Int32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_addon_remove')
external int _mapAddonRemove(Pointer<Void> a0, int a1);

@Native<Pointer<Uint32> Function(Pointer<Void>)>(symbol: 'birdokulo_map_addon_requests')
external Pointer<Uint32> _mapAddonRequests(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint32, Uint32, Uint32, Size)>(symbol: 'birdokulo_map_addon_loaded')
external int _mapAddonLoaded(Pointer<Void> a0, int a1, int a2, int a3, int a4, int a5);

@Native<Void Function(Pointer<Void>, Uint32, Uint32, Uint32, Uint32)>(symbol: 'birdokulo_map_addon_missing')
external void _mapAddonMissing(Pointer<Void> a0, int a1, int a2, int a3, int a4);

@Native<Int32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_needs_redraw')
external int _mapNeedsRedraw(Pointer<Void> a0);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_render')
external Pointer<Uint8> _mapRender(Pointer<Void> a0);

@Native<Double Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_stat')
external double _mapStat(Pointer<Void> a0, int a1);

@Native<Void Function(Pointer<Void>, Double, Double)>(symbol: 'birdokulo_map_set_orientation')
external void _mapSetOrientation(Pointer<Void> a0, double a1, double a2);

@Native<Void Function(Pointer<Void>, Double, Double)>(symbol: 'birdokulo_map_rotate_tilt')
external void _mapRotateTilt(Pointer<Void> a0, double a1, double a2);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_attribution_now')
external Pointer<Uint8> _mapAttributionNow(Pointer<Void> a0);

@Native<Pointer<Uint8> Function()>(symbol: 'birdokulo_map_themes')
external Pointer<Uint8> _mapThemes();

@Native<Int32 Function(Pointer<Void>, Pointer<Uint8>)>(symbol: 'birdokulo_map_set_theme')
external int _mapSetTheme(Pointer<Void> a0, Pointer<Uint8> a1);

@Native<Int32 Function(Pointer<Void>, Pointer<Uint8>, Size)>(symbol: 'birdokulo_map_load_theme')
external int _mapLoadTheme(Pointer<Void> a0, Pointer<Uint8> a1, int a2);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_theme_error')
external Pointer<Uint8> _mapThemeError(Pointer<Void> a0);

@Native<Uint32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_theme_info')
external int _mapThemeInfo(Pointer<Void> a0, int a1);

@Native<Pointer<Uint8> Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_theme_text')
external Pointer<Uint8> _mapThemeText(Pointer<Void> a0, int a1);

@Native<Pointer<Uint8> Function(Pointer<Uint8>)>(symbol: 'birdokulo_map_theme_json')
external Pointer<Uint8> _mapThemeJson(Pointer<Uint8> a0);

@Native<Uint32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_set_label_mask')
external int _mapSetLabelMask(Pointer<Void> a0, int a1);

@Native<Double Function(Pointer<Void>, Double)>(symbol: 'birdokulo_map_set_terrain')
external double _mapSetTerrain(Pointer<Void> a0, double a1);

@Native<Int32 Function(Pointer<Void>, Int32)>(symbol: 'birdokulo_map_set_footprints')
external int _mapSetFootprints(Pointer<Void> a0, int a1);

@Native<Uint32 Function()>(symbol: 'birdokulo_map_abi_version')
external int _mapAbiVersion();

@Native<Uint32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_error')
external int _mapError(Pointer<Void> a0);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_error_text')
external Pointer<Uint8> _mapErrorText(Pointer<Void> a0);

@Native<Uint64 Function(Pointer<Void>)>(symbol: 'birdokulo_map_view_revision')
external int _mapViewRevision(Pointer<Void> a0);

@Native<Pointer<Double> Function(Pointer<Void>, Size)>(symbol: 'birdokulo_map_points')
external Pointer<Double> _mapPoints(Pointer<Void> a0, int a1);

@Native<Size Function(Pointer<Void>, Pointer<Double>, Size, Pointer<Double>)>(symbol: 'birdokulo_map_project')
external int _mapProject(Pointer<Void> a0, Pointer<Double> a1, int a2, Pointer<Double> a3);

@Native<Size Function(Pointer<Void>, Pointer<Double>, Size, Pointer<Double>)>(symbol: 'birdokulo_map_unproject')
external int _mapUnproject(Pointer<Void> a0, Pointer<Double> a1, int a2, Pointer<Double> a3);

@Native<Double Function(Pointer<Void>, Double, Double, Double, Double, Double)>(symbol: 'birdokulo_map_fit_bounds')
external double _mapFitBounds(Pointer<Void> a0, double a1, double a2, double a3, double a4, double a5);

@Native<Void Function(Pointer<Void>, Double, Double)>(symbol: 'birdokulo_map_set_zoom_range')
external void _mapSetZoomRange(Pointer<Void> a0, double a1, double a2);

@Native<Int32 Function(Pointer<Void>, Int32)>(symbol: 'birdokulo_map_set_2d')
external int _mapSet2d(Pointer<Void> a0, int a1);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_sources')
external Pointer<Uint8> _mapSources(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>, Pointer<Uint8>, Size)>(symbol: 'birdokulo_map_set_meta')
external int _mapSetMeta(Pointer<Void> a0, Pointer<Uint8> a1, int a2);

@Native<Pointer<Uint8> Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_meta_text')
external Pointer<Uint8> _mapMetaText(Pointer<Void> a0, int a1);

@Native<Int32 Function(Pointer<Void>, Pointer<Uint8>, Size)>(symbol: 'birdokulo_map_add_style')
external int _mapAddStyle(Pointer<Void> a0, Pointer<Uint8> a1, int a2);

@Native<Int32 Function(Pointer<Void>, Int32)>(symbol: 'birdokulo_map_set_appearance')
external int _mapSetAppearance(Pointer<Void> a0, int a1);

@Native<Uint32 Function()>(symbol: 'birdokulo_archive_first_fetch')
external int _archiveFirstFetch();

@Native<Pointer<Void> Function(Pointer<Uint8>, Size)>(symbol: 'birdokulo_archive_new')
external Pointer<Void> _archiveNew(Pointer<Uint8> a0, int a1);

@Native<Void Function(Pointer<Void>)>(symbol: 'birdokulo_archive_free')
external void _archiveFree(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>, Uint8, Uint32, Uint32, Pointer<Uint64>)>(symbol: 'birdokulo_archive_lookup')
external int _archiveLookup(Pointer<Void> a0, int a1, int a2, int a3, Pointer<Uint64> a4);

@Native<Void Function(Pointer<Void>, Pointer<Uint64>)>(symbol: 'birdokulo_archive_meta')
external void _archiveMeta(Pointer<Void> a0, Pointer<Uint64> a1);

@Native<Int32 Function(Pointer<Void>, Uint64, Pointer<Uint8>, Size)>(symbol: 'birdokulo_archive_add_directory')
external int _archiveAddDirectory(Pointer<Void> a0, int a1, Pointer<Uint8> a2, int a3);

// C ABI 1.2 (birdokulo 0.2.1).
@Native<Pointer<Void> Function()>(symbol: 'birdokulo_map_context_new')
external Pointer<Void> _contextNew();

@Native<Void Function(Pointer<Void>)>(symbol: 'birdokulo_map_context_free')
external void _contextFree(Pointer<Void> a0);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_context_adapter')
external Pointer<Uint8> _contextAdapter(Pointer<Void> a0);

@Native<Pointer<Void> Function(Pointer<Void>, Uint32, Uint32, Double, Uint8)>(symbol: 'birdokulo_map_new_in')
external Pointer<Void> _mapNewIn(Pointer<Void> a0, int a1, int a2, double a3, int a4);

@Native<Pointer<Void> Function(Pointer<Void>, Uint32, Pointer<Void>, Pointer<Void>, Uint32, Uint32, Double, Uint8)>(
  symbol: 'birdokulo_map_new_for_surface',
)
external Pointer<Void> _mapNewForSurface(
  Pointer<Void> a0,
  int a1,
  Pointer<Void> a2,
  Pointer<Void> a3,
  int a4,
  int a5,
  double a6,
  int a7,
);

@Native<Int32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_present')
external int _mapPresent(Pointer<Void> a0);

@Native<Void Function(Pointer<Void>, Double, Double, Double, Double)>(symbol: 'birdokulo_map_rotate_tilt_around')
external void _mapRotateTiltAround(Pointer<Void> a0, double a1, double a2, double a3, double a4);

@Native<Void Function(Pointer<Void>, Double, Double)>(symbol: 'birdokulo_map_fling')
external void _mapFling(Pointer<Void> a0, double a1, double a2);

@Native<Void Function(Pointer<Void>, Double, Double, Double, Double, Double, Double)>(symbol: 'birdokulo_map_ease_to')
external void _mapEaseTo(Pointer<Void> a0, double a1, double a2, double a3, double a4, double a5, double a6);

@Native<Double Function(Pointer<Void>, Double, Double, Double, Double, Double, Double)>(
  symbol: 'birdokulo_map_fit_bounds_animated',
)
external double _mapFitBoundsAnimated(
  Pointer<Void> a0,
  double a1,
  double a2,
  double a3,
  double a4,
  double a5,
  double a6,
);

@Native<Void Function(Pointer<Void>)>(symbol: 'birdokulo_map_cancel_animation')
external void _mapCancelAnimation(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_is_animating')
external int _mapIsAnimating(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_is_moving')
external int _mapIsMoving(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>, Double)>(symbol: 'birdokulo_map_tick')
external int _mapTick(Pointer<Void> a0, double a1);

@Native<Void Function(Pointer<Void>, Uint32, Double, Uint32)>(symbol: 'birdokulo_map_set_limits')
external void _mapSetLimits(Pointer<Void> a0, int a1, double a2, int a3);

@Native<Double Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_memory')
external double _mapMemory(Pointer<Void> a0, int a1);

@Native<Double Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_trim_memory')
external double _mapTrimMemory(Pointer<Void> a0, int a1);

@Native<Pointer<Uint8> Function(Pointer<Void>, Pointer<Size>)>(symbol: 'birdokulo_map_screenshot_png')
external Pointer<Uint8> _mapScreenshotPng(Pointer<Void> a0, Pointer<Size> a1);

@Native<Int32 Function(Pointer<Void>, Int32)>(symbol: 'birdokulo_map_set_label_occlusion')
external int _mapSetLabelOcclusion(Pointer<Void> a0, int a1);

// C ABI 1.5 (birdokulo 0.2.6).
@Native<Double Function(Pointer<Void>, Double)>(symbol: 'birdokulo_map_set_label_fade')
external double _mapSetLabelFade(Pointer<Void> a0, double a1);

// C ABI 1.3 (birdokulo 0.2.2).
@Native<Pointer<Uint8> Function(Pointer<Void>, Pointer<Uint32>, Pointer<Uint32>)>(symbol: 'birdokulo_map_present_read')
external Pointer<Uint8> _mapPresentRead(Pointer<Void> a0, Pointer<Uint32> a1, Pointer<Uint32> a2);

// ABI 1.4: IOSurfaces (iOS, macOS).
@Native<Pointer<Void> Function(Pointer<Void>, Pointer<Pointer<Void>>, Uint32, Double, Uint8)>(
    symbol: 'birdokulo_map_new_for_iosurfaces')
external Pointer<Void> _mapNewForIOSurfaces(Pointer<Void> a0, Pointer<Pointer<Void>> a1, int a2, double a3, int a4);

@Native<Int32 Function(Pointer<Void>, Pointer<Pointer<Void>>, Uint32, Double)>(symbol: 'birdokulo_map_set_iosurfaces')
external int _mapSetIOSurfaces(Pointer<Void> a0, Pointer<Pointer<Void>> a1, int a2, double a3);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Void>, Pointer<Void>)>(symbol: 'birdokulo_map_set_surface')
external int _mapSetSurface(Pointer<Void> a0, int a1, Pointer<Void> a2, Pointer<Void> a3);

@Native<Int32 Function(Pointer<Void>)>(symbol: 'birdokulo_map_present_iosurface')
external int _mapPresentIOSurface(Pointer<Void> a0);


String _cString(Pointer<Uint8> p) {
  if (p.address == 0) return '';
  var n = 0;
  while (p[n] != 0) {
    n++;
  }
  return utf8.decode(p.asTypedList(n));
}

/// Why the map cannot draw, as the engine says (codes as in the C ABI).
enum MapErrorKind {
  /// No GPU adapter.
  noAdapter,
  /// The GPU offers less than the engine needs; the message names the limit.
  limits,
  /// The GPU would not create a device.
  device,
  /// The device was lost while the map ran: the map draws nothing more; a new one may work.
  deviceLost,
  /// A frame could not be drawn or read back.
  frame,
}

/// Why the map cannot draw. With [permanent] set (no adapter, limits, device) this GPU will not draw the map: show
/// something else (a static image, a list) instead of trying again – docs/map.md, "When the GPU cannot draw".
class MapError implements Exception {
  final MapErrorKind kind;
  /// 1 no adapter … 5 frame, as `birdokulo_map_error` returns it.
  final int code;
  final String message;

  const MapError(this.kind, this.code, this.message);

  bool get permanent => kind == MapErrorKind.noAdapter || kind == MapErrorKind.limits || kind == MapErrorKind.device;

  static MapError? _of(int code, String message) =>
      code >= 1 && code <= MapErrorKind.values.length ? MapError(MapErrorKind.values[code - 1], code, message) : null;

  @override
  String toString() => 'MapError(${kind.name}): $message';
}

/// A source of the map's data, for the attribution: a stable id (`osm`, `lod2-by` …), its licence (an SPDX id where
/// there is one; empty where the terms are still to be checked), a link (OpenStreetMap: its copyright page; others:
/// the licence text) and the text to show.
class MapSource {
  final String id;
  final String licence;
  final String url;
  final String text;

  const MapSource(this.id, this.licence, this.url, this.text);

  static List<MapSource> _lines(String lines) => [
        for (final line in lines.split('\n'))
          if (line.isNotEmpty)
            switch (line.split('\t')) {
              [final id, final licence, final url, final text] => MapSource(id, licence, url, text),
              final parts => MapSource(parts.first, '', '', ''),
            },
      ];

  @override
  String toString() => text.isEmpty ? id : text;
}

/// The engine: one map, drawn offscreen by the Rust core.
class MapEngine {

  Pointer<Void> _map;
  int width;
  int height;

  MapEngine._(this._map, this.width, this.height);

  /// The C ABI version this binding is written for; [create] refuses a library of another major version or an
  /// older minor one.
  static const abiMajor = 1, abiMinor = 6;

  /// The library's C ABI version as (major, minor).
  static (int, int) get abiVersion {
    final v = _mapAbiVersion();
    return (v >> 16, v & 0xffff);
  }

  static void _checkAbi() {
    final (major, minor) = abiVersion;
    if (major != abiMajor || minor < abiMinor) {
      throw MapError(
        MapErrorKind.device,
        3,
        'the native library has C ABI $major.$minor, this package needs $abiMajor.$abiMinor',
      );
    }
  }

  static MapEngine _made(Pointer<Void> p, int width, int height) {
    if (p.address != 0) return MapEngine._(p, width, height);
    final none = Pointer<Void>.fromAddress(0);
    throw MapError._of(_mapError(none), _cString(_mapErrorText(none))) ??
        const MapError(MapErrorKind.noAdapter, 1, 'no GPU adapter');
  }

  /// A map of `width` × `height` physical pixels. Throws a [MapError] if the GPU cannot draw it.
  static MapEngine create(int width, int height, double pixelRatio, {int maxZoom = 14}) {
    _checkAbi();
    return _made(_mapNew(width, height, pixelRatio, maxZoom), width, height);
  }

  /// Like [create], on the context's GPU device (shared with its other maps; docs/map.md, "Several maps on one
  /// device").
  static MapEngine createIn(MapContext context, int width, int height, double pixelRatio, {int maxZoom = 14}) {
    _checkAbi();
    return _made(_mapNewIn(context._context, width, height, pixelRatio, maxZoom), width, height);
  }

  /// A map that draws straight into a surface the host owns – `kind` and `handle` (and `display` where the
  /// platform needs one) as in the C ABI (`birdokulo_map_new_for_surface`, docs/map.md "Drawing into a surface"):
  /// 1 CAMetalLayer, 2 NSView, 3 UIView, 4 ANativeWindow, 5 HWND, 6 Wayland, 7 Xlib, 8 XCB, 9 ISwapChainPanelNative
  /// (of a SwapChainPanel), 10 IDCompositionVisual. Draw with [present]; [render] returns null for such a map.
  static MapEngine createForSurface(
    int kind,
    Pointer<Void> handle,
    int width,
    int height,
    double pixelRatio, {
    Pointer<Void>? display,
    MapContext? context,
    int maxZoom = 14,
  }) {
    _checkAbi();
    final p = _mapNewForSurface(
      context?._context ?? Pointer.fromAddress(0),
      kind,
      handle,
      display ?? Pointer.fromAddress(0),
      width,
      height,
      pixelRatio,
      maxZoom,
    );
    return _made(p, width, height);
  }

  /// Draws a frame into the surface and presents it: 0 drawn, 1 the surface was busy or outdated (draw again), -1
  /// the map cannot draw ([error]) or has no surface.
  int present() => _mapPresent(_map);

  /// Like [present], and the frame read back from the surface: RGBA, `width` × `height` physical pixels (ABI 1.3) –
  /// to check that it reached the surface. Null if the map cannot draw ([error]), the surface was busy (draw again)
  /// or cannot be read back.
  ({Uint8List rgba, int width, int height})? presentRead() {
    final size = TileArchive._malloc(8).cast<Uint32>();
    try {
      final p = _mapPresentRead(_map, size, size + 1);
      if (p.address == 0) return null;
      final (w, h) = (size[0], size[1]);
      return (rgba: Uint8List.fromList(p.asTypedList(w * h * 4)), width: w, height: h);
    } finally {
      TileArchive._freeMem(size.cast());
    }
  }

  /// The surfaces' addresses as a native array for the C ABI; freed by the caller.
  static Pointer<Pointer<Void>> _surfaceArray(List<int> surfaces) {
    final list = TileArchive._malloc(8 * surfaces.length).cast<Pointer<Void>>();
    for (var i = 0; i < surfaces.length; i++) {
      list[i] = Pointer.fromAddress(surfaces[i]);
    }
    return list;
  }

  /// A map that draws into IOSurfaces the host owns (iOS, macOS; ABI 1.4, docs/map.md "Drawing into IOSurfaces"):
  /// `surfaces` are the addresses of 1 to 8 `IOSurfaceRef`s of `width` × `height` physical pixels in 8-bit BGRA.
  /// Draw with [presentIOSurface]; [render] returns null for such a map. Throws a [MapError] if it cannot be made.
  static MapEngine createForIOSurfaces(List<int> surfaces, int width, int height, double pixelRatio,
      {MapContext? context, int maxZoom = 14}) {
    _checkAbi();
    final list = _surfaceArray(surfaces);
    try {
      final p = _mapNewForIOSurfaces(
          context?._context ?? Pointer.fromAddress(0), list, surfaces.length, pixelRatio, maxZoom);
      return _made(p, width, height);
    } finally {
      TileArchive._freeMem(list.cast());
    }
  }

  /// New IOSurfaces for a map from [createForIOSurfaces] – for a new size; false if refused (the map keeps its old
  /// ones).
  bool setIOSurfaces(List<int> surfaces, int width, int height, double pixelRatio) {
    final list = _surfaceArray(surfaces);
    try {
      if (_mapSetIOSurfaces(_map, list, surfaces.length, pixelRatio) != 0) return false;
      this.width = width;
      this.height = height;
      return true;
    } finally {
      TileArchive._freeMem(list.cast());
    }
  }

  /// Gives a map from [createForSurface] a new surface (ABI 1.4) – `kind`, `handle`, `display` as there – or, with
  /// `handle` null, lets its surface go (after the GPU is done with it; [present] returns 1 until it has a new
  /// one). The map keeps its size, tiles and settings, and draws a full frame next. False if refused.
  bool setSurface(int kind, Pointer<Void>? handle, {Pointer<Void>? display}) =>
      _mapSetSurface(_map, kind, handle ?? Pointer.fromAddress(0), display ?? Pointer.fromAddress(0)) == 0;

  /// Draws into the next IOSurface in turn and waits until the GPU is done: the index of the surface to show now,
  /// -1 if nothing was drawn ([error] says why when the map cannot draw).
  int presentIOSurface() => _mapPresentIOSurface(_map);

  /// Turns by `bearing` and tilts by `pitch` degrees around a point (logical pixels): the ground under it stays.
  void rotateTiltAround(double bearing, double pitch, double x, double y) =>
      _mapRotateTiltAround(_map, bearing, pitch, x, y);

  /// Lets the map glide on after a drag: the pointer's velocity in logical pixels per second when it was lifted.
  void fling(double vx, double vy) => _mapFling(_map, vx, vy);

  /// Moves the camera in `durationMs` (0 at once, negative: from the distance): eased, or along a fly-to arc for
  /// long moves. Left-out values stay. Any direct camera call cancels it.
  void easeTo({double? lon, double? lat, double? zoom, double? pitch, double? bearing, double durationMs = -1}) {
    final (v, o) = (view, orientation);
    _mapEaseTo(_map, lon ?? v.lon, lat ?? v.lat, zoom ?? v.zoom, pitch ?? o.pitch, bearing ?? o.bearing, durationMs);
  }

  /// [fitBounds], animated as [easeTo]; returns the zoom it ends at.
  double fitBoundsAnimated(
    double west,
    double south,
    double east,
    double north, {
    double padding = 0,
    double durationMs = -1,
  }) => _mapFitBoundsAnimated(_map, west, south, east, north, padding, durationMs);

  void cancelAnimation() => _mapCancelAnimation(_map);
  bool get isAnimating => _mapIsAnimating(_map) != 0;

  /// True while the camera moves by itself (a flight or a fling); unlike [isAnimating] false while only labels fade
  /// – the camera stands still. The host's own gestures are its to know. C ABI 1.6.
  bool get isMoving => _mapIsMoving(_map) != 0;

  /// Advances animations by `dtMs` (from then on frames no longer advance them by themselves); true while one runs.
  bool tick(double dtMs) => _mapTick(_map, dtMs) != 0;

  /// Cache and drawing limits: tiles kept (0: the default 400), megabytes for loaded tiles (0: no limit), tiles drawn
  /// at once (0: the default 160).
  void setLimits({int cacheTiles = 0, double cacheMegabytes = 0, int maxTiles = 0}) =>
      _mapSetLimits(_map, cacheTiles, cacheMegabytes, maxTiles);

  /// What the map holds (bytes are estimates from buffer sizes).
  ({int tilesLoaded, int tilesEmpty, int tilesInFlight, int tileBytes, int fixedBytes, int hostBytes}) get memory => (
    tilesLoaded: _mapMemory(_map, 0).toInt(),
    tilesEmpty: _mapMemory(_map, 1).toInt(),
    tilesInFlight: _mapMemory(_map, 2).toInt(),
    tileBytes: _mapMemory(_map, 3).toInt(),
    fixedBytes: _mapMemory(_map, 4).toInt(),
    hostBytes: _mapMemory(_map, 8).toInt(),
  );

  /// Gives memory back (on the platform's memory warning, say): 1 the tiles not on screen, 2 every tile and the
  /// library's buffers. Returns the bytes freed.
  int trimMemory(int level) => _mapTrimMemory(_map, level).toInt();

  /// The current view as a PNG file, or null on error ([error]).
  Uint8List? screenshotPng() {
    final len = TileArchive._malloc(8).cast<Size>();
    try {
      final p = _mapScreenshotPng(_map, len);
      if (p.address == 0) return null;
      return Uint8List.fromList(p.asTypedList(len.value));
    } finally {
      TileArchive._freeMem(len.cast());
    }
  }

  /// Leave out labels hidden behind buildings and hills (true, the default) or draw them anyway; returns the setting.
  bool setLabelOcclusion(bool on) => _mapSetLabelOcclusion(_map, on ? 1 : 0) != 0;

  /// Labels fade in and out over [ms] milliseconds (0: at once; default 200; C ABI 1.5) – since 0.3.0 the labels of
  /// layers and the marker too; returns the duration in effect. While they fade the map needs frames
  /// ([needsRedraw]); a jump ([setView], a resize) shows them at once.
  double setLabelFade(double ms) => _mapSetLabelFade(_map, ms);

  /// Of the last frame: labels hidden by buildings or hills, and milliseconds placing labels.
  ({int hidden, double placeMs}) get labelOcclusionStats =>
      (hidden: _mapStat(_map, 8).toInt(), placeMs: _mapStat(_map, 9));

  /// Why the map cannot draw any more (device lost, frame failed), or null.
  MapError? get error => MapError._of(_mapError(_map), _cString(_mapErrorText(_map)));

  /// Grows whenever the view changes (centre, zoom, pitch, bearing, size, the ground's height): project again.
  int get viewRevision => _mapViewRevision(_map);

  /// Points (lon, lat in degrees) to the screen (logical pixels), at the ground's height where the loaded tiles have
  /// terrain; null for a point behind the camera.
  List<(double, double)?> project(List<(double, double)> points) =>
      _points(points, (inp, n, out) => _mapProject(_map, inp, n, out));

  /// Screen points (logical pixels) to the ground under them (lon, lat); null above the horizon.
  List<(double, double)?> unproject(List<(double, double)> points) =>
      _points(points, (inp, n, out) => _mapUnproject(_map, inp, n, out));

  List<(double, double)?> _points(List<(double, double)> points, int Function(Pointer<Double>, int, Pointer<Double>) f) {
    if (points.isEmpty) return const [];
    // The library's own buffer (no allocator needed here): the points go in and come back in place.
    final buf = _mapPoints(_map, points.length);
    final view = buf.asTypedList(points.length * 2);
    for (var i = 0; i < points.length; i++) {
      view[i * 2] = points[i].$1;
      view[i * 2 + 1] = points[i].$2;
    }
    f(buf, points.length, buf);
    return [
      for (var i = 0; i < points.length; i++)
        view[i * 2].isNaN || view[i * 2 + 1].isNaN ? null : (view[i * 2], view[i * 2 + 1]),
    ];
  }

  /// Shows the box (degrees) as large as it fits, `padding` logical pixels from the edges, at the current pitch and
  /// bearing; returns the zoom.
  double fitBounds(double west, double south, double east, double north, {double padding = 0}) =>
      _mapFitBounds(_map, west, south, east, north, padding);

  /// The zoom levels allowed (within 0 to 22; default 2 to 19).
  void setZoomRange(double min, double max) => _mapSetZoomRange(_map, min, max);
  ({double min, double max}) get zoomRange => (min: _mapView(_map, 5), max: _mapView(_map, 6));

  /// 2D: footprints, flat terrain, north up, turning and tilting locked; false: free, 3D. Returns the setting.
  bool set2d(bool on) => _mapSet2d(_map, on ? 1 : 0) != 0;
  bool get is2d => _mapView(_map, 7) != 0;

  /// The sources of what the last frame showed, OpenStreetMap first.
  List<MapSource> get sources => MapSource._lines(_cString(_mapSources(_map)));

  /// Reads the tile set's meta.json: bounds (no tile outside is fetched), data date, sources. Returns null, or why
  /// it is invalid.
  String? setMeta(String json) =>
      _withBytes(utf8.encode(json), (p, n) => _mapSetMeta(_map, p, n) == 0 ? null : _cString(_mapMetaText(_map, 2)));

  /// When the tile set's data was taken (ISO 8601), if its meta.json says.
  String? get dataDate {
    final d = _cString(_mapMetaText(_map, 0));
    return d.isEmpty ? null : d;
  }

  /// The sources the tile set's meta.json names.
  List<MapSource> get metaSources => MapSource._lines(_cString(_mapMetaText(_map, 1)));

  /// Adds a style of one's own (JSON with an `id`) for later styles to extend and [setTheme] to find. Returns null,
  /// or why it is invalid.
  String? addStyle(String json) =>
      _withBytes(utf8.encode(json), (p, n) => _mapAddStyle(_map, p, n) == 0 ? null : _cString(_mapThemeError(_map)));

  /// Light or dark appearance (the platform's brightness, say): switches to that member of the current theme's
  /// pair. Returns whether the theme changed.
  bool setAppearance(bool dark) => _mapSetAppearance(_map, dark ? 1 : 0) == 1;

  /// Ids of the light and the dark member of the current theme's pair, or null.
  (String, String)? get themePair {
    final (light, dark) = (_cString(_mapThemeText(_map, 2)), _cString(_mapThemeText(_map, 3)));
    return light.isEmpty ? null : (light, dark);
  }

  static String get attribution => _cString(_mapAttribution());
  String get adapter => _cString(_mapAdapter(_map));

  /// The adapter's kind (C ABI 1.4): 0 other or unknown, 1 integrated GPU, 2 discrete GPU, 3 virtual GPU, 4 CPU – a
  /// software rasteriser that draws, but slowly (an app may prefer server-drawn raster tiles there).
  int get adapterType => _mapAdapterType(_map);

  void dispose() {
    _mapFree(_map);
    _map = Pointer.fromAddress(0);
  }

  void resize(int w, int h, double pixelRatio) {
    width = w;
    height = h;
    _mapResize(_map, w, h, pixelRatio);
  }

  void setView(double lon, double lat, double zoom) => _mapSetView(_map, lon, lat, zoom);

  /// Limits tile requests to the data's extent (west, south, east, north in degrees).
  void setBounds(double west, double south, double east, double north) => _mapSetBounds(_map, west, south, east, north);
  ({double lon, double lat, double zoom}) get view => (lon: _mapView(_map, 0), lat: _mapView(_map, 1), zoom: _mapView(_map, 2));

  /// Pitch (degrees from straight down) and bearing (degrees clockwise from north).
  ({double pitch, double bearing}) get orientation => (pitch: _mapView(_map, 3), bearing: _mapView(_map, 4));
  void setOrientation(double pitch, double bearing) => _mapSetOrientation(_map, pitch, bearing);
  void rotateTilt(double bearing, double pitch) => _mapRotateTilt(_map, bearing, pitch);
  /// Label layers: 1 places, 2 street names, 4 water names, 8 stations and points of interest, 16 house numbers,
  /// 32 stations alone (a station shows where 8 or 32 is set; since 0.3.1). Default 63, all; returns the mask in
  /// effect.
  int setLabelMask(int mask) => _mapSetLabelMask(_map, mask);
  /// Terrain exaggeration: 0 flat, 1 true heights (default), at most 10; returns the value in effect.
  double setTerrain(double exaggeration) => _mapSetTerrain(_map, exaggeration);
  /// 2D (buildings as flat footprints, terrain flat) or 3D (default); only what is drawn changes, the camera stays free.
  bool setFootprints(bool on) => _mapSetFootprints(_map, on ? 1 : 0) != 0;
  /// What the last frame showed needs naming (OpenStreetMap, LoD2 sources when their buildings are visible).
  String get attributionNow => _cString(_mapAttributionNow(_map));
  void pan(double dx, double dy) => _mapPan(_map, dx, dy);
  void zoomAround(double delta, double x, double y) => _mapZoomAround(_map, delta, x, y);
  void setMarker(double? lon, double? lat) =>
      lon == null || lat == null ? _mapSetMarker(_map, 0, 0, 0) : _mapSetMarker(_map, 1, lon, lat);

  /// Tiles to fetch now as (z, x, y).
  List<(int, int, int)> requests() {
    final p = _mapRequests(_map);
    final n = p[0];
    return [for (var i = 0; i < n; i++) (p[1 + i * 3], p[2 + i * 3], p[3 + i * 3])];
  }

  /// Hands a fetched tile to the engine; false if it is not a valid tile.
  bool tileLoaded(int z, int x, int y, Uint8List bytes) {
    final staging = _mapStaging(_map, bytes.length);
    staging.asTypedList(bytes.length).setAll(0, bytes);
    return _mapLoaded(_map, z, x, y, bytes.length) == 0;
  }

  void tileMissing(int z, int x, int y) => _mapMissing(_map, z, x, y);

  /// Lays a 3D add-on over the map (0.2.2; its meta.json with `"layer": "3d"`): its terrain replaces the base's
  /// flat ground, its buildings the base's. Returns its id; throws a [FormatException] with the reason.
  int addAddon(String metaJson) {
    final id = _withBytes(utf8.encode(metaJson), (p, n) => _mapAddonAdd(_map, p, n));
    if (id == 0) throw FormatException(_cString(_mapMetaText(_map, 2)));
    return id;
  }

  /// Removes an add-on; false if there is none of that id.
  bool removeAddon(int id) => _mapAddonRemove(_map, id) == 1;

  /// Add-on tiles to fetch now as (add-on, z, x, y); a base tile is drawn once these are answered.
  List<(int, int, int, int)> addonRequests() {
    final p = _mapAddonRequests(_map);
    final n = p[0];
    return [for (var i = 0; i < n; i++) (p[1 + i * 4], p[2 + i * 4], p[3 + i * 4], p[4 + i * 4])];
  }

  /// Hands a fetched add-on tile to the engine; false if the tile it completes could not be put together.
  bool addonLoaded(int addon, int z, int x, int y, Uint8List bytes) {
    final staging = _mapStaging(_map, bytes.length);
    staging.asTypedList(bytes.length).setAll(0, bytes);
    return _mapAddonLoaded(_map, addon, z, x, y, bytes.length) == 0;
  }

  void addonMissing(int addon, int z, int x, int y) => _mapAddonMissing(_map, addon, z, x, y);
  bool get needsRedraw => _mapNeedsRedraw(_map) != 0;
  bool get loading => _mapStat(_map, 6) != 0;

  /// Draws a frame; the pixels (RGBA) are copied, so they stay valid.
  Uint8List? render() {
    final p = _mapRender(_map);
    if (p.address == 0) return null;
    return Uint8List.fromList(p.asTypedList(width * height * 4));
  }

  /// The built-in themes as (id, display name).
  static List<(String, String)> get themes => [
    for (final line in _cString(_mapThemes()).split('\n'))
      if (line.contains('\t')) (line.split('\t')[0], line.split('\t')[1]),
  ];

  /// Switches to a built-in theme or a style added with [addStyle]; false if there is no such id.
  bool setTheme(String id) => _withBytes(utf8.encode(id), terminate: true, (p, _) => _mapSetTheme(_map, p) == 0);

  /// Loads a style (JSON, format in docs/map.md; `extends` may name a style added before) and switches to it.
  /// Returns null, or why the style is invalid (the map then keeps its theme).
  String? loadTheme(String json) =>
      _withBytes(utf8.encode(json), (p, n) => _mapLoadTheme(_map, p, n) == 0 ? null : _cString(_mapThemeError(_map)));

  /// Background of the current theme as 0xAARRGGBB (for Flutter's Color), and whether it is dark.
  int get themeBackground {
    final rgba = _mapThemeInfo(_map, 0);
    return ((rgba & 0xff) << 24) | (rgba >> 8);
  }

  bool get themeIsDark => _mapThemeInfo(_map, 1) != 0;

  /// Id and display name of the current theme.
  String get themeId => _cString(_mapThemeText(_map, 0));
  String get themeName => _cString(_mapThemeText(_map, 1));

  /// The JSON of a built-in theme (a starting point for one's own), or null.
  String? themeJson(String id) {
    final p = _withBytes(utf8.encode(id), terminate: true, (p, _) => _mapThemeJson(p));
    return p.address == 0 ? null : _cString(p);
  }

  /// Lends the bytes to native code through the staging buffer the library owns (no allocator needed here); the
  /// staging buffer is overwritten, which is fine between tile loads.
  T _withBytes<T>(List<int> bytes, T Function(Pointer<Uint8>, int) f, {bool terminate = false}) {
    final n = bytes.length + (terminate ? 1 : 0);
    final p = _mapStaging(_map, n);
    final view = p.asTypedList(n)..setAll(0, bytes);
    if (terminate) view[bytes.length] = 0;
    return f(p, bytes.length);
  }

  ({double frameMs, double cpuMs, double gpuMs, int tiles, int drawCalls, int triangles, int labels}) get stats => (
        frameMs: _mapStat(_map, 0),
        cpuMs: _mapStat(_map, 1),
        gpuMs: _mapStat(_map, 7),
        tiles: _mapStat(_map, 2).toInt(),
        drawCalls: _mapStat(_map, 3).toInt(),
        triangles: _mapStat(_map, 4).toInt(),
        labels: _mapStat(_map, 5).toInt(),
      );
}

/// One GPU device for several maps ([MapEngine.createIn]). Maps made in it live on after [dispose].
class MapContext {
  Pointer<Void> _context;

  MapContext._(this._context);

  /// Throws a [MapError] when there is no GPU.
  static MapContext create() {
    MapEngine._checkAbi();
    final p = _contextNew();
    if (p.address != 0) return MapContext._(p);
    final none = Pointer<Void>.fromAddress(0);
    throw MapError._of(_mapError(none), _cString(_mapErrorText(none))) ??
        const MapError(MapErrorKind.noAdapter, 1, 'no GPU adapter');
  }

  String get adapter => _cString(_contextAdapter(_context));

  void dispose() {
    _contextFree(_context);
    _context = Pointer.fromAddress(0);
  }
}

typedef _MallocC = Pointer<Void> Function(Size);
typedef _MallocD = Pointer<Void> Function(int);

/// A tile archive (`.bmap`) read straight from a file: the engine's index says which byte ranges hold a tile or a
/// directory, this reads them. Buffers handed to native code come from libc's malloc (no package needed).
class TileArchive {
  static final _libc = DynamicLibrary.process();
  static final _malloc = _libc.lookupFunction<_MallocC, _MallocD>('malloc');
  static final _freeMem = _libc.lookupFunction<_VoidC, _VoidD>('free');

  final RandomAccessFile _file;
  Pointer<Void> _index;
  final Pointer<Uint64> _out;
  /// Reads run one after another on the one file handle.
  Future<void> _queue = Future.value();
  final Map<int, Future<void>> _directories = {};

  TileArchive._(this._file, this._index) : _out = _malloc(16).cast<Uint64>();

  /// Opens an archive; throws if the file is missing or not an archive.
  static Future<TileArchive> open(String path) async {
    final file = await File(path).open();
    final start = await file.read(_archiveFirstFetch());
    final index = _withNative(start, (p, n) => _archiveNew(p, n));
    if (index.address == 0) {
      await file.close();
      throw FormatException('not a tile archive: $path');
    }
    return TileArchive._(file, index);
  }

  static T _withNative<T>(Uint8List bytes, T Function(Pointer<Uint8>, int) f) {
    final p = _malloc(bytes.isEmpty ? 1 : bytes.length).cast<Uint8>();
    try {
      p.asTypedList(bytes.length).setAll(0, bytes);
      return f(p, bytes.length);
    } finally {
      _freeMem(p.cast());
    }
  }

  Future<Uint8List> _read(int offset, int length) {
    final done = _queue.then((_) async {
      await _file.setPosition(offset);
      final bytes = await _file.read(length);
      if (bytes.length != length) throw const FormatException('archive cut short');
      return bytes;
    });
    _queue = done.then((_) {}, onError: (_) {});
    return done;
  }

  /// The archive's meta.json, as text (for [MapEngine.setMeta]).
  Future<String> metaText() async {
    _archiveMeta(_index, _out);
    return utf8.decode(await _read(_out[0], _out[1]));
  }

  /// The archive's meta.json.
  Future<Map<String, dynamic>> meta() async => jsonDecode(await metaText()) as Map<String, dynamic>;

  /// The tile's bytes, or null if the archive has none.
  Future<Uint8List?> tile(int z, int x, int y) async {
    for (;;) {
      if (_index.address == 0) return null;
      final kind = _archiveLookup(_index, z, x, y, _out);
      final (offset, length) = (_out[0], _out[1]);
      if (kind == 0) return _read(offset, length);
      if (kind != 1) return null;
      await (_directories[offset] ??= _read(offset, length).then((bytes) {
        if (_index.address == 0) return;
        if (_withNative(bytes, (p, n) => _archiveAddDirectory(_index, offset, p, n)) != 0) {
          throw const FormatException('bad archive directory');
        }
      }));
    }
  }

  void close() {
    _archiveFree(_index);
    _index = Pointer.fromAddress(0);
    _freeMem(_out.cast());
    unawaited(_file.close());
  }
}
