// SPDX-License-Identifier: MIT
// Binding of the birdokulo map engine's C ABI (crates/birdokulo-map-ffi/include/birdokulo_map.h) with dart:ffi – no code generator,
// no packages: the surface is small, and the library owns every buffer, so Dart needs no native allocator.

import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

typedef _NewC = Pointer<Void> Function(Uint32, Uint32, Double, Uint8);
typedef _NewD = Pointer<Void> Function(int, int, double, int);
typedef _VoidC = Void Function(Pointer<Void>);
typedef _VoidD = void Function(Pointer<Void>);
typedef _StrC = Pointer<Uint8> Function(Pointer<Void>);
typedef _StaticStrC = Pointer<Uint8> Function();
typedef _ResizeC = Void Function(Pointer<Void>, Uint32, Uint32, Double);
typedef _ResizeD = void Function(Pointer<Void>, int, int, double);
typedef _Double3C = Void Function(Pointer<Void>, Double, Double, Double);
typedef _Double3D = void Function(Pointer<Void>, double, double, double);
typedef _Double4C = Void Function(Pointer<Void>, Double, Double, Double, Double);
typedef _Double4D = void Function(Pointer<Void>, double, double, double, double);
typedef _Double2C = Void Function(Pointer<Void>, Double, Double);
typedef _Double2D = void Function(Pointer<Void>, double, double);
typedef _GetC = Double Function(Pointer<Void>, Uint32);
typedef _GetD = double Function(Pointer<Void>, int);
typedef _MarkerC = Void Function(Pointer<Void>, Int32, Double, Double);
typedef _MarkerD = void Function(Pointer<Void>, int, double, double);
typedef _RequestsC = Pointer<Uint32> Function(Pointer<Void>);
typedef _StagingC = Pointer<Uint8> Function(Pointer<Void>, Size);
typedef _StagingD = Pointer<Uint8> Function(Pointer<Void>, int);
typedef _LoadedC = Int32 Function(Pointer<Void>, Uint32, Uint32, Uint32, Size);
typedef _LoadedD = int Function(Pointer<Void>, int, int, int, int);
typedef _MissingC = Void Function(Pointer<Void>, Uint32, Uint32, Uint32);
typedef _MissingD = void Function(Pointer<Void>, int, int, int);
typedef _MaskC = Uint32 Function(Pointer<Void>, Uint32);
typedef _MaskD = int Function(Pointer<Void>, int);
typedef _FlagC = Int32 Function(Pointer<Void>, Int32);
typedef _FlagD = int Function(Pointer<Void>, int);
typedef _TerrainC = Double Function(Pointer<Void>, Double);
typedef _TerrainD = double Function(Pointer<Void>, double);
typedef _IntC = Int32 Function(Pointer<Void>);
typedef _IntD = int Function(Pointer<Void>);
typedef _RenderC = Pointer<Uint8> Function(Pointer<Void>);
typedef _SetThemeC = Int32 Function(Pointer<Void>, Pointer<Uint8>);
typedef _SetThemeD = int Function(Pointer<Void>, Pointer<Uint8>);
typedef _LoadThemeC = Int32 Function(Pointer<Void>, Pointer<Uint8>, Size);
typedef _LoadThemeD = int Function(Pointer<Void>, Pointer<Uint8>, int);
typedef _InfoC = Uint32 Function(Pointer<Void>, Uint32);
typedef _InfoD = int Function(Pointer<Void>, int);
typedef _TextC = Pointer<Uint8> Function(Pointer<Void>, Uint32);
typedef _TextD = Pointer<Uint8> Function(Pointer<Void>, int);
typedef _JsonC = Pointer<Uint8> Function(Pointer<Uint8>);

DynamicLibrary _open() {
  final override = Platform.environment['BIRDOKULO_MAP_LIB'];
  if (override != null) return DynamicLibrary.open(override);
  if (Platform.isMacOS) {
    final exe = File(Platform.resolvedExecutable).parent.path;
    return DynamicLibrary.open('$exe/../Frameworks/libbirdokulo_map_ffi.dylib');
  }
  if (Platform.isIOS) return DynamicLibrary.process(); // linked statically
  if (Platform.isAndroid) return DynamicLibrary.open('libbirdokulo_map_ffi.so');
  if (Platform.isWindows) return DynamicLibrary.open('birdokulo_map_ffi.dll');
  return DynamicLibrary.open('libbirdokulo_map_ffi.so');
}

String _cString(Pointer<Uint8> p) {
  if (p.address == 0) return '';
  var n = 0;
  while (p[n] != 0) {
    n++;
  }
  return utf8.decode(p.asTypedList(n));
}

/// The engine: one map, drawn offscreen by the Rust core.
class MapEngine {
  static final DynamicLibrary _lib = _open();
  static final _new = _lib.lookupFunction<_NewC, _NewD>('birdokulo_map_new');
  static final _free = _lib.lookupFunction<_VoidC, _VoidD>('birdokulo_map_free');
  static final _adapter = _lib.lookupFunction<_StrC, _StrC>('birdokulo_map_adapter');
  static final _attribution = _lib.lookupFunction<_StaticStrC, _StaticStrC>('birdokulo_map_attribution');
  static final _resize = _lib.lookupFunction<_ResizeC, _ResizeD>('birdokulo_map_resize');
  static final _setView = _lib.lookupFunction<_Double3C, _Double3D>('birdokulo_map_set_view');
  static final _setBounds = _lib.lookupFunction<_Double4C, _Double4D>('birdokulo_map_set_bounds');
  static final _view = _lib.lookupFunction<_GetC, _GetD>('birdokulo_map_view');
  static final _pan = _lib.lookupFunction<_Double2C, _Double2D>('birdokulo_map_pan');
  static final _zoomAround = _lib.lookupFunction<_Double3C, _Double3D>('birdokulo_map_zoom_around');
  static final _setMarker = _lib.lookupFunction<_MarkerC, _MarkerD>('birdokulo_map_set_marker');
  static final _requests = _lib.lookupFunction<_RequestsC, _RequestsC>('birdokulo_map_requests');
  static final _staging = _lib.lookupFunction<_StagingC, _StagingD>('birdokulo_map_staging');
  static final _loaded = _lib.lookupFunction<_LoadedC, _LoadedD>('birdokulo_map_tile_loaded');
  static final _missing = _lib.lookupFunction<_MissingC, _MissingD>('birdokulo_map_tile_missing');
  static final _needsRedraw = _lib.lookupFunction<_IntC, _IntD>('birdokulo_map_needs_redraw');
  static final _render = _lib.lookupFunction<_RenderC, _RenderC>('birdokulo_map_render');
  static final _stat = _lib.lookupFunction<_GetC, _GetD>('birdokulo_map_stat');
  static final _setOrientation = _lib.lookupFunction<_Double2C, _Double2D>('birdokulo_map_set_orientation');
  static final _rotateTilt = _lib.lookupFunction<_Double2C, _Double2D>('birdokulo_map_rotate_tilt');
  static final _attributionNow = _lib.lookupFunction<_StrC, _StrC>('birdokulo_map_attribution_now');
  static final _themes = _lib.lookupFunction<_StaticStrC, _StaticStrC>('birdokulo_map_themes');
  static final _setTheme = _lib.lookupFunction<_SetThemeC, _SetThemeD>('birdokulo_map_set_theme');
  static final _loadTheme = _lib.lookupFunction<_LoadThemeC, _LoadThemeD>('birdokulo_map_load_theme');
  static final _themeError = _lib.lookupFunction<_StrC, _StrC>('birdokulo_map_theme_error');
  static final _themeInfo = _lib.lookupFunction<_InfoC, _InfoD>('birdokulo_map_theme_info');
  static final _themeText = _lib.lookupFunction<_TextC, _TextD>('birdokulo_map_theme_text');
  static final _themeJson = _lib.lookupFunction<_JsonC, _JsonC>('birdokulo_map_theme_json');
  static final _setLabelMask = _lib.lookupFunction<_MaskC, _MaskD>('birdokulo_map_set_label_mask');
  static final _setTerrain = _lib.lookupFunction<_TerrainC, _TerrainD>('birdokulo_map_set_terrain');
  static final _setFootprints = _lib.lookupFunction<_FlagC, _FlagD>('birdokulo_map_set_footprints');

  Pointer<Void> _map;
  int width;
  int height;

  MapEngine._(this._map, this.width, this.height);

  /// Null if there is no GPU.
  static MapEngine? create(int width, int height, double pixelRatio, {int maxZoom = 14}) {
    final p = _new(width, height, pixelRatio, maxZoom);
    return p.address == 0 ? null : MapEngine._(p, width, height);
  }

  static String get attribution => _cString(_attribution());
  String get adapter => _cString(_adapter(_map));

  void dispose() {
    _free(_map);
    _map = Pointer.fromAddress(0);
  }

  void resize(int w, int h, double pixelRatio) {
    width = w;
    height = h;
    _resize(_map, w, h, pixelRatio);
  }

  void setView(double lon, double lat, double zoom) => _setView(_map, lon, lat, zoom);

  /// Limits tile requests to the data's extent (west, south, east, north in degrees).
  void setBounds(double west, double south, double east, double north) => _setBounds(_map, west, south, east, north);
  ({double lon, double lat, double zoom}) get view => (lon: _view(_map, 0), lat: _view(_map, 1), zoom: _view(_map, 2));

  /// Pitch (degrees from straight down) and bearing (degrees clockwise from north).
  ({double pitch, double bearing}) get orientation => (pitch: _view(_map, 3), bearing: _view(_map, 4));
  void setOrientation(double pitch, double bearing) => _setOrientation(_map, pitch, bearing);
  void rotateTilt(double bearing, double pitch) => _rotateTilt(_map, bearing, pitch);
  /// Label layers: 1 places, 2 street names, 4 water names, 8 stations and points of interest, 16 house numbers.
  int setLabelMask(int mask) => _setLabelMask(_map, mask);
  /// Terrain exaggeration: 0 flat, 1 true heights (default), at most 10; returns the value in effect.
  double setTerrain(double exaggeration) => _setTerrain(_map, exaggeration);
  /// 2D (buildings as flat footprints, terrain flat) or 3D (default); only what is drawn changes, the camera stays free.
  bool setFootprints(bool on) => _setFootprints(_map, on ? 1 : 0) != 0;
  /// What the last frame showed needs naming (OpenStreetMap, LoD2 sources when their buildings are visible).
  String get attributionNow => _cString(_attributionNow(_map));
  void pan(double dx, double dy) => _pan(_map, dx, dy);
  void zoomAround(double delta, double x, double y) => _zoomAround(_map, delta, x, y);
  void setMarker(double? lon, double? lat) =>
      lon == null || lat == null ? _setMarker(_map, 0, 0, 0) : _setMarker(_map, 1, lon, lat);

  /// Tiles to fetch now as (z, x, y).
  List<(int, int, int)> requests() {
    final p = _requests(_map);
    final n = p[0];
    return [for (var i = 0; i < n; i++) (p[1 + i * 3], p[2 + i * 3], p[3 + i * 3])];
  }

  /// Hands a fetched tile to the engine; false if it is not a valid tile.
  bool tileLoaded(int z, int x, int y, Uint8List bytes) {
    final staging = _staging(_map, bytes.length);
    staging.asTypedList(bytes.length).setAll(0, bytes);
    return _loaded(_map, z, x, y, bytes.length) == 0;
  }

  void tileMissing(int z, int x, int y) => _missing(_map, z, x, y);
  bool get needsRedraw => _needsRedraw(_map) != 0;
  bool get loading => _stat(_map, 6) != 0;

  /// Draws a frame; the pixels (RGBA) are copied, so they stay valid.
  Uint8List? render() {
    final p = _render(_map);
    if (p.address == 0) return null;
    return Uint8List.fromList(p.asTypedList(width * height * 4));
  }

  /// The built-in themes as (id, display name).
  static List<(String, String)> get themes => [
    for (final line in _cString(_themes()).split('\n'))
      if (line.contains('\t')) (line.split('\t')[0], line.split('\t')[1]),
  ];

  /// Switches to a built-in theme; false if there is no such id.
  bool setTheme(String id) => _withBytes(utf8.encode(id), terminate: true, (p, _) => _setTheme(_map, p) == 0);

  /// Loads a style (JSON, format in docs/map.md) and switches to it. Returns null, or why the
  /// style is invalid (the map then keeps its theme).
  String? loadTheme(String json) =>
      _withBytes(utf8.encode(json), (p, n) => _loadTheme(_map, p, n) == 0 ? null : _cString(_themeError(_map)));

  /// Background of the current theme as 0xAARRGGBB (for Flutter's Color), and whether it is dark.
  int get themeBackground {
    final rgba = _themeInfo(_map, 0);
    return ((rgba & 0xff) << 24) | (rgba >> 8);
  }

  bool get themeIsDark => _themeInfo(_map, 1) != 0;

  /// Id and display name of the current theme.
  String get themeId => _cString(_themeText(_map, 0));
  String get themeName => _cString(_themeText(_map, 1));

  /// The JSON of a built-in theme (a starting point for one's own), or null.
  String? themeJson(String id) {
    final p = _withBytes(utf8.encode(id), terminate: true, (p, _) => _themeJson(p));
    return p.address == 0 ? null : _cString(p);
  }

  /// Lends the bytes to native code through the staging buffer the library owns (no allocator needed here); the
  /// staging buffer is overwritten, which is fine between tile loads.
  T _withBytes<T>(List<int> bytes, T Function(Pointer<Uint8>, int) f, {bool terminate = false}) {
    final n = bytes.length + (terminate ? 1 : 0);
    final p = _staging(_map, n);
    final view = p.asTypedList(n)..setAll(0, bytes);
    if (terminate) view[bytes.length] = 0;
    return f(p, bytes.length);
  }

  ({double frameMs, double cpuMs, double gpuMs, int tiles, int drawCalls, int triangles, int labels}) get stats => (
        frameMs: _stat(_map, 0),
        cpuMs: _stat(_map, 1),
        gpuMs: _stat(_map, 7),
        tiles: _stat(_map, 2).toInt(),
        drawCalls: _stat(_map, 3).toInt(),
        triangles: _stat(_map, 4).toInt(),
        labels: _stat(_map, 5).toInt(),
      );
}

typedef _MallocC = Pointer<Void> Function(Size);
typedef _MallocD = Pointer<Void> Function(int);
typedef _ArchiveNewC = Pointer<Void> Function(Pointer<Uint8>, Size);
typedef _ArchiveNewD = Pointer<Void> Function(Pointer<Uint8>, int);
typedef _FirstFetchC = Uint32 Function();
typedef _FirstFetchD = int Function();
typedef _LookupC = Int32 Function(Pointer<Void>, Uint8, Uint32, Uint32, Pointer<Uint64>);
typedef _LookupD = int Function(Pointer<Void>, int, int, int, Pointer<Uint64>);
typedef _MetaC = Void Function(Pointer<Void>, Pointer<Uint64>);
typedef _MetaD = void Function(Pointer<Void>, Pointer<Uint64>);
typedef _AddDirC = Int32 Function(Pointer<Void>, Uint64, Pointer<Uint8>, Size);
typedef _AddDirD = int Function(Pointer<Void>, int, Pointer<Uint8>, int);

/// A tile archive (`.bmap`) read straight from a file: the engine's index says which byte ranges hold a tile or a
/// directory, this reads them. Buffers handed to native code come from libc's malloc (no package needed).
class TileArchive {
  static final DynamicLibrary _lib = MapEngine._lib;
  static final _libc = DynamicLibrary.process();
  static final _malloc = _libc.lookupFunction<_MallocC, _MallocD>('malloc');
  static final _freeMem = _libc.lookupFunction<_VoidC, _VoidD>('free');
  static final _firstFetch = _lib.lookupFunction<_FirstFetchC, _FirstFetchD>('birdokulo_archive_first_fetch');
  static final _new = _lib.lookupFunction<_ArchiveNewC, _ArchiveNewD>('birdokulo_archive_new');
  static final _free = _lib.lookupFunction<_VoidC, _VoidD>('birdokulo_archive_free');
  static final _lookup = _lib.lookupFunction<_LookupC, _LookupD>('birdokulo_archive_lookup');
  static final _meta = _lib.lookupFunction<_MetaC, _MetaD>('birdokulo_archive_meta');
  static final _addDirectory = _lib.lookupFunction<_AddDirC, _AddDirD>('birdokulo_archive_add_directory');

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
    final start = await file.read(_firstFetch());
    final index = _withNative(start, (p, n) => _new(p, n));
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

  /// The archive's meta.json.
  Future<Map<String, dynamic>> meta() async {
    _meta(_index, _out);
    final bytes = await _read(_out[0], _out[1]);
    return jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
  }

  /// The tile's bytes, or null if the archive has none.
  Future<Uint8List?> tile(int z, int x, int y) async {
    for (;;) {
      if (_index.address == 0) return null;
      final kind = _lookup(_index, z, x, y, _out);
      final (offset, length) = (_out[0], _out[1]);
      if (kind == 0) return _read(offset, length);
      if (kind != 1) return null;
      await (_directories[offset] ??= _read(offset, length).then((bytes) {
        if (_index.address == 0) return;
        if (_withNative(bytes, (p, n) => _addDirectory(_index, offset, p, n)) != 0) {
          throw const FormatException('bad archive directory');
        }
      }));
    }
  }

  void close() {
    _free(_index);
    _index = Pointer.fromAddress(0);
    _freeMem(_out.cast());
    unawaited(_file.close());
  }
}
