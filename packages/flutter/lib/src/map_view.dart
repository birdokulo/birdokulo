// SPDX-License-Identifier: MIT
// The map widget of the birdokulo map engine: draws with the engine (dart:ffi) on demand, fetches tiles from an
// archive on disk or a tile server, and turns drag, scroll, pinch, twist and double tap into pan, zoom, rotation and
// tilt. Buttons at the top right: 2D/3D, a compass that turns the map back to north, and one that looks straight down.
// With `twoD` (or `set2d`) the map is flat with north up: no turning or tilting, and the buttons are left out.

import 'dart:async';
import 'dart:convert';
import 'dart:ffi' show Pointer;
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'engine.dart';

/// The plugin that makes the surfaces shown as Flutter textures: IOSurfaces (darwin/, iOS and macOS), a
/// SurfaceProducer's window (android/).
const _textureChannel = MethodChannel('birdokulo_sdk/texture');

/// The map: draws with the engine on demand, fetches tiles, handles drag, scroll, pinch and double tap.
///
/// When the GPU cannot draw the map, [onError] gets a [MapError] (at the start: no adapter, limits, device – show
/// something else; later: the device was lost) and the widget shows only its background.
class MapView extends StatefulWidget {
  final HttpClient http;
  /// The tile archive (`.bmap`) to read straight from disk; when null, tiles come from [tilesUrl].
  final String? archivePath;
  /// A tile server (`birdokulo-map-prep serve`): `meta.json` and `z/x/y.bmt` below this URL.
  final String tilesUrl;
  /// 3D add-ons (0.2.2) laid over the base: archives (`.bmap`) on disk; their terrain and buildings replace the
  /// base's flat ground and buildings.
  final List<String> addonArchivePaths;
  /// Set to what the drawn map needs named.
  final ValueNotifier<String>? attribution;
  /// Set to the sources of what the drawn map shows, as data (id, licence, link, text).
  final ValueNotifier<List<MapSource>>? sources;
  /// Called once the engine exists (to apply a theme, say).
  final VoidCallback? onEngine;
  /// Called when the map cannot draw: the GPU will not (no adapter, limits, device) or no longer does (device lost).
  final void Function(MapError)? onError;
  /// Called when the tiles cannot be read.
  final void Function(String)? onTileError;
  /// Called after a frame that shows another view, with the view revision: project your own things again
  /// ([MapViewState.project]); [MapViewState.viewChanges] is the same as a stream.
  final void Function(int revision)? onViewChange;
  /// A flat map from the start: footprints, flat terrain, north up, no turning or tilting.
  final bool twoD;
  /// The zoom levels allowed (within 0 to 22; default 2 to 19).
  final (double, double)? zoomRange;
  /// Let the map glide on after a one-finger drag is released (the engine's fling). Off by default.
  final bool inertia;
  /// On iOS and macOS, draw into IOSurfaces shown as a Flutter [Texture]; on Android, into the `Surface` of a
  /// Flutter `SurfaceProducer` – no copy through the CPU (docs/map.md, "Flutter without a copy"). On by default;
  /// where the plugin is missing or the surfaces cannot be made, and elsewhere, the map draws into RGBA copied into
  /// an image.
  final bool zeroCopy;

  const MapView(
      {super.key,
      required this.http,
      this.archivePath,
      this.tilesUrl = 'http://127.0.0.1:18098',
      this.addonArchivePaths = const [],
      this.attribution,
      this.sources,
      this.onEngine,
      this.onError,
      this.onTileError,
      this.onViewChange,
      this.twoD = false,
      this.zoomRange,
      this.inertia = false,
      this.zeroCopy = true});

  @override
  State<MapView> createState() => MapViewState();
}

class MapViewState extends State<MapView> {
  MapEngine? _engine;
  /// The archive the tiles come from (null: the tile server), opened with the engine.
  Future<TileArchive>? _archive;
  /// The add-ons' archives by the engine's add-on id.
  final Map<int, TileArchive> _addons = {};
  ui.Image? _image;
  /// The Flutter texture the engine's IOSurfaces are shown as (iOS, macOS), null on the RGBA path.
  int? _texture;
  /// The texture's engine is being made or given new surfaces: no frames meanwhile; the size asked for last.
  bool _creating = false;
  /// A frame has been drawn into the texture (until then the background shows).
  bool _textureShown = false;
  /// Android: the texture is a `SurfaceProducer`, the engine draws into its window (kind 4); the window drawn into
  /// now, and whether the producer has taken its surface away (the app in the background).
  bool _android = false;
  int _window = 0;
  bool _detached = false;
  /// The plugin's calls (Android: a surface went or came) go to the view of the texture they name.
  static final Map<int, MapViewState> _byTexture = {};
  static bool _listening = false;
  (Size, double)? _wanted;
  bool _drawing = false;
  bool _again = false;
  Size _size = Size.zero;
  double _ratio = 1;
  String _status = '';
  final List<double> _frameTimes = [];
  Completer<void>? _idle;
  double _lastScale = 1;
  double _lastRotation = 0;
  /// Pointers down (touch, mouse), for turning, tilting and pinching.
  final Map<int, Offset> _pointers = {};
  /// The velocity of a one-finger drag, for [MapView.inertia].
  VelocityTracker? _velocity;
  bool _turning = false;
  /// Buildings as flat footprints (2D) instead of bodies (3D).
  bool _footprints = false;
  /// Turns the camera smoothly to a pitch and bearing (reset, north).
  Timer? _turn;
  /// Flat, north up, no turning or tilting (the engine's 2D).
  bool _twoD = false;
  /// The view revision of the last frame shown.
  int _revision = -1;
  /// The map cannot draw (reported once through onError).
  bool _failed = false;
  final StreamController<int> _viewChanges = StreamController<int>.broadcast();

  /// The view revision after every frame that shows another view: project your own things again.
  Stream<int> get viewChanges => _viewChanges.stream;

  /// Points (lon, lat in degrees) to logical pixels in the widget, at the ground's height where known; null behind
  /// the camera. As the last frame drew them.
  List<Offset?> project(List<(double, double)> points) => [
        for (final p in _engine?.project(points) ?? List<(double, double)?>.filled(points.length, null))
          p == null ? null : Offset(p.$1, p.$2),
      ];

  /// Logical pixels in the widget to the ground under them (lon, lat); null above the horizon.
  List<(double, double)?> unproject(List<Offset> points) =>
      _engine?.unproject([for (final p in points) (p.dx, p.dy)]) ?? List.filled(points.length, null);

  /// Shows the box (degrees) as large as it fits, `padding` logical pixels from the edges.
  void fitBounds(double west, double south, double east, double north, {double padding = 0}) =>
      _withEngine((e) => e.fitBounds(west, south, east, north, padding: padding));

  /// Calls made before the engine exists (it is made once the widget has a size, on Android and Apple platforms only
  /// once the plugin gave a surface), applied in order when it is made.
  final List<void Function(MapEngine)> _pending = [];

  void _withEngine(void Function(MapEngine) call) {
    final engine = _engine;
    if (engine == null) {
      _pending.add(call);
    } else {
      call(engine);
    }
    _schedule();
  }

  /// 2D: flat, north up, no turning or tilting; false: free, 3D.
  void set2d(bool on) {
    final engine = _engine;
    if (engine == null) return;
    _turn?.cancel();
    setState(() {
      _twoD = engine.set2d(on);
      _footprints = _twoD;
    });
    _schedule();
  }

  String get statsLine => _status;

  /// Where the frames go: 'surface' (Android, a SurfaceProducer), 'texture' (iOS, macOS: IOSurfaces), 'image' (RGBA
  /// copied), or '' before the engine exists.
  String get drawingInto => _engine == null ? '' : _texture == null ? 'image' : _android ? 'surface' : 'texture';

  /// Android: how often the producer gave a new surface after taking one away (the app back from the background).
  int get surfacesGiven => _surfacesGiven;
  int _surfacesGiven = 0;
  MapEngine? get engine => _engine;

  /// Draws again (after a change made to the engine from outside, such as a new theme).
  void redraw() => _schedule();

  @override
  void dispose() {
    _turn?.cancel();
    unawaited(_viewChanges.close());
    _archive?.then((a) => a.close(), onError: (_) {});
    for (final a in _addons.values) {
      a.close();
    }
    _engine?.dispose();
    _image?.dispose();
    final texture = _texture;
    if (texture != null) {
      _byTexture.remove(texture);
      // After the engine is freed: the plugin releases the producer and the windows it still holds.
      unawaited(_textureChannel.invokeMethod<void>('dispose', {'id': texture}).catchError((_) {}));
    }
    super.dispose();
  }

  /// The view calls below may come before the engine exists: they are kept and applied when it is made.
  void showView(double lon, double lat, double zoom) => _withEngine((e) => e.setView(lon, lat, zoom));

  void setOrientation(double pitch, double bearing) => _withEngine((e) => e.setOrientation(pitch, bearing));

  void setTerrain(double exaggeration) => _withEngine((e) => e.setTerrain(exaggeration));

  void setLabelMask(int mask) => _withEngine((e) => e.setLabelMask(mask));

  void setFootprints(bool on) {
    final engine = _engine;
    if (engine == null) return;
    setState(() => _footprints = engine.setFootprints(on));
    _schedule();
  }

  /// Turns the camera to `pitch` and `bearing` in a quarter of a second, the shorter way round.
  void _turnTo(double pitch, double bearing) {
    final engine = _engine;
    if (engine == null) return;
    _turn?.cancel();
    final from = engine.orientation;
    final turn = ((bearing - from.bearing + 540) % 360) - 180;
    final watch = Stopwatch()..start();
    _turn = Timer.periodic(const Duration(milliseconds: 16), (timer) {
      final t = min(1.0, watch.elapsedMilliseconds / 250);
      final e = 1 - pow(1 - t, 3).toDouble();
      _engine?.setOrientation(from.pitch + (pitch - from.pitch) * e, from.bearing + turn * e);
      _schedule();
      if (t >= 1) timer.cancel();
    });
  }

  /// Looks straight down again, keeping the bearing.
  void _resetTilt() => _turnTo(0, _engine?.orientation.bearing ?? 0);

  /// Turns the map back to north, keeping the tilt.
  void _north() => _turnTo(_engine?.orientation.pitch ?? 0, 0);

  void showPlace(double lon, double lat, double zoom) => _withEngine((e) {
        e.setView(lon, lat, zoom);
        e.setMarker(lon, lat);
      });

  /// Completes once no tile is loading and the last frame is shown.
  Future<void> idle() {
    _idle ??= Completer<void>();
    _schedule();
    return _idle!.future;
  }

  void _ensureEngine(Size size, double ratio) {
    final w = (size.width * ratio).round(), h = (size.height * ratio).round();
    if (w <= 0 || h <= 0) return;
    if (_failed) return;
    if (_creating) {
      _wanted = (size, ratio);
      return;
    }
    if (_engine == null) {
      if (widget.zeroCopy && (Platform.isIOS || Platform.isMacOS || Platform.isAndroid)) {
        unawaited(_createOnTexture(size, ratio, w, h));
        return;
      }
      try {
        _engine = MapEngine.create(w, h, ratio);
      } on MapError catch (e) {
        _fail(e);
        return;
      }
      _engineMade();
    } else if (_engine!.width != w || _engine!.height != h || _ratio != ratio) {
      if (_texture != null) {
        unawaited(_resizeTexture(size, ratio, w, h));
        return;
      }
      _engine!.resize(w, h, ratio);
    }
    _size = size;
    _ratio = ratio;
    _schedule();
  }

  /// Settings for a new engine.
  void _engineMade() {
    final engine = _engine!;
    _status = engine.adapter;
    final range = widget.zoomRange;
    if (range != null) engine.setZoomRange(range.$1, range.$2);
    if (widget.twoD) {
      _twoD = engine.set2d(true);
      _footprints = _twoD;
    }
    for (final call in _pending) {
      call(engine);
    }
    _pending.clear();
    unawaited(_loadMeta());
    widget.onEngine?.call();
  }

  /// The engine on IOSurfaces from the plugin, shown as a texture; the RGBA path if the plugin cannot make them.
  Future<void> _createOnTexture(Size size, double ratio, int w, int h) async {
    _creating = true;
    int? id;
    try {
      _listen();
      final made = await _textureChannel.invokeMapMethod<String, Object?>('create', {'width': w, 'height': h});
      id = made!['id']! as int;
      if (!mounted) throw StateError('disposed');
      if (Platform.isAndroid) {
        // A SurfaceProducer's window (kind 4): the engine presents into it, Flutter shows what arrives.
        final window = made['window']! as int;
        _engine = MapEngine.createForSurface(4, Pointer.fromAddress(window), w, h, ratio);
        _window = window;
        _android = true;
      } else {
        final surfaces = (made['surfaces']! as List).cast<int>();
        _engine = MapEngine.createForIOSurfaces(surfaces, w, h, ratio);
      }
      _texture = id;
      _byTexture[id] = this;
    } on MapError catch (e) {
      // The GPU will not draw: the RGBA path would not either.
      if (id != null) unawaited(_textureChannel.invokeMethod<void>('dispose', {'id': id}).catchError((_) {}));
      _creating = false;
      _fail(e);
      return;
    } catch (_) {
      // No plugin (tests, other embedders) or no IOSurfaces: draw into RGBA.
      if (id != null) unawaited(_textureChannel.invokeMethod<void>('dispose', {'id': id}).catchError((_) {}));
      _creating = false;
      if (!mounted) return;
      try {
        _engine = MapEngine.create(w, h, ratio);
      } on MapError catch (e) {
        _fail(e);
        return;
      }
    }
    _creating = false;
    _engineMade();
    _size = size;
    _ratio = ratio;
    if (mounted) setState(() {});
    _again = false;
    _schedule();
    _ensureWanted();
  }

  /// New IOSurfaces for a new size; on Android the producer's new size (and window, if it made a new one).
  Future<void> _resizeTexture(Size size, double ratio, int w, int h) async {
    _creating = true;
    try {
      final made = await _textureChannel
          .invokeMapMethod<String, Object?>('resize', {'id': _texture, 'width': w, 'height': h});
      if (_android) {
        final window = made!['window']! as int;
        if (window != 0 && window != _window) _replaceWindow(window);
        _engine?.resize(w, h, ratio);
      } else {
        final surfaces = (made!['surfaces']! as List).cast<int>();
        _engine?.setIOSurfaces(surfaces, w, h, ratio);
      }
    } catch (_) {
      // Keep the old surfaces: the map stays at its old size, scaled.
    }
    _creating = false;
    _size = size;
    _ratio = ratio;
    _schedule();
    _ensureWanted();
  }

  /// Android: the engine draws into `window` from now on (0: into nothing); the old one goes back to the plugin.
  void _replaceWindow(int window) {
    final engine = _engine;
    if (engine == null) return;
    final old = _window;
    final ok = engine.setSurface(4, window == 0 ? null : Pointer.fromAddress(window));
    _window = ok ? window : 0;
    _detached = _window == 0;
    if (old != 0) {
      unawaited(_textureChannel.invokeMethod<void>('release', {'id': _texture, 'window': old}).catchError((_) {}));
    }
  }

  /// Calls from the plugin (Android): the producer took its surface away or has a new one.
  static void _listen() {
    if (_listening) return;
    _listening = true;
    _textureChannel.setMethodCallHandler((call) async {
      final args = (call.arguments as Map?)?.cast<String, Object?>() ?? const {};
      final view = _byTexture[args['id']];
      if (view == null) return;
      switch (call.method) {
        case 'surfaceCleanup':
          view._replaceWindow(0);
        case 'surfaceAvailable':
          view._replaceWindow(args['window']! as int);
          view._surfacesGiven++;
          view._schedule();
      }
    });
  }

  /// A size asked for while the engine was being made or given surfaces.
  void _ensureWanted() {
    final wanted = _wanted;
    _wanted = null;
    if (wanted != null && mounted) _ensureEngine(wanted.$1, wanted.$2);
  }

  /// The map cannot draw: tell the host once, and draw no more.
  void _fail(MapError e) {
    if (_failed) return;
    _failed = true;
    if (mounted) setState(() => _status = '');
    widget.onError?.call(e);
  }

  void _schedule() {
    if (_failed) return;
    if (_drawing || _creating) {
      _again = true;
      return;
    }
    scheduleMicrotask(_draw);
  }

  Future<void> _draw() async {
    final engine = _engine;
    if (engine == null || _drawing) return;
    _fetch();
    if (!engine.needsRedraw) {
      if (!engine.loading) {
        _idle?.complete();
        _idle = null;
      }
      return;
    }
    // Android in the background: no surface to draw into until the producer has a new one (surfaceAvailable).
    if (_android && _detached) return;
    _drawing = true;
    final watch = Stopwatch()..start();
    final texture = _texture;
    // On a texture: the IOSurface drawn into (the GPU is done with it), shown from Flutter's next frame on; on
    // Android the frame presented into the producer's surface (0), or not this time (1: busy, draw again).
    final presented = _android ? engine.present() : -1;
    final shown = texture == null || _android ? (presented == 0 ? 0 : -1) : engine.presentIOSurface();
    final pixels = texture == null ? engine.render() : null;
    final error = engine.error;
    if (error != null && error.kind != MapErrorKind.frame) {
      _drawing = false;
      _fail(error);
      return;
    }
    if (presented == 1) {
      // The surface was busy or out of date (it is configured again): try once more a frame later.
      _drawing = false;
      Timer(const Duration(milliseconds: 16), _schedule);
      return;
    }
    if (shown >= 0 && !_android) {
      unawaited(_textureChannel.invokeMethod<void>('frame', {'id': texture, 'index': shown}));
    }
    if (pixels != null || shown >= 0) {
      ui.Image? image;
      if (pixels != null) {
        final buffer = await ui.ImmutableBuffer.fromUint8List(pixels);
        final descriptor = ui.ImageDescriptor.raw(buffer,
            width: engine.width, height: engine.height, pixelFormat: ui.PixelFormat.rgba8888);
        final codec = await descriptor.instantiateCodec();
        final frame = await codec.getNextFrame();
        codec.dispose();
        descriptor.dispose();
        buffer.dispose();
        image = frame.image;
      }
      final old = _image;
      _frameTimes.add(watch.elapsedMicroseconds / 1000);
      if (_frameTimes.length > 60) _frameTimes.removeAt(0);
      final s = engine.stats;
      final sorted = [..._frameTimes]..sort();
      if (mounted) {
        setState(() {
          if (image != null) _image = image;
          if (shown >= 0) _textureShown = true;
          _status = 'engine ${s.frameMs.toStringAsFixed(1)} ms (CPU ${s.cpuMs.toStringAsFixed(1)}'
              '${s.gpuMs.isNaN ? '' : ', GPU ${s.gpuMs.toStringAsFixed(1)}'}) · '
              '${texture == null ? 'to image' : _android ? 'to surface' : 'to texture'} '
              '${sorted[sorted.length ~/ 2].toStringAsFixed(1)} ms · ${s.tiles} tiles · ${s.drawCalls} draws · '
              '${(s.triangles / 1000).toStringAsFixed(0)}k triangles · ${s.labels} labels · '
              'z ${engine.view.zoom.toStringAsFixed(1)} · pitch ${engine.orientation.pitch.toStringAsFixed(0)}° · '
              'bearing ${engine.orientation.bearing.toStringAsFixed(0)}°';
        });
        final a = widget.attribution;
        if (a != null) a.value = engine.attributionNow;
        final sources = widget.sources;
        if (sources != null) {
          final now = engine.sources;
          if (now.map((s) => s.id).join(',') != sources.value.map((s) => s.id).join(',')) sources.value = now;
        }
        final revision = engine.viewRevision;
        if (revision != _revision) {
          _revision = revision;
          widget.onViewChange?.call(revision);
          _viewChanges.add(revision);
        }
      }
      if (image != null) old?.dispose();
    }
    _drawing = false;
    if (_again || engine.needsRedraw || engine.loading) {
      _again = false;
      _schedule();
    } else {
      _idle?.complete();
      _idle = null;
    }
  }

  /// Hands the tile set's meta.json to the engine: requests stay within its bounds (no tile outside the data is
  /// fetched), and its data date and sources become known ([MapEngine.dataDate], [MapEngine.metaSources]).
  Future<void> _loadMeta() async {
    await _loadBaseMeta();
    for (final path in widget.addonArchivePaths) {
      try {
        final archive = await TileArchive.open(path);
        final engine = _engine;
        if (engine == null) {
          archive.close();
          return;
        }
        _addons[engine.addAddon(await archive.metaText())] = archive;
      } on Object catch (e) {
        widget.onTileError?.call('add-on $path: $e');
      }
    }
    _schedule();
  }

  Future<void> _loadBaseMeta() async {
    final archive = widget.archivePath;
    if (archive != null) {
      _archive = TileArchive.open(archive);
      try {
        final why = _engine?.setMeta(await (await _archive!).metaText());
        if (why != null) widget.onTileError?.call('tile archive: $why');
      } on Object catch (e) {
        widget.onTileError?.call('tile archive: $e');
      }
      _schedule();
      return;
    }
    try {
      final response = await (await widget.http.getUrl(Uri.parse('${widget.tilesUrl}/meta.json'))).close();
      final body = await response.transform(utf8.decoder).join();
      if (response.statusCode != 200) return;
      final why = _engine?.setMeta(body);
      if (why != null) widget.onTileError?.call('tile server: $why');
      _schedule();
    } on Object catch (_) {
      // Without meta.json the map still works; tiles outside the data simply come back as 404.
    }
  }

  /// Starts fetching the tiles the engine asks for.
  void _fetch() {
    final engine = _engine;
    if (engine == null) return;
    for (final (z, x, y) in engine.requests()) {
      unawaited(_get(z, x, y));
    }
    for (final (a, z, x, y) in engine.addonRequests()) {
      unawaited(_getAddon(a, z, x, y));
    }
  }

  Future<void> _getAddon(int addon, int z, int x, int y) async {
    final archive = _addons[addon];
    try {
      final bytes = archive == null ? null : await archive.tile(z, x, y);
      if (_engine == null) return;
      if (bytes == null || !_engine!.addonLoaded(addon, z, x, y, bytes)) _engine!.addonMissing(addon, z, x, y);
    } catch (_) {
      _engine?.addonMissing(addon, z, x, y);
    }
    _schedule();
  }

  Future<void> _get(int z, int x, int y) async {
    final archive = _archive;
    if (archive != null) {
      try {
        final bytes = await (await archive).tile(z, x, y);
        if (_engine == null) return;
        if (bytes == null || !_engine!.tileLoaded(z, x, y, bytes)) _engine!.tileMissing(z, x, y);
      } catch (_) {
        _engine?.tileMissing(z, x, y);
      }
      _schedule();
      return;
    }
    try {
      final response = await (await widget.http.getUrl(Uri.parse('${widget.tilesUrl}/$z/$x/$y.bmt'))).close();
      final builder = BytesBuilder(copy: false);
      await for (final chunk in response) {
        builder.add(chunk);
      }
      if (_engine == null) return;
      if (response.statusCode == 200) {
        _engine!.tileLoaded(z, x, y, builder.takeBytes());
      } else {
        _engine!.tileMissing(z, x, y);
      }
    } catch (_) {
      _engine?.tileMissing(z, x, y);
    }
    _schedule();
  }

  /// A square map button.
  Widget _button(BuildContext context,
      {required String tooltip, required VoidCallback? onTap, required Widget child}) {
    return Tooltip(
      message: tooltip,
      child: Material(
        elevation: 3,
        borderRadius: BorderRadius.circular(8),
        color: Theme.of(context).brightness == Brightness.dark ? const Color(0xff24272b) : Colors.white,
        child: InkWell(
          borderRadius: BorderRadius.circular(8),
          onTap: onTap,
          child: SizedBox(width: 40, height: 40, child: Center(child: child)),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final ratio = MediaQuery.of(context).devicePixelRatio;
    return LayoutBuilder(builder: (context, constraints) {
      final size = constraints.biggest;
      if (size != _size || ratio != _ratio) {
        WidgetsBinding.instance.addPostFrameCallback((_) => _ensureEngine(size, ratio));
      }
      return Listener(
        onPointerDown: (e) {
          _pointers[e.pointer] = e.localPosition;
          _velocity = widget.inertia && _pointers.length == 1
              ? (VelocityTracker.withKind(e.kind)..addPosition(e.timeStamp, e.localPosition))
              : null;
          _turning = e.kind == PointerDeviceKind.mouse &&
              ((e.buttons & kSecondaryMouseButton) != 0 || HardwareKeyboard.instance.isControlPressed);
        },
        onPointerUp: (e) {
          final tracker = _velocity;
          if (tracker != null && _pointers.length == 1 && !_turning) {
            final v = tracker.getVelocity().pixelsPerSecond;
            _engine?.fling(v.dx, v.dy);
            _schedule();
          }
          _velocity = null;
          _pointers.remove(e.pointer);
        },
        onPointerCancel: (e) {
          _velocity = null;
          _pointers.remove(e.pointer);
        },
        onPointerMove: (e) {
          final engine = _engine;
          if (engine == null || e.buttons == 0) return;
          if (_pointers.length >= 2) {
            final before = _pointers.values.take(2).toList();
            _pointers[e.pointer] = e.localPosition;
            final now = _pointers.values.take(2).toList();
            final (a0, b0, a, b) = (before[0], before[1], now[0], now[1]);
            final d0 = (b0 - a0).distance, d = (b - a).distance;
            final mid = (a + b) / 2;
            if (d0 > 0 && d > 0) engine.zoomAround(log(d / d0) / ln2, mid.dx, mid.dy);
            if (!_twoD) {
              final turn = (b - a).direction - (b0 - a0).direction;
              engine.rotateTilt(-turn * 180 / pi, 0);
              final (dyA, dyB) = (a.dy - a0.dy, b.dy - b0.dy);
              if (dyA.sign == dyB.sign && (d - d0).abs() < 2) engine.rotateTilt(0, -(dyA + dyB) * 0.25);
            }
          } else if (_turning && !_twoD) {
            _pointers[e.pointer] = e.localPosition;
            engine.rotateTilt(e.delta.dx * 0.3, -e.delta.dy * 0.3);
          } else {
            _pointers[e.pointer] = e.localPosition;
            _velocity?.addPosition(e.timeStamp, e.localPosition);
            engine.pan(e.delta.dx, e.delta.dy);
          }
          _schedule();
        },
        onPointerSignal: (e) {
          if (e is PointerScrollEvent) {
            _engine?.zoomAround(-e.scrollDelta.dy / 300, e.localPosition.dx, e.localPosition.dy);
            _schedule();
          }
        },
        // Trackpads: two-finger scroll pans, pinch zooms around the focal point.
        onPointerPanZoomStart: (_) {
          _lastScale = 1;
          _lastRotation = 0;
        },
        onPointerPanZoomUpdate: (e) {
          _engine?.pan(e.panDelta.dx, e.panDelta.dy);
          if (e.rotation != _lastRotation && !_twoD) {
            _engine?.rotateTilt(-(e.rotation - _lastRotation) * 180 / pi, 0);
            _lastRotation = e.rotation;
          }
          if (e.scale > 0 && e.scale != _lastScale) {
            _engine?.zoomAround(log(e.scale / _lastScale) / ln2, e.localPosition.dx, e.localPosition.dy);
            _lastScale = e.scale;
          }
          _schedule();
        },
        child: GestureDetector(
          onDoubleTapDown: (d) {
            _engine?.zoomAround(1, d.localPosition.dx, d.localPosition.dy);
            _schedule();
          },
          onDoubleTap: () {},
          child: Stack(children: [
            Positioned.fill(
              child: _texture != null && _textureShown
                  ? Texture(textureId: _texture!, filterQuality: FilterQuality.none)
                  : _image == null
                      ? const ColoredBox(color: Color(0xfff3f1ec))
                      : RawImage(image: _image, fit: BoxFit.fill, filterQuality: FilterQuality.none),
            ),
            // Below the status bar and beside the camera on phones (the view's safe area).
            if (!_twoD) Positioned(
              right: 12 + MediaQuery.paddingOf(context).right,
              top: 12 + MediaQuery.paddingOf(context).top,
              child: Column(children: [
                _button(
                  context,
                  tooltip: _footprints ? 'Buildings and terrain in 3D' : 'Flat: footprints, no terrain (2D)',
                  onTap: () => setFootprints(!_footprints),
                  child: Text(_footprints ? '3D' : '2D', style: const TextStyle(fontWeight: FontWeight.w600)),
                ),
                const SizedBox(height: 8),
                _button(
                  context,
                  tooltip: 'North up',
                  onTap: _north,
                  child: Transform.rotate(
                    angle: -(_engine?.orientation.bearing ?? 0) * pi / 180,
                    child: CustomPaint(size: const Size(22, 22), painter: _Compass(Theme.of(context).brightness)),
                  ),
                ),
                const SizedBox(height: 8),
                _button(
                  context,
                  tooltip: 'Look straight down',
                  onTap: (_engine?.orientation.pitch ?? 0) > 0.01 ? _resetTilt : null,
                  child: Icon(Icons.vertical_align_bottom, size: 20,
                      color: (_engine?.orientation.pitch ?? 0) > 0.01 ? null : Theme.of(context).disabledColor),
                ),
              ]),
            ),
            Positioned(
              left: 8 + MediaQuery.paddingOf(context).left,
              bottom: 24 + MediaQuery.paddingOf(context).bottom,
              child: Text(_status, style: const TextStyle(fontSize: 10, color: Color(0xff555555))),
            ),
          ]),
        ),
      );
    });
  }
}

/// A compass needle pointing up (north, red) and down (south); the button turns it with the map.
class _Compass extends CustomPainter {
  final Brightness brightness;

  const _Compass(this.brightness);

  @override
  void paint(Canvas canvas, Size size) {
    final c = size.center(Offset.zero);
    final (w, h) = (size.width * 0.22, size.height * 0.5);
    final north = Path()
      ..moveTo(c.dx, c.dy - h)
      ..lineTo(c.dx + w, c.dy)
      ..lineTo(c.dx - w, c.dy)
      ..close();
    final south = Path()
      ..moveTo(c.dx, c.dy + h)
      ..lineTo(c.dx + w, c.dy)
      ..lineTo(c.dx - w, c.dy)
      ..close();
    canvas.drawPath(north, Paint()..color = const Color(0xffd0342c));
    canvas.drawPath(
        south, Paint()..color = brightness == Brightness.dark ? const Color(0xffb8bcc2) : const Color(0xff6b7078));
  }

  @override
  bool shouldRepaint(_Compass old) => old.brightness != brightness;
}
