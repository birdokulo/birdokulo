// SPDX-License-Identifier: MIT
// Host layers through dart:ffi (C ABI 1.2): points, polygons, styles, picking, clusters, symbols, rasters – where the
// machine has a GPU.
import 'dart:typed_data';

import 'package:birdokulo_sdk/birdokulo_sdk.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('host layers', () {
    final MapEngine engine;
    try {
      engine = MapEngine.create(800, 600, 2);
    } on MapError catch (e) {
      markTestSkipped('no GPU: $e');
      return;
    }
    engine.setView(13.4, 52.52, 16);
    final points = engine.addLayer(LayerKind.points);
    expect(engine.setPoints(points, [5, 6], [13.4, 52.52, 13.401, 52.52], [0, 1]), isNull);
    expect(engine.setPoints(points, [5], [13.4]), contains('coordinates'));
    expect(engine.setPoints(77, [5], [13.4, 52.52]), 'no layer 77');
    expect(engine.layerInfo(points), (kind: LayerKind.points, length: 2, position: 0));
    expect(engine.setLayerStyle(points, '{"radius": 6, "label": {"priority": "over"}}'), isNull);
    expect(engine.setLayerStyle(points, '{"nope": 1}'), isNotNull);
    expect(engine.setLayerColors(points, [0xff0000ff, 0x00ff00ff]), isNull);
    expect(engine.setLabels(points, [5], ['Ä']), isNull);
    expect(engine.render(), isNotNull);
    final hit = engine.pick(200, 150, radius: 3).single;
    expect((hit.layer, hit.id, hit.kind, hit.count, hit.expansionZoom), (points, 5, HitKind.point, 1, null));
    expect(engine.movePoint(points, 6, 13.3, 52.5), isTrue);
    expect(engine.removeFeatures(points, [6]), 1);

    final polygons = engine.addLayer(LayerKind.polygons);
    final square = [13.39, 52.51, 13.41, 52.51, 13.41, 52.53, 13.39, 52.53];
    final hole = [13.399, 52.519, 13.401, 52.519, 13.401, 52.521, 13.399, 52.521];
    expect(engine.setPolygons(polygons, [1], [0, 2], [0, 4, 8], [...square, ...hole]), isNull);
    expect(engine.setLayerOrder(polygons, 0), isTrue);
    expect(engine.select(polygons, [1]), isNull);
    // The point is in the hole: only the point is hit there; beside it, the polygon.
    expect(engine.pick(200, 150, radius: 0).map((h) => h.layer), [points]);
    expect(engine.pick(300, 150, radius: 0).single.layer, polygons);

    final cluster = engine.addLayer(LayerKind.points);
    expect(engine.setLayerStyle(cluster, '{"cluster": true}'), isNull);
    final ids = [for (var i = 0; i < 50; i++) 1000 + i];
    final coords = [
      for (var i = 0; i < 50; i++) ...[13.4 + i * 1e-5, 52.52],
    ];
    expect(engine.setPoints(cluster, ids, coords), isNull);
    engine.setView(13.4, 52.52, 12);
    expect(engine.render(), isNotNull);
    final c = engine.pick(200, 150, radius: 10, maxLeaves: 5).firstWhere((h) => h.kind == HitKind.cluster);
    expect(c.count, 50);
    expect(c.leaves.length, 5);
    expect(engine.clusterExpansionZoom(cluster, c.id), c.expansionZoom);
    expect(engine.clusterLeaves(cluster, c.id, limit: 100).length, 50);

    expect(engine.addShapeSymbol(1, SymbolShape.pin, 20), isNull);
    expect(engine.addImageSymbol(2, Uint8List(16), 2, 2), isNull);
    expect(engine.removeSymbol(2), isTrue);
    final raster = engine.addRasterLayer(maxLevel: 18);
    final wanted = engine.rasterRequests();
    expect(wanted, isNotEmpty);
    final (layer, z, x, y) = wanted.first;
    expect(layer, raster);
    expect(engine.rasterLoaded(raster, z, x, y, Uint8List(16)..fillRange(0, 16, 255), 2, 2), isNull);
    expect(engine.rasterMissing(raster, 3, 1, 1), isNull);
    expect(engine.render(), isNotNull);
    expect(engine.metresPerPixel, inInclusiveRange(15, 30));
    expect(engine.removeLayer(raster), isTrue);
    engine.dispose();
  });
}
