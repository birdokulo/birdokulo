// SPDX-License-Identifier: MIT
// Host layers through the C ABI (1.2; docs/map.md, "Host layers"): the app's own points, lines, polygons and raster
// tiles, drawn, clustered and hit-tested by the engine. Input goes through the buffer the library lends
// (birdokulo_map_layer_buffer), so no allocator is needed here either.

part of 'engine.dart';

@Native<Pointer<Uint64> Function(Pointer<Void>, Size)>(symbol: 'birdokulo_map_layer_buffer')
external Pointer<Uint64> _layerBuffer(Pointer<Void> a0, int a1);

@Native<Pointer<Uint8> Function(Pointer<Void>)>(symbol: 'birdokulo_map_layer_error')
external Pointer<Uint8> _layerError(Pointer<Void> a0);

@Native<Uint32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_layer_add')
external int _layerAdd(Pointer<Void> a0, int a1);

@Native<Int32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_layer_remove')
external int _layerRemove(Pointer<Void> a0, int a1);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint32)>(symbol: 'birdokulo_map_layer_set_order')
external int _layerSetOrder(Pointer<Void> a0, int a1, int a2);

@Native<Int64 Function(Pointer<Void>, Uint32, Uint32)>(symbol: 'birdokulo_map_layer_info')
external int _layerInfo(Pointer<Void> a0, int a1, int a2);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Uint64>, Size, Pointer<Double>, Pointer<Uint32>)>(
  symbol: 'birdokulo_map_layer_set_points',
)
external int _layerSetPoints(
  Pointer<Void> a0,
  int a1,
  Pointer<Uint64> a2,
  int a3,
  Pointer<Double> a4,
  Pointer<Uint32> a5,
);

@Native<
  Int32 Function(Pointer<Void>, Uint32, Pointer<Uint64>, Size, Pointer<Uint32>, Pointer<Double>, Pointer<Uint32>)
>(symbol: 'birdokulo_map_layer_set_lines')
external int _layerSetLines(
  Pointer<Void> a0,
  int a1,
  Pointer<Uint64> a2,
  int a3,
  Pointer<Uint32> a4,
  Pointer<Double> a5,
  Pointer<Uint32> a6,
);

@Native<
  Int32 Function(
    Pointer<Void>,
    Uint32,
    Pointer<Uint64>,
    Size,
    Pointer<Uint32>,
    Pointer<Uint32>,
    Pointer<Double>,
    Pointer<Uint32>,
  )
>(symbol: 'birdokulo_map_layer_set_polygons')
external int _layerSetPolygons(
  Pointer<Void> a0,
  int a1,
  Pointer<Uint64> a2,
  int a3,
  Pointer<Uint32> a4,
  Pointer<Uint32> a5,
  Pointer<Double> a6,
  Pointer<Uint32> a7,
);

@Native<Int64 Function(Pointer<Void>, Uint32, Pointer<Uint64>, Size)>(symbol: 'birdokulo_map_layer_remove_features')
external int _layerRemoveFeatures(Pointer<Void> a0, int a1, Pointer<Uint64> a2, int a3);

@Native<Int32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_layer_clear')
external int _layerClear(Pointer<Void> a0, int a1);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Uint8>, Size)>(symbol: 'birdokulo_map_layer_set_style')
external int _layerSetStyle(Pointer<Void> a0, int a1, Pointer<Uint8> a2, int a3);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Uint32>, Size)>(symbol: 'birdokulo_map_layer_set_colors')
external int _layerSetColors(Pointer<Void> a0, int a1, Pointer<Uint32> a2, int a3);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Uint64>, Size)>(symbol: 'birdokulo_map_layer_select')
external int _layerSelect(Pointer<Void> a0, int a1, Pointer<Uint64> a2, int a3);

@Native<Int32 Function(Pointer<Void>, Uint32, Int32)>(symbol: 'birdokulo_map_layer_set_visible')
external int _layerSetVisible(Pointer<Void> a0, int a1, int a2);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Uint64>, Size, Pointer<Uint8>, Pointer<Uint32>)>(
  symbol: 'birdokulo_map_layer_set_labels',
)
external int _layerSetLabels(
  Pointer<Void> a0,
  int a1,
  Pointer<Uint64> a2,
  int a3,
  Pointer<Uint8> a4,
  Pointer<Uint32> a5,
);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint64, Double, Double)>(symbol: 'birdokulo_map_layer_move_point')
external int _layerMovePoint(Pointer<Void> a0, int a1, int a2, double a3, double a4);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint64)>(symbol: 'birdokulo_map_cluster_expansion_zoom')
external int _clusterExpansionZoom(Pointer<Void> a0, int a1, int a2);

@Native<Pointer<Uint64> Function(Pointer<Void>, Uint32, Uint64, Size)>(symbol: 'birdokulo_map_cluster_leaves')
external Pointer<Uint64> _clusterLeaves(Pointer<Void> a0, int a1, int a2, int a3);

@Native<Int32 Function(Pointer<Void>, Uint32, Pointer<Uint8>, Uint32, Uint32, Float)>(
  symbol: 'birdokulo_map_symbol_add_image',
)
external int _symbolAddImage(Pointer<Void> a0, int a1, Pointer<Uint8> a2, int a3, int a4, double a5);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint32, Float, Uint32, Uint32, Float)>(
  symbol: 'birdokulo_map_symbol_add_shape',
)
external int _symbolAddShape(Pointer<Void> a0, int a1, int a2, double a3, int a4, int a5, double a6);

@Native<Int32 Function(Pointer<Void>, Uint32)>(symbol: 'birdokulo_map_symbol_remove')
external int _symbolRemove(Pointer<Void> a0, int a1);

@Native<Uint32 Function(Pointer<Void>, Uint32, Uint32)>(symbol: 'birdokulo_map_raster_add')
external int _rasterAdd(Pointer<Void> a0, int a1, int a2);

@Native<Pointer<Uint32> Function(Pointer<Void>)>(symbol: 'birdokulo_map_raster_requests')
external Pointer<Uint32> _rasterRequests(Pointer<Void> a0);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint32, Uint32, Uint32, Pointer<Uint8>, Uint32, Uint32)>(
  symbol: 'birdokulo_map_raster_loaded',
)
external int _rasterLoaded(Pointer<Void> a0, int a1, int a2, int a3, int a4, Pointer<Uint8> a5, int a6, int a7);

@Native<Int32 Function(Pointer<Void>, Uint32, Uint32, Uint32, Uint32)>(symbol: 'birdokulo_map_raster_missing')
external int _rasterMissing(Pointer<Void> a0, int a1, int a2, int a3, int a4);

@Native<Uint32 Function(Pointer<Void>, Double, Double, Double, Uint32)>(symbol: 'birdokulo_map_pick')
external int _pick(Pointer<Void> a0, double a1, double a2, double a3, int a4);

@Native<Pointer<Uint64> Function(Pointer<Void>)>(symbol: 'birdokulo_map_pick_result')
external Pointer<Uint64> _pickResult(Pointer<Void> a0);

@Native<Double Function(Pointer<Void>)>(symbol: 'birdokulo_map_metres_per_pixel')
external double _metresPerPixel(Pointer<Void> a0);

/// What a host layer holds.
enum LayerKind { points, lines, polygons, raster }

/// The shapes of a shape symbol ([MapEngine.addShapeSymbol]).
enum SymbolShape { circle, square, triangle, diamond, pin, star, cross }

/// What a hit is.
enum HitKind { point, line, polygon, cluster }

/// A feature under the finger ([MapEngine.pick]).
class LayerHit {
  final int layer;

  /// The feature's id, or for a cluster its own id (ids are unsigned 64-bit; Dart shows those above 2^63 negative).
  final int id;
  final HitKind kind;

  /// Points in a cluster (1 for a feature).
  final int count;

  /// The zoom at which a cluster splits.
  final int? expansionZoom;

  /// Ids of up to `maxLeaves` of a cluster's points.
  final List<int> leaves;

  const LayerHit(this.layer, this.id, this.kind, this.count, this.expansionZoom, this.leaves);

  @override
  String toString() => 'LayerHit($layer, $id, ${kind.name}, $count)';
}

/// The host layers on [MapEngine]. Calls that can be refused return null on success, or why they were refused.
extension MapLayers on MapEngine {
  /// Hands arrays to native code through the lent buffer: `fill` writes them at the addresses given.
  T _lend<T>(List<int> sizes, T Function(List<int> addresses) fill) {
    // Each array starts at a word of its own (8-byte aligned).
    final offsets = <int>[];
    var words = 0;
    for (final bytes in sizes) {
      offsets.add(words);
      words += (bytes + 7) ~/ 8;
    }
    final buf = _layerBuffer(_map, words);
    return fill([for (final o in offsets) buf.address + o * 8]);
  }

  String? _status(int code) => code == 0 ? null : _cString(_layerError(_map));

  static Pointer<T> _at<T extends NativeType>(int address) => Pointer<T>.fromAddress(address);

  /// A new layer of points, lines or polygons (raster layers: [addRasterLayer]); returns its id.
  int addLayer(LayerKind kind) => _layerAdd(_map, kind.index);

  /// A raster layer whose tiles the app hands over ([rasterRequests], [rasterLoaded]); levels `minLevel` to
  /// `maxLevel`, stretched above it.
  int addRasterLayer({int minLevel = 0, int maxLevel = 19}) => _rasterAdd(_map, minLevel, maxLevel);

  bool removeLayer(int layer) => _layerRemove(_map, layer) == 1;

  /// Moves a layer to `position` in the drawing order (0: drawn first).
  bool setLayerOrder(int layer, int position) => _layerSetOrder(_map, layer, position) == 1;

  /// A layer's kind, number of features and position in the drawing order, or null for no such layer.
  ({LayerKind kind, int length, int position})? layerInfo(int layer) {
    final kind = _layerInfo(_map, layer, 0);
    if (kind < 0) return null;
    return (kind: LayerKind.values[kind], length: _layerInfo(_map, layer, 1), position: _layerInfo(_map, layer, 2));
  }

  /// Points: `lonLat` holds lon, lat per point; `tokens` (one per point, or empty) pick colour and symbol. Features
  /// with these ids are replaced.
  String? setPoints(int layer, List<int> ids, List<double> lonLat, [List<int> tokens = const []]) {
    if (lonLat.length != ids.length * 2) return 'expected ${ids.length * 2} coordinates, got ${lonLat.length}';
    if (tokens.isNotEmpty && tokens.length != ids.length) return 'expected ${ids.length} tokens';
    return _lend([ids.length * 8, lonLat.length * 8, tokens.length * 4], (a) {
      _at<Uint64>(a[0]).asTypedList(ids.length).setAll(0, ids);
      _at<Double>(a[1]).asTypedList(lonLat.length).setAll(0, lonLat);
      _at<Uint32>(a[2]).asTypedList(tokens.length).setAll(0, tokens);
      return _status(
        _layerSetPoints(
          _map,
          layer,
          _at(a[0]),
          ids.length,
          _at(a[1]),
          tokens.isEmpty ? Pointer.fromAddress(0) : _at(a[2]),
        ),
      );
    });
  }

  /// Lines: line `i` has the points `offsets[i]` to `offsets[i + 1]` (`n + 1` offsets from 0).
  String? setLines(int layer, List<int> ids, List<int> offsets, List<double> lonLat, [List<int> tokens = const []]) {
    if (offsets.length != ids.length + 1 || lonLat.length != offsets.last * 2)
      return 'offsets and coordinates do not fit';
    if (tokens.isNotEmpty && tokens.length != ids.length) return 'expected ${ids.length} tokens';
    return _lend([ids.length * 8, offsets.length * 4, lonLat.length * 8, tokens.length * 4], (a) {
      _at<Uint64>(a[0]).asTypedList(ids.length).setAll(0, ids);
      _at<Uint32>(a[1]).asTypedList(offsets.length).setAll(0, offsets);
      _at<Double>(a[2]).asTypedList(lonLat.length).setAll(0, lonLat);
      _at<Uint32>(a[3]).asTypedList(tokens.length).setAll(0, tokens);
      return _status(
        _layerSetLines(
          _map,
          layer,
          _at(a[0]),
          ids.length,
          _at(a[1]),
          _at(a[2]),
          tokens.isEmpty ? Pointer.fromAddress(0) : _at(a[3]),
        ),
      );
    });
  }

  /// Polygons: polygon `i` has the rings `polygonOffsets[i]` to `[i + 1]`, ring `r` the points `ringOffsets[r]` to
  /// `[r + 1]`; the first ring is the outline, the others are holes.
  String? setPolygons(
    int layer,
    List<int> ids,
    List<int> polygonOffsets,
    List<int> ringOffsets,
    List<double> lonLat, [
    List<int> tokens = const [],
  ]) {
    if (polygonOffsets.length != ids.length + 1 ||
        ringOffsets.length != polygonOffsets.last + 1 ||
        lonLat.length != ringOffsets.last * 2) {
      return 'offsets and coordinates do not fit';
    }
    if (tokens.isNotEmpty && tokens.length != ids.length) return 'expected ${ids.length} tokens';
    return _lend(
      [ids.length * 8, polygonOffsets.length * 4, ringOffsets.length * 4, lonLat.length * 8, tokens.length * 4],
      (a) {
        _at<Uint64>(a[0]).asTypedList(ids.length).setAll(0, ids);
        _at<Uint32>(a[1]).asTypedList(polygonOffsets.length).setAll(0, polygonOffsets);
        _at<Uint32>(a[2]).asTypedList(ringOffsets.length).setAll(0, ringOffsets);
        _at<Double>(a[3]).asTypedList(lonLat.length).setAll(0, lonLat);
        _at<Uint32>(a[4]).asTypedList(tokens.length).setAll(0, tokens);
        return _status(
          _layerSetPolygons(
            _map,
            layer,
            _at(a[0]),
            ids.length,
            _at(a[1]),
            _at(a[2]),
            _at(a[3]),
            tokens.isEmpty ? Pointer.fromAddress(0) : _at(a[4]),
          ),
        );
      },
    );
  }

  /// Removes features by id; returns how many went (-1: no such layer).
  int removeFeatures(int layer, List<int> ids) => _lend([ids.length * 8], (a) {
    _at<Uint64>(a[0]).asTypedList(ids.length).setAll(0, ids);
    return _layerRemoveFeatures(_map, layer, _at(a[0]), ids.length);
  });

  String? clearLayer(int layer) => _status(_layerClear(_map, layer));

  /// Changes a layer's look (JSON; keys left out keep their value; docs/map.md lists them).
  String? setLayerStyle(int layer, String json) {
    final bytes = utf8.encode(json);
    return _lend([bytes.length], (a) {
      _at<Uint8>(a[0]).asTypedList(bytes.length).setAll(0, bytes);
      return _status(_layerSetStyle(_map, layer, _at(a[0]), bytes.length));
    });
  }

  /// The token → colour table, `0xRRGGBBAA` each.
  String? setLayerColors(int layer, List<int> rgba) => _lend([rgba.length * 4], (a) {
    _at<Uint32>(a[0]).asTypedList(rgba.length).setAll(0, rgba);
    return _status(_layerSetColors(_map, layer, _at(a[0]), rgba.length));
  });

  /// The selected features (replaces the selection; empty clears it).
  String? select(int layer, List<int> ids) => _lend([ids.length * 8], (a) {
    _at<Uint64>(a[0]).asTypedList(ids.length).setAll(0, ids);
    return _status(_layerSelect(_map, layer, _at(a[0]), ids.length));
  });

  String? setLayerVisible(int layer, bool visible) => _status(_layerSetVisible(_map, layer, visible ? 1 : 0));

  /// Labels of points (an empty text removes one).
  String? setLabels(int layer, List<int> ids, List<String> texts) {
    if (texts.length != ids.length) return 'expected ${ids.length} texts';
    final encoded = [for (final t in texts) utf8.encode(t)];
    final offsets = [0];
    for (final e in encoded) {
      offsets.add(offsets.last + e.length);
    }
    return _lend([ids.length * 8, offsets.last, offsets.length * 4], (a) {
      _at<Uint64>(a[0]).asTypedList(ids.length).setAll(0, ids);
      final text = _at<Uint8>(a[1]).asTypedList(offsets.last);
      for (var i = 0; i < encoded.length; i++) {
        text.setAll(offsets[i], encoded[i]);
      }
      _at<Uint32>(a[2]).asTypedList(offsets.length).setAll(0, offsets);
      return _status(_layerSetLabels(_map, layer, _at(a[0]), ids.length, _at(a[1]), _at(a[2])));
    });
  }

  /// Moves one point (one the user drags: best in a small layer of its own); false if there is no such id.
  bool movePoint(int layer, int id, double lon, double lat) => _layerMovePoint(_map, layer, id, lon, lat) == 1;

  /// The zoom at which a cluster splits, or null.
  int? clusterExpansionZoom(int layer, int cluster) {
    final z = _clusterExpansionZoom(_map, layer, cluster);
    return z < 0 ? null : z;
  }

  /// Ids of up to `limit` points of a cluster.
  List<int> clusterLeaves(int layer, int cluster, {int limit = 100}) {
    final p = _clusterLeaves(_map, layer, cluster, limit);
    return List.of(p.asTypedList(p[0] + 1).skip(1));
  }

  /// An image symbol: RGBA with straight alpha, `ratio` image pixels per logical pixel; at most 256 × 256.
  String? addImageSymbol(int id, Uint8List rgba, int width, int height, {double ratio = 1}) {
    if (rgba.length != width * height * 4) return 'expected ${width * height * 4} bytes';
    return _lend([rgba.length], (a) {
      _at<Uint8>(a[0]).asTypedList(rgba.length).setAll(0, rgba);
      return _status(_symbolAddImage(_map, id, _at(a[0]), width, height, ratio));
    });
  }

  /// A shape symbol, `size` logical pixels across; a fill with alpha 0 takes each feature's colour.
  String? addShapeSymbol(
    int id,
    SymbolShape shape,
    double size, {
    int fill = 0,
    int stroke = 0xffffffff,
    double strokeWidth = 1,
  }) => _status(_symbolAddShape(_map, id, shape.index, size, fill, stroke, strokeWidth));

  bool removeSymbol(int id) => _symbolRemove(_map, id) == 1;

  /// Raster tiles to fetch now, as (layer, z, x, y); hand each over with [rasterLoaded] or [rasterMissing].
  List<(int, int, int, int)> rasterRequests() {
    final p = _rasterRequests(_map);
    final n = p[0];
    return [for (var i = 0; i < n; i++) (p[1 + i * 4], p[2 + i * 4], p[3 + i * 4], p[4 + i * 4])];
  }

  /// A raster tile's pixels: RGBA with straight alpha, rows from the top (a decoded PNG, say), at most 4096 a side.
  String? rasterLoaded(int layer, int z, int x, int y, Uint8List rgba, int width, int height) {
    if (rgba.length != width * height * 4) return 'expected ${width * height * 4} bytes';
    return _lend([rgba.length], (a) {
      _at<Uint8>(a[0]).asTypedList(rgba.length).setAll(0, rgba);
      return _status(_rasterLoaded(_map, layer, z, x, y, _at(a[0]), width, height));
    });
  }

  String? rasterMissing(int layer, int z, int x, int y) => _status(_rasterMissing(_map, layer, z, x, y));

  /// Features of the host's layers at `x, y` (logical pixels) within `radius`, topmost first.
  List<LayerHit> pick(double x, double y, {double radius = 4, int maxLeaves = 0}) {
    final n = _pick(_map, x, y, radius, maxLeaves);
    if (n == 0) return const [];
    final p = _pickResult(_map);
    var total = n * 7;
    for (var i = 0; i < n; i++) {
      total += p[i * 7 + 6];
    }
    final v = p.asTypedList(total);
    return [
      for (var i = 0; i < n; i++)
        LayerHit(
          v[i * 7],
          v[i * 7 + 1],
          HitKind.values[v[i * 7 + 2]],
          v[i * 7 + 3],
          v[i * 7 + 4] == -1 ? null : v[i * 7 + 4],
          List.of(v.sublist(v[i * 7 + 5], v[i * 7 + 5] + v[i * 7 + 6])),
        ),
    ];
  }

  /// Metres per logical pixel at the centre of the view (across the screen), for a scale bar.
  double get metresPerPixel => _metresPerPixel(_map);
}
