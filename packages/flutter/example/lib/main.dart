// SPDX-License-Identifier: AGPL-3.0-or-later
// Demo of the birdokulo map engine in Flutter: the map is drawn by the Rust core (via dart:ffi), tiles come from a tile
// archive (.bmap) read straight from disk or from a tile server, search goes to the birdokulo geocoder's HTTP API.
//
// Configuration: `Contents/Resources/birdokulo.json` in the app bundle (written by scripts/build-macos.sh: `archive`,
// `geocoder`), overridden by the environment: BIRDOKULO_ARCHIVE (path of a .bmap), BIRDOKULO_TILES (a tile server, used
// when there is no archive; default http://127.0.0.1:18098), BIRDOKULO_GEOCODER (default http://127.0.0.1:18095, the
// port of `birdokulo serve`). On iOS and Android the same names go in as `--dart-define=…`; the defaults reach the
// development machine (the Android emulator as 10.0.2.2). For a scripted demo: BIRDOKULO_DEMO_QUERY (searches, picks the first hit), BIRDOKULO_SCREENSHOT
// (writes a PNG of the window once the map is idle), BIRDOKULO_DEMO_EXIT=1 (quits afterwards), BIRDOKULO_DEMO_VIEW
// (`lon,lat,zoom` instead of a search), BIRDOKULO_DEMO_PITCH and BIRDOKULO_DEMO_BEARING (degrees), BIRDOKULO_DEMO_LABELS
// (label layers, see `MapEngine.setLabelMask`), BIRDOKULO_DEMO_FOOTPRINTS=1 (buildings as 2D footprints), BIRDOKULO_DEMO_FRAMES (turns that many frames by a degree each
// before the screenshot, so the stats line gives a median frame time), BIRDOKULO_ZERO_COPY=0 (the RGBA path on iOS, macOS and
// Android instead of drawing without a copy – to compare), BIRDOKULO_DEMO_CHECK=surface|texture|image (logs PASS or
// FAIL: tiles drawn that way – after the demo and whenever the app comes back to the foreground; for CI). BIRDOKULO_THEME: a built-in theme id or a style file (theme_picker.dart).
//
// Input: drag to pan; scroll or pinch to zoom; right-drag or Ctrl-drag turns (sideways) and tilts (up and down);
// on a trackpad, rotating two fingers turns; on a touch screen two fingers pinch, twist to turn and move up or down
// together to tilt. Buttons at the top right: 2D/3D switches between flat footprints on flat terrain and buildings on
// the terrain (the camera stays free); the compass shows where north is and turns the map back to north; the last button looks straight
// down again.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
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

/// Settings given at build time (`flutter run --dart-define=BIRDOKULO_TILES=…`) – on iOS and Android, where the app has
/// no environment of its own.
const _defines = {
  'BIRDOKULO_ARCHIVE': String.fromEnvironment('BIRDOKULO_ARCHIVE'),
  'BIRDOKULO_TILES': String.fromEnvironment('BIRDOKULO_TILES'),
  'BIRDOKULO_GEOCODER': String.fromEnvironment('BIRDOKULO_GEOCODER'),
  'BIRDOKULO_ZERO_COPY': String.fromEnvironment('BIRDOKULO_ZERO_COPY'),
  // The scripted demo, for the simulators (an app launched there gets no environment of the caller's).
  'BIRDOKULO_DEMO_QUERY': String.fromEnvironment('BIRDOKULO_DEMO_QUERY'),
  'BIRDOKULO_DEMO_VIEW': String.fromEnvironment('BIRDOKULO_DEMO_VIEW'),
  'BIRDOKULO_DEMO_PITCH': String.fromEnvironment('BIRDOKULO_DEMO_PITCH'),
  'BIRDOKULO_DEMO_BEARING': String.fromEnvironment('BIRDOKULO_DEMO_BEARING'),
  'BIRDOKULO_DEMO_LABELS': String.fromEnvironment('BIRDOKULO_DEMO_LABELS'),
  'BIRDOKULO_DEMO_TERRAIN': String.fromEnvironment('BIRDOKULO_DEMO_TERRAIN'),
  'BIRDOKULO_DEMO_FOOTPRINTS': String.fromEnvironment('BIRDOKULO_DEMO_FOOTPRINTS'),
  'BIRDOKULO_DEMO_FRAMES': String.fromEnvironment('BIRDOKULO_DEMO_FRAMES'),
  'BIRDOKULO_SCREENSHOT': String.fromEnvironment('BIRDOKULO_SCREENSHOT', defaultValue: '-'),
  'BIRDOKULO_DEMO_EXIT': String.fromEnvironment('BIRDOKULO_DEMO_EXIT'),
  'BIRDOKULO_DEMO_CHECK': String.fromEnvironment('BIRDOKULO_DEMO_CHECK'),
};

String? _env(String name) =>
    Platform.environment[name] ?? (_defines[name]!.isEmpty || _defines[name] == '-' ? null : _defines[name]);

/// A setting that may be empty (BIRDOKULO_SCREENSHOT): '-' at build time stands for not set.
String? _envOrEmpty(String name) =>
    Platform.environment[name] ?? (_defines[name] == '-' ? null : _defines[name]);

String? _setting(String env, String key) => _env(env) ?? _bundled[key] as String?;

/// The development machine as the app reaches it: the Android emulator knows it as 10.0.2.2, everything else as
/// 127.0.0.1 (the iOS simulator shares the Mac's network).
final String _host = Platform.isAndroid ? '10.0.2.2' : '127.0.0.1';

final String? archivePath = _env('BIRDOKULO_TILES') != null && _env('BIRDOKULO_ARCHIVE') == null
    ? null
    : _setting('BIRDOKULO_ARCHIVE', 'archive');
final String tilesUrl = _env('BIRDOKULO_TILES') ?? 'http://$_host:18098';
final String geocoderUrl = _setting('BIRDOKULO_GEOCODER', 'geocoder') ?? 'http://$_host:18095';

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

class MapPage extends StatefulWidget {
  const MapPage({super.key});

  @override
  State<MapPage> createState() => _MapPageState();
}

class _MapPageState extends State<MapPage> {
  final _http = HttpClient()..maxConnectionsPerHost = 8;
  late final _geocoder = Geocoder(Uri.parse(geocoderUrl), http: _http);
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
    final demo = _env('BIRDOKULO_DEMO_QUERY') ?? _env('BIRDOKULO_DEMO_VIEW');
    if (demo != null) unawaited(_runDemo(demo));
  }

  @override
  void dispose() {
    _lifecycle?.dispose();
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
      final hits = await _geocoder.search(text, limit: 8);
      if (seq != _searchSeq || !mounted) return;
      setState(() {
        _hits = hits;
        _error = null;
      });
    } on GeocoderException catch (e) {
      if (seq == _searchSeq && mounted) setState(() => _error = 'geocoder: ${e.message}');
    } catch (e) {
      if (mounted) setState(() => _error = 'geocoder not reachable ($geocoderUrl)');
    }
  }

  void _select(Hit hit) {
    _map.currentState?.showPlace(hit.lon, hit.lat, hit.quality == Quality.place ? 13 : 16.5);
    setState(() => _hits = []);
  }

  Future<void> _runDemo(String query) async {
    await Future<void>.delayed(const Duration(seconds: 2));
    final env = {for (final name in _defines.keys) name: ?_env(name)};
    final view = env['BIRDOKULO_DEMO_VIEW']?.split(',').map(double.parse).toList();
    if (view != null && view.length == 3) {
      _map.currentState?.showView(view[0], view[1], view[2]);
    } else {
      _query.text = query;
      await _search(query);
      final hits = _hits;
      if (hits.isNotEmpty) {
        final hit = hits.first;
        _map.currentState?.showPlace(hit.lon, hit.lat, hit.quality == Quality.place ? 13 : 16.5);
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
    final frames = int.tryParse(env['BIRDOKULO_DEMO_FRAMES'] ?? '') ?? 0;
    final engine = _map.currentState?.engine;
    for (var i = 0; i < frames && engine != null; i++) {
      final o = engine.orientation;
      _map.currentState?.setOrientation(o.pitch, o.bearing + 1);
      await _map.currentState?.idle();
    }
    await Future<void>.delayed(const Duration(milliseconds: 600));
    final path = _envOrEmpty('BIRDOKULO_SCREENSHOT');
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
      // debugPrint: stdout on macOS, the system log on iOS.
      debugPrint('screenshot: ${file.path}');
      debugPrint('stats: ${_map.currentState?.statsLine}');
    }
    final expect = _env('BIRDOKULO_DEMO_CHECK');
    if (expect != null) {
      _check('drawn', expect);
      // Again whenever the app comes back to the foreground: on Android the producer may have taken its surface
      // away meanwhile (CI sends the app to the background and trims its memory).
      _lifecycle ??= AppLifecycleListener(onResume: () async {
        await Future<void>.delayed(const Duration(seconds: 2));
        await _map.currentState?.idle();
        await Future<void>.delayed(const Duration(milliseconds: 600));
        _check('resumed', expect);
      });
    }
    if (_env('BIRDOKULO_DEMO_EXIT') == '1') exit(0);
  }

  AppLifecycleListener? _lifecycle;

  /// For CI (BIRDOKULO_DEMO_CHECK=surface, texture or image): logs PASS when the map drew tiles the expected way.
  void _check(String when, String expect) {
    final map = _map.currentState;
    final into = map?.drawingInto ?? '';
    final tiles = map?.engine?.stats.tiles ?? 0;
    final ok = into == expect && tiles > 0 && map?.engine?.error == null;
    debugPrint('birdokulo-demo: $when ${ok ? 'PASS' : 'FAIL'}: drawing into $into (expected $expect), $tiles tiles, '
        'surfaces given again: ${map?.surfacesGiven ?? 0}');
    debugPrint('stats: ${map?.statsLine}');
  }

  @override
  Widget build(BuildContext context) {
    final dark = _dark;
    // On phones: below the status bar and the camera, and narrow enough to leave the theme picker free.
    final safe = MediaQuery.paddingOf(context);
    final searchWidth = min(380.0, MediaQuery.sizeOf(context).width - safe.left - 12 - 64 - 120);
    return RepaintBoundary(
      key: _boundary,
      child: Theme(
        data: dark
            ? ThemeData(colorSchemeSeed: const Color(0xff3d6b8c), brightness: Brightness.dark, useMaterial3: true)
            : Theme.of(context),
        child: Scaffold(
        body: Stack(children: [
          Positioned.fill(
              child: MapView(key: _map, http: _http, zeroCopy: _env('BIRDOKULO_ZERO_COPY') != '0', archivePath: archivePath, tilesUrl: tilesUrl, attribution: _attribution, onEngine: _engineReady,
                  onTileError: (e) => setState(() => _error = e),
                  // A permanent error: this GPU will not draw the map – an app would show something else here.
                  onError: (e) => setState(() => _error = e.permanent ? 'no map on this GPU: ${e.message}' : 'the map stopped: ${e.message}'))),
          Positioned(right: 64 + safe.right, top: 12 + safe.top, child: ThemePicker(key: _themes, engine: () => _map.currentState?.engine,
              changed: _themeChanged)),
          Positioned(
            left: 12 + safe.left,
            top: 12 + safe.top,
            width: searchWidth,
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
                    subtitle: Text('${hit.quality.name} · ${hit.sources.join(', ')}'),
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
                padding: EdgeInsets.fromLTRB(6, 2, 6 + safe.right, 2 + safe.bottom),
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
