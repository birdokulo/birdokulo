// SPDX-License-Identifier: MIT
// IOSurfaces for the map engine, shown as Flutter textures without a copy (iOS, macOS; docs/map.md, "Flutter without
// a copy"). Dart asks for a texture of a size: the plugin makes three IOSurface-backed, Metal-compatible
// CVPixelBuffers in 8-bit BGRA, registers a texture and hands back the IOSurfaces' addresses; the engine draws into
// them (birdokulo_map_new_for_iosurfaces) and Dart says which one is done ("frame"), which this texture then gives
// Flutter. Nothing is copied: Flutter's compositor reads the IOSurface the GPU drew into.

import CoreVideo
import IOSurface

#if os(iOS)
  import Flutter
#elseif os(macOS)
  import FlutterMacOS
#endif

/// One map's texture: its pixel buffers, and the one to show.
final class MapTexture: NSObject, FlutterTexture {
  private let lock = NSLock()
  private var buffers: [CVPixelBuffer] = []
  /// Buffers made for a new size, shown from the first frame drawn into them (until then the old ones stay).
  private var next: [CVPixelBuffer]?
  private var shown = 0

  /// Makes `count` buffers of `width` × `height`; the IOSurfaces' addresses, or nil.
  func make(width: Int, height: Int, count: Int) -> [Int]? {
    let attributes: [String: Any] = [
      kCVPixelBufferIOSurfacePropertiesKey as String: [String: Any](),
      kCVPixelBufferMetalCompatibilityKey as String: true,
    ]
    var made: [CVPixelBuffer] = []
    for _ in 0..<count {
      var buffer: CVPixelBuffer?
      let status = CVPixelBufferCreate(
        kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA, attributes as CFDictionary, &buffer)
      guard status == kCVReturnSuccess, let b = buffer, CVPixelBufferGetIOSurface(b) != nil else { return nil }
      made.append(b)
    }
    lock.lock()
    next = made
    lock.unlock()
    // The engine keeps references of its own to the IOSurfaces.
    return made.map { Int(bitPattern: CVPixelBufferGetIOSurface($0)!.toOpaque()) }
  }

  /// The buffer the engine has finished: shown from the next frame on.
  func show(_ index: Int) {
    lock.lock()
    if let n = next {
      buffers = n
      next = nil
    }
    if index >= 0 && index < buffers.count { shown = index }
    lock.unlock()
  }

  /// Called by Flutter's raster thread.
  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.lock()
    defer { lock.unlock() }
    guard shown < buffers.count else { return nil }
    return Unmanaged.passRetained(buffers[shown])
  }
}

public class BirdokuloSdkPlugin: NSObject, FlutterPlugin {
  private let textures: FlutterTextureRegistry
  private var maps: [Int64: MapTexture] = [:]

  init(textures: FlutterTextureRegistry) {
    self.textures = textures
  }

  public static func register(with registrar: FlutterPluginRegistrar) {
    #if os(iOS)
      let (messenger, textures) = (registrar.messenger(), registrar.textures())
    #else
      let (messenger, textures) = (registrar.messenger, registrar.textures)
    #endif
    let channel = FlutterMethodChannel(name: "birdokulo_sdk/texture", binaryMessenger: messenger)
    registrar.addMethodCallDelegate(BirdokuloSdkPlugin(textures: textures), channel: channel)
  }

  public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let id = (args["id"] as? NSNumber)?.int64Value ?? -1
    let width = (args["width"] as? NSNumber)?.intValue ?? 0
    let height = (args["height"] as? NSNumber)?.intValue ?? 0
    switch call.method {
    case "create":
      let texture = MapTexture()
      guard width > 0, height > 0, let surfaces = texture.make(width: width, height: height, count: 3) else {
        return result(FlutterError(code: "surface", message: "no IOSurface of \(width) × \(height)", details: nil))
      }
      let id = textures.register(texture)
      maps[id] = texture
      result(["id": id, "surfaces": surfaces])
    case "resize":
      guard let texture = maps[id], width > 0, height > 0,
        let surfaces = texture.make(width: width, height: height, count: 3)
      else {
        return result(FlutterError(code: "surface", message: "no IOSurface of \(width) × \(height)", details: nil))
      }
      result(["id": id, "surfaces": surfaces])
    case "frame":
      maps[id]?.show((args["index"] as? NSNumber)?.intValue ?? 0)
      textures.textureFrameAvailable(id)
      result(nil)
    case "dispose":
      if maps.removeValue(forKey: id) != nil { textures.unregisterTexture(id) }
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}
