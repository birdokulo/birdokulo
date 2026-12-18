// SPDX-License-Identifier: MIT
// The engine through dart:ffi, as the build hook builds it: the C ABI's version, and – where the machine has a GPU –
// projection, 2D, sources, meta.json and styles; without one, creating the map throws a permanent MapError.
import 'package:birdokulo_sdk/birdokulo_sdk.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('the library has the C ABI this package binds', () {
    expect(MapEngine.abiVersion, (MapEngine.abiMajor, MapEngine.abiMinor));
  });

  test('ABI 1.4: IOSurfaces that are not refuse with a reason, an RGBA map has none to draw into', () {
    expect(() => MapEngine.createForIOSurfaces([], 64, 48, 1), throwsA(isA<MapError>()));
    expect(() => MapEngine.createForIOSurfaces([0], 64, 48, 1), throwsA(isA<MapError>()));
    final MapEngine engine;
    try {
      engine = MapEngine.create(8, 8, 1);
    } on MapError {
      return;
    }
    expect(engine.presentIOSurface(), -1);
    expect(engine.setIOSurfaces([0], 8, 8, 1), isFalse);
    engine.dispose();
  });

  test('ABI 1.4: only a surface map takes a new surface', () {
    final MapEngine engine;
    try {
      engine = MapEngine.create(8, 8, 1);
    } on MapError {
      return;
    }
    expect(engine.setSurface(4, null), isFalse);
    engine.dispose();
  });

  test('a map, or a typed error why there is none', () {
    final MapEngine engine;
    try {
      engine = MapEngine.create(800, 600, 2);
    } on MapError catch (e) {
      expect(e.permanent, isTrue);
      expect(e.message, isNotEmpty);
      markTestSkipped('no GPU: $e');
      return;
    }
    expect(engine.error, isNull);
    engine.setView(13.4, 52.52, 15);
    final before = engine.viewRevision;
    final [centre, other] = engine.project([(13.4, 52.52), (13.401, 52.521)]);
    expect(centre!.$1, closeTo(200, 1e-6));
    expect(centre.$2, closeTo(150, 1e-6));
    final back = engine.unproject([other!]).single!;
    expect(back.$1, closeTo(13.401, 1e-9));
    expect(engine.fitBounds(13.3, 52.4, 13.5, 52.6, padding: 10), inInclusiveRange(9, 13));
    expect(engine.viewRevision, greaterThan(before));
    engine.setZoomRange(4, 12);
    expect(engine.zoomRange, (min: 4.0, max: 12.0));
    expect(engine.set2d(true), isTrue);
    expect(engine.is2d, isTrue);
    expect(engine.sources.single.id, 'osm');
    expect(engine.sources.single.licence, 'ODbL-1.0');
    expect(engine.setMeta('{"data_date": "2026-12-01T00:00:00Z", "sources": [{"id": "terrain-bkg-dgm200"}]}'), isNull);
    expect(engine.dataDate, '2026-12-01T00:00:00Z');
    expect(engine.metaSources.single.licence, 'DL-DE-BY-2.0');
    expect(engine.setMeta('['), contains('syntax'));
    expect(engine.addStyle('{"birdokulo_style": 1, "id": "mine", "extends": "cigno"}'), isNull);
    expect(engine.loadTheme('{"birdokulo_style": 1, "extends": "mine", "pair": {"light": "mine", "dark": "korvo"}}'), isNull);
    expect(engine.themePair, ('mine', 'korvo'));
    expect(engine.setAppearance(true), isTrue);
    expect(engine.themeId, 'korvo');
    expect(engine.render(), isNotNull);
    engine.dispose();
  });

  test('ABI 1.2 and 1.3: a context, flights, memory, a screenshot, no surface to read', () {
    final MapContext context;
    try {
      context = MapContext.create();
    } on MapError catch (e) {
      markTestSkipped('no GPU: $e');
      return;
    }
    expect(context.adapter, isNotEmpty);
    final engine = MapEngine.createIn(context, 200, 100, 1);
    context.dispose();
    engine.easeTo(lon: 13.4, lat: 52.5, zoom: 12, durationMs: 100);
    expect(engine.isAnimating, isTrue);
    expect(engine.isMoving, isTrue);
    expect(engine.tick(200), isFalse);
    expect(engine.isMoving, isFalse);
    expect(engine.view.zoom, 12);
    engine.setLimits(cacheTiles: 50);
    expect(engine.memory.fixedBytes, greaterThan(0));
    final png = engine.screenshotPng()!;
    expect(png.sublist(1, 4), 'PNG'.codeUnits);
    expect(engine.setLabelOcclusion(false), isFalse);
    // ABI 1.3: an offscreen map has no surface to read back.
    expect(engine.presentRead(), isNull);
    engine.dispose();
  });
}
