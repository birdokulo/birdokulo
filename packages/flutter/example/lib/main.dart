// SPDX-License-Identifier: AGPL-3.0-or-later
// Demo of the birdokulo map engine in Flutter: the map is drawn by the Rust core (via dart:ffi), tiles come from a tile
// archive (.bmap) read straight from disk or from a tile server, search goes to the birdokulo geocoder's HTTP API.
//
// Configuration: `Contents/Resources/birdokulo.json` in the app bundle (written by scripts/build-macos.sh: `archive`,
// `geocoder`), overridden by the environment: BIRDOKULO_ARCHIVE (path of a .bmap), BIRDOKULO_TILES (a tile server, used
// when there is no archive; default http://127.0.0.1:18098), BIRDOKULO_GEOCODER (default http://127.0.0.1:18095, the
// port of `birdokulo serve`). For a scripted demo: BIRDOKULO_DEMO_QUERY (searches, picks the first hit), BIRDOKULO_SCREENSHOT
// (writes a PNG of the window once the map is idle), BIRDOKULO_DEMO_EXIT=1 (quits afterwards), BIRDOKULO_DEMO_VIEW
// (`lon,lat,zoom` instead of a search), BIRDOKULO_DEMO_PITCH and BIRDOKULO_DEMO_BEARING (degrees), BIRDOKULO_DEMO_LABELS
// (label layers, see `MapEngine.setLabelMask`), BIRDOKULO_DEMO_FOOTPRINTS=1 (buildings as 2D footprints). BIRDOKULO_THEME: a built-in theme id or a style file (theme_picker.dart).
//
// Input: drag to pan; scroll or pinch to zoom; right-drag or Ctrl-drag turns (sideways) and tilts (up and down);
// on a trackpad, rotating two fingers turns; on a touch screen two fingers pinch, twist to turn and move up or down
// together to tilt. Buttons at the top right: 2D/3D switches between flat footprints on flat terrain and buildings on
// the terrain (the camera stays free); the compass shows where north is and turns the map back to north; the last button looks straight
// down again.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';

import 'package:birdokulo_sdk/birdokulo_sdk.dart';
import 'theme_picker.dart';

/// Settings baked into the app bundle by the build script (`Contents/Resources/birdokulo.json`), if any.
final Map<String, dynamic> _bundled = () {
  try {
    final resources = '${File(Platform.resolvedExecutable).parent.parent.path}/Resources';
    return jsonDecode(File('$resources/birdokulo.json').readAsStringSync()) as Map<String, dynamic>;
  } on Object catch (_) {
    return <String, dynamic>{};
  }
}();

String? _setting(String env, String key) => Platform.environment[env] ?? _bundled[key] as String?;

final String? archivePath = Platform.environment['BIRDOKULO_TILES'] != null && Platform.environment['BIRDOKULO_ARCHIVE'] == null
    ? null
    : _setting('BIRDOKULO_ARCHIVE', 'archive');
final String tilesUrl = Platform.environment['BIRDOKULO_TILES'] ?? 'http://127.0.0.1:18098';
final String geocoderUrl = _setting('BIRDOKULO_GEOCODER', 'geocoder') ?? 'http://127.0.0.1:18095';

void main() => runApp(const DemoApp());

class DemoApp extends StatelessWidget {
  const DemoApp({super.key});

  @override
  Widget build(BuildContext context) => MaterialApp(
        title: 'birdokulo map engine',
        debugShowCheckedModeBanner: false,
        theme: ThemeData(colorSchemeSeed: const Color(0xff3d6b8c), useMaterial3: true),
        home: const MapPage(),
      );
}

/// A hit of the geocoder (`GET /api/v1/search`).
class Hit {
  final String label;
  final double lat;
  final double lon;
  final String quality;
  final List<String> sources;

  Hit(this.label, this.lat, this.lon, this.quality, this.sources);

  factory Hit.fromJson(Map<String, dynamic> j) => Hit(
        j['label'] as String,
        (j['lat'] as num).toDouble(),
        (j['lon'] as num).toDouble(),
        j['quality'] as String? ?? '',
        [for (final s in (j['sources'] as List<dynamic>? ?? const [])) s as String],
      );
}

class MapPage extends StatefulWidget {
  const MapPage({super.key});

  @override
  State<MapPage> createState() => _MapPageState();
}

class _MapPageState extends State<MapPage> {
  final _http = HttpClient()..maxConnectionsPerHost = 8;
  final _query = TextEditingController();
  final _boundary = GlobalKey();
  final _map = GlobalKey<MapViewState>();
  Timer? _debounce;
  List<Hit> _hits = [];
  String? _error;
  int _searchSeq = 0;
  final _attribution = ValueNotifier<String>(MapEngine.attribution);
  final _themes = GlobalKey<ThemePickerState>();
  bool _dark = false;

  void _themeChanged(Color background, bool dark) {
    setState(() => _dark = dark);
    _map.currentState?.redraw();
  }

  void _engineReady() {
    final error = _themes.currentState?.applyEnvironment();
    if (error != null) setState(() => _error = error);
  }

  @override
  void initState() {
    super.initState();
    final demo = Platform.environment['BIRDOKULO_DEMO_QUERY'] ?? Platform.environment['BIRDOKULO_DEMO_VIEW'];
    if (demo != null) unawaited(_runDemo(demo));
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _http.close(force: true);
    super.dispose();
  }

  void _onChanged(String text) {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 200), () => _search(text));
  }

  Future<void> _search(String text) async {
    final seq = ++_searchSeq;
    if (text.trim().length < 2) {
      setState(() => _hits = []);
      return;
    }
    try {
      final uri = Uri.parse('$geocoderUrl/api/v1/search').replace(queryParameters: {'q': text, 'limit': '8'});
      final response = await (await _http.getUrl(uri)).close();
      final body = await response.transform(utf8.decoder).join();
      if (seq != _searchSeq || !mounted) return;
      if (response.statusCode != 200) {
        setState(() => _error = 'geocoder: HTTP ${response.statusCode}');
        return;
      }
      final hits = [for (final j in jsonDecode(body) as List<dynamic>) Hit.fromJson(j as Map<String, dynamic>)];
      setState(() {
        _hits = hits;
        _error = null;
      });
    } catch (e) {
      if (mounted) setState(() => _error = 'geocoder not reachable ($geocoderUrl)');
    }
  }

  void _select(Hit hit) {
    _map.currentState?.showPlace(hit.lon, hit.lat, hit.quality == 'place' ? 13 : 16.5);
    setState(() => _hits = []);
  }

  Future<void> _runDemo(String query) async {
    await Future<void>.delayed(const Duration(seconds: 2));
    final env = Platform.environment;
    final view = env['BIRDOKULO_DEMO_VIEW']?.split(',').map(double.parse).toList();
    if (view != null && view.length == 3) {
      _map.currentState?.showView(view[0], view[1], view[2]);
    } else {
      _query.text = query;
      await _search(query);
      final hits = _hits;
      if (hits.isNotEmpty) {
        final hit = hits.first;
        _map.currentState?.showPlace(hit.lon, hit.lat, hit.quality == 'place' ? 13 : 16.5);
        // Keep the result list visible in the screenshot, as after typing.
        setState(() => _hits = hits);
      }
    }
    _map.currentState?.setOrientation(
        double.tryParse(env['BIRDOKULO_DEMO_PITCH'] ?? '') ?? 0, double.tryParse(env['BIRDOKULO_DEMO_BEARING'] ?? '') ?? 0);
    final labels = int.tryParse(env['BIRDOKULO_DEMO_LABELS'] ?? '');
    if (labels != null) _map.currentState?.setLabelMask(labels);
    final terrain = double.tryParse(env['BIRDOKULO_DEMO_TERRAIN'] ?? '');
    if (terrain != null) _map.currentState?.setTerrain(terrain);
    if (env['BIRDOKULO_DEMO_FOOTPRINTS'] == '1') _map.currentState?.setFootprints(true);
    await _map.currentState?.idle();
    await Future<void>.delayed(const Duration(milliseconds: 600));
    final path = Platform.environment['BIRDOKULO_SCREENSHOT'];
    if (path != null && mounted) {
      final boundary = _boundary.currentContext!.findRenderObject()! as RenderRepaintBoundary;
      final image = await boundary.toImage(pixelRatio: MediaQuery.of(context).devicePixelRatio);
      final png = await image.toByteData(format: ui.ImageByteFormat.png);
      var file = File(path.isEmpty ? '${Directory.systemTemp.path}/birdokulo-map-demo.png' : path);
      try {
        await file.writeAsBytes(png!.buffer.asUint8List());
      } catch (_) {
        // In the sandbox only the container is writable.
        file = File('${Directory.systemTemp.path}/birdokulo-map-demo.png');
        await file.writeAsBytes(png!.buffer.asUint8List());
      }
      stdout.writeln('screenshot: ${file.path}');
      stdout.writeln('stats: ${_map.currentState?.statsLine}');
    }
    if (Platform.environment['BIRDOKULO_DEMO_EXIT'] == '1') exit(0);
  }

  @override
  Widget build(BuildContext context) {
    final dark = _dark;
    return RepaintBoundary(
      key: _boundary,
      child: Theme(
        data: dark
            ? ThemeData(colorSchemeSeed: const Color(0xff3d6b8c), brightness: Brightness.dark, useMaterial3: true)
            : Theme.of(context),
        child: Scaffold(
        body: Stack(children: [
          Positioned.fill(
              child: MapView(key: _map, http: _http, archivePath: archivePath, tilesUrl: tilesUrl, attribution: _attribution, onEngine: _engineReady,
                  onError: (e) => setState(() => _error = e))),
          Positioned(right: 64, top: 12, child: ThemePicker(key: _themes, engine: () => _map.currentState?.engine,
              changed: _themeChanged)),
          Positioned(
            left: 12,
            top: 12,
            width: 380,
            child: Material(
              elevation: 3,
              borderRadius: BorderRadius.circular(8),
              color: dark ? const Color(0xff24272b) : Colors.white,
              child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                TextField(
                  controller: _query,
                  onChanged: _onChanged,
                  onSubmitted: (t) => _hits.isNotEmpty ? _select(_hits.first) : _search(t),
                  decoration: const InputDecoration(
                    hintText: 'Search an address or place',
                    prefixIcon: Icon(Icons.search),
                    border: InputBorder.none,
                    contentPadding: EdgeInsets.symmetric(vertical: 14),
                  ),
                ),
                if (_error != null)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
                    child: Text(_error!, style: TextStyle(color: Colors.red.shade700)),
                  ),
                for (final hit in _hits)
                  ListTile(
                    dense: true,
                    title: Text(hit.label),
                    subtitle: Text('${hit.quality} · ${hit.sources.join(', ')}'),
                    onTap: () => _select(hit),
                  ),
              ]),
            ),
          ),
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            // Right-aligned; a long attribution wraps instead of being cut off.
            child: Align(
              alignment: Alignment.bottomRight,
              child: Container(
                color: dark ? const Color(0xcc16181b) : const Color(0xccffffff),
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                child: ValueListenableBuilder<String>(
                  valueListenable: _attribution,
                  builder: (context, text, _) => Text(text,
                      textAlign: TextAlign.right,
                      style: TextStyle(fontSize: 11, color: Color(dark ? 0xffc8c6c0 : 0xff333333))),
                ),
              ),
            ),
          ),
        ]),
      ),
      ),
    );
  }
}
