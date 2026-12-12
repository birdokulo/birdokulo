// SPDX-License-Identifier: AGPL-3.0-or-later
// Theme switcher of the demo: the engine's built-in themes (cigno, korvo, amtlich) and a style of one's
// own, pasted as JSON (format in docs/map.md, "Styles and themes"; the app is sandboxed, so it does
// not open files itself). BIRDOKULO_THEME (environment) picks a built-in theme by id, or reads a style file by path, at
// start.

import 'dart:io';

import 'package:flutter/material.dart';

import 'package:birdokulo_sdk/birdokulo_sdk.dart';

/// A button with the theme menu. `engine` gives the map's engine (null until it exists); `changed` is called after
/// every switch with the theme's background and whether it is dark, so the page can match its own controls.
class ThemePicker extends StatefulWidget {
  final MapEngine? Function() engine;
  final void Function(Color background, bool dark) changed;

  const ThemePicker({super.key, required this.engine, required this.changed});

  @override
  State<ThemePicker> createState() => ThemePickerState();
}

class ThemePickerState extends State<ThemePicker> {
  static const _custom = 'custom';

  /// Id and name of the engine's current theme (asked after every change; the engine is the only source).
  String _id = 'cigno';
  String _name = 'cigno';

  /// Applies BIRDOKULO_THEME, if set: a built-in id, or the path of a style file. Returns an error or null.
  String? applyEnvironment() {
    final wanted = Platform.environment['BIRDOKULO_THEME'];
    if (wanted == null || wanted.isEmpty) return null;
    if (wanted.endsWith('.json')) {
      try {
        return load(File(wanted).readAsStringSync());
      } on Object catch (e) {
        return '$wanted: $e';
      }
    }
    return select(wanted) ? null : 'unknown theme "$wanted"';
  }

  /// Switches to a built-in theme.
  bool select(String id) {
    final engine = widget.engine();
    if (engine == null || !engine.setTheme(id)) return false;
    _notify(engine);
    return true;
  }

  /// Loads a style; returns why it is invalid, or null.
  String? load(String json) {
    final engine = widget.engine();
    if (engine == null) return 'the map is not ready';
    final error = engine.loadTheme(json);
    if (error == null) _notify(engine);
    return error;
  }

  void _notify(MapEngine engine) {
    setState(() {
      _id = engine.themeId;
      _name = engine.themeName;
    });
    widget.changed(Color(engine.themeBackground), engine.themeIsDark);
  }

  Future<void> _paste() async {
    final text = TextEditingController();
    String? error;
    await showDialog<void>(
      context: context,
      builder: (context) => StatefulBuilder(
        builder: (context, setDialog) => AlertDialog(
          title: const Text('Style of your own'),
          content: SizedBox(
            width: 520,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const Text(
                  'Paste a style (JSON). Start from a built-in one: '
                  '{"birdokulo_style": 1, "extends": "cigno", "classes": {"motorway": {"color": "#3d6b8c"}}}',
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: text,
                  maxLines: 12,
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
                  decoration: const InputDecoration(border: OutlineInputBorder()),
                ),
                if (error != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 8),
                    child: Text(error!, style: TextStyle(color: Colors.red.shade700)),
                  ),
              ],
            ),
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
            FilledButton(
              onPressed: () {
                final e = load(text.text);
                if (e == null) {
                  Navigator.pop(context);
                } else {
                  setDialog(() => error = e);
                }
              },
              child: const Text('Apply'),
            ),
          ],
        ),
      ),
    );
    text.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final themes = MapEngine.themes;
    return Material(
      elevation: 3,
      borderRadius: BorderRadius.circular(8),
      child: PopupMenuButton<String>(
        tooltip: 'Map theme',
        onSelected: (id) => id == _custom ? _paste() : select(id),
        itemBuilder: (context) => [
          for (final (id, name) in themes) CheckedPopupMenuItem(value: id, checked: id == _id, child: Text(name)),
          const PopupMenuDivider(),
          const PopupMenuItem(value: _custom, child: Text('Paste a style…')),
        ],
        child: SizedBox(
          height: 40,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.layers_outlined, size: 18),
                const SizedBox(width: 6),
                Text(_name, style: const TextStyle(fontSize: 13)),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
