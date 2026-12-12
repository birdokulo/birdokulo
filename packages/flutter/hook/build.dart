// SPDX-License-Identifier: MIT
// The build hook: bundles the map engine's native library (crates/birdokulo-map-ffi) with the app, as the code asset
// package:birdokulo_sdk/birdokulo_map_ffi that lib/src/engine.dart binds to.
//
// Inside the birdokulo repository it builds the library with cargo (for the target Flutter asks for). From pub.dev it
// downloads the library of this version from the GitHub release (v<version>) and checks it against the SHA-256 in
// hook/hashes.json, which the release writes into the package; a file that does not match is never used.
//
// Platforms: macOS arm64 and x64, iOS arm64 (device and simulator), Android arm64, x64 and armv7, Windows x64 and
// arm64, Linux x64 and arm64.

import 'dart:convert';
import 'dart:io';

import 'package:code_assets/code_assets.dart';
import 'package:crypto/crypto.dart';
import 'package:hooks/hooks.dart';

const _releases = 'https://github.com/birdokulo/birdokulo/releases/download';

void main(List<String> args) async {
  await build(args, (input, output) async {
    if (!input.config.buildCodeAssets) return;
    final target = _Target.of(input.config.code);
    final repo = input.packageRoot.resolve('../../');
    final crate = File.fromUri(repo.resolve('crates/birdokulo-map-ffi/Cargo.toml'));
    final File library;
    if (crate.existsSync()) {
      library = await _cargo(repo, target, input.config.code);
      // Every file of the crates the library is built from: a directory counts as changed only when an entry is
      // added or removed, not when a file in it changes.
      for (final name in ['birdokulo-map', 'birdokulo-map-format', 'birdokulo-map-ffi']) {
        final dir = Directory.fromUri(repo.resolve('crates/$name/'));
        for (final entity in dir.listSync(recursive: true)) {
          if (entity is File) output.dependencies.add(entity.uri);
        }
      }
      output.dependencies
        ..add(repo.resolve('Cargo.toml'))
        ..add(repo.resolve('Cargo.lock'));
    } else {
      library = await _download(input.packageRoot, input.outputDirectoryShared, target);
      output.dependencies.add(input.packageRoot.resolve('hook/hashes.json'));
    }
    output.assets.code.add(
      CodeAsset(
        package: input.packageName,
        name: 'birdokulo_map_ffi',
        linkMode: DynamicLoadingBundled(),
        file: library.uri,
      ),
    );
  });
}

/// One platform the library is built for: its name in the release (`macos-arm64`), Rust's target triple, the
/// library's file name and, for Android, the prefix of the NDK's clang (`aarch64-linux-android` + API level).
class _Target {
  final String name;
  final String triple;
  final String file;
  final String? ndk;

  const _Target(this.name, this.triple, this.file, [this.ndk]);

  static _Target of(CodeConfig code) {
    final os = code.targetOS;
    final arch = code.targetArchitecture;
    const dylib = 'libbirdokulo_map_ffi.dylib';
    const so = 'libbirdokulo_map_ffi.so';
    if (os == OS.macOS && arch == Architecture.arm64) {
      return const _Target('macos-arm64', 'aarch64-apple-darwin', dylib);
    }
    if (os == OS.macOS && arch == Architecture.x64) {
      return const _Target('macos-x64', 'x86_64-apple-darwin', dylib);
    }
    if (os == OS.iOS && arch == Architecture.arm64) {
      return code.iOS.targetSdk == IOSSdk.iPhoneSimulator
          ? const _Target('ios-sim-arm64', 'aarch64-apple-ios-sim', dylib)
          : const _Target('ios-arm64', 'aarch64-apple-ios', dylib);
    }
    if (os == OS.android && arch == Architecture.arm64) {
      return const _Target('android-arm64', 'aarch64-linux-android', so, 'aarch64-linux-android');
    }
    if (os == OS.android && arch == Architecture.x64) {
      return const _Target('android-x64', 'x86_64-linux-android', so, 'x86_64-linux-android');
    }
    if (os == OS.android && arch == Architecture.arm) {
      return const _Target('android-armv7', 'armv7-linux-androideabi', so, 'armv7a-linux-androideabi');
    }
    if (os == OS.windows && arch == Architecture.x64) {
      return const _Target('windows-x64', 'x86_64-pc-windows-msvc', 'birdokulo_map_ffi.dll');
    }
    if (os == OS.windows && arch == Architecture.arm64) {
      return const _Target('windows-arm64', 'aarch64-pc-windows-msvc', 'birdokulo_map_ffi.dll');
    }
    if (os == OS.linux && arch == Architecture.x64) {
      return const _Target('linux-x64', 'x86_64-unknown-linux-gnu', so);
    }
    if (os == OS.linux && arch == Architecture.arm64) {
      return const _Target('linux-arm64', 'aarch64-unknown-linux-gnu', so);
    }
    throw UnsupportedError(
      'birdokulo_sdk has no map engine for $os on $arch: it is built for macOS arm64/x64, iOS arm64, Android '
      'arm64/x64/armv7, Windows x64/arm64 and Linux x64/arm64 – ask at https://github.com/birdokulo/birdokulo/issues',
    );
  }

  /// The file's name in the GitHub release: `birdokulo_map_ffi-macos-arm64.dylib`.
  String get asset => 'birdokulo_map_ffi-$name${file.substring(file.lastIndexOf('.'))}';
}

/// In the repository: cargo builds the library for the target (its Rust target must be installed: `rustup target add`).
/// For Android it links with the NDK's clang that Flutter names, for the API level Flutter asks for (the 16 KB page
/// alignment of 64-bit Android comes from the repository's .cargo/config.toml).
Future<File> _cargo(Uri repo, _Target target, CodeConfig code) async {
  final environment = <String, String>{};
  final cc = code.cCompiler;
  final ndk = target.ndk;
  if (code.targetOS == OS.android && cc != null && ndk != null) {
    final bin = File.fromUri(cc.compiler).parent.path;
    final clang = '$bin/$ndk${code.android.targetNdkApi}-clang';
    final triple = target.triple.replaceAll('-', '_');
    environment['CARGO_TARGET_${triple.toUpperCase()}_LINKER'] = clang;
    environment['CC_$triple'] = clang;
    environment['AR_$triple'] = cc.archiver.toFilePath();
  }
  final result = await Process.run(
    'cargo',
    ['build', '--release', '--locked', '-p', 'birdokulo-map-ffi', '--target', target.triple],
    workingDirectory: repo.toFilePath(),
    environment: environment,
  );
  if (result.exitCode != 0) {
    throw Exception('cargo could not build birdokulo-map-ffi for ${target.triple} '
        '(rustup target add ${target.triple}?):\n${result.stderr}');
  }
  return File.fromUri(repo.resolve('target/${target.triple}/release/${target.file}'));
}

/// From pub.dev: the release's library for the target, checked against hook/hashes.json; kept between builds.
Future<File> _download(Uri package, Uri shared, _Target target) async {
  final hashes = jsonDecode(await File.fromUri(package.resolve('hook/hashes.json')).readAsString()) as Map<String, dynamic>;
  final version = hashes['version'] as String;
  final expected = (hashes['sha256'] as Map<String, dynamic>)[target.name] as String?;
  if (expected == null) throw UnsupportedError('birdokulo_sdk $version has no map engine for ${target.name}');

  final dir = Directory.fromUri(shared.resolve('$version/${target.name}/'));
  final file = File('${dir.path}${target.file}');
  if (file.existsSync() && sha256.convert(await file.readAsBytes()).toString() == expected) return file;

  final url = Uri.parse('$_releases/v$version/${target.asset}');
  final client = HttpClient();
  try {
    final response = await (await client.getUrl(url)).close();
    if (response.statusCode != HttpStatus.ok) {
      throw HttpException('could not download the map engine: HTTP ${response.statusCode}', uri: url);
    }
    final bytes = <int>[];
    await response.forEach(bytes.addAll);
    final actual = sha256.convert(bytes).toString();
    if (actual != expected) {
      throw Exception('the map engine from $url does not match hook/hashes.json (SHA-256 $actual, expected $expected)');
    }
    await dir.create(recursive: true);
    final part = File('${file.path}.part');
    await part.writeAsBytes(bytes, flush: true);
    await part.rename(file.path);
    return file;
  } finally {
    client.close();
  }
}
