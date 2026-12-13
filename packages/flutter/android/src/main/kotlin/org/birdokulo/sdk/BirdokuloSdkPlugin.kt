// SPDX-License-Identifier: MIT
// Surfaces for the map engine on Android, shown as Flutter textures without a copy (docs/map.md, "Flutter without a
// copy"). Dart asks for a texture of a size: the plugin makes a SurfaceProducer, turns its Surface into an
// ANativeWindow (BirdokuloNative, JNI in the engine's library) and hands the window's address back; the engine
// presents into it (birdokulo_map_new_for_surface, kind 4) and Flutter shows what arrives. When the producer takes
// its surface away (the app in the background) or has a new one, Dart is told ("surfaceCleanup",
// "surfaceAvailable"); windows go back with "release" once the engine no longer draws into them.
package org.birdokulo.sdk

import android.os.Handler
import android.os.Looper
import android.view.Surface
import io.flutter.embedding.engine.plugins.FlutterPlugin
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry

/** The JNI functions in the engine's library (crates/birdokulo-map-ffi/src/android.rs). */
object BirdokuloNative {
    init {
        System.loadLibrary("birdokulo_map_ffi")
    }

    /** The Surface's ANativeWindow with a reference of its own (0: none). */
    @JvmStatic external fun windowFromSurface(surface: Surface): Long

    /** Gives back a reference from [windowFromSurface]. */
    @JvmStatic external fun releaseWindow(window: Long)
}

/** One map's texture: its producer, the surface the engine draws into and the windows not yet given back. */
private class MapSurface(val producer: TextureRegistry.SurfaceProducer) {
    var surface: Surface? = null
    val windows = mutableSetOf<Long>()

    /** A window for the producer's surface now; 0 if it has none. */
    fun window(): Long {
        val s = producer.surface ?: return 0
        val w = BirdokuloNative.windowFromSurface(s)
        if (w != 0L) {
            surface = s
            windows.add(w)
        }
        return w
    }

    fun release(window: Long) {
        if (windows.remove(window)) BirdokuloNative.releaseWindow(window)
    }

    fun releaseAll() {
        windows.forEach { BirdokuloNative.releaseWindow(it) }
        windows.clear()
    }
}

class BirdokuloSdkPlugin : FlutterPlugin, MethodChannel.MethodCallHandler {
    private lateinit var channel: MethodChannel
    private lateinit var textures: TextureRegistry
    private val maps = mutableMapOf<Long, MapSurface>()
    private val main = Handler(Looper.getMainLooper())

    override fun onAttachedToEngine(binding: FlutterPlugin.FlutterPluginBinding) {
        textures = binding.textureRegistry
        channel = MethodChannel(binding.binaryMessenger, "birdokulo_sdk/texture")
        channel.setMethodCallHandler(this)
    }

    override fun onDetachedFromEngine(binding: FlutterPlugin.FlutterPluginBinding) {
        channel.setMethodCallHandler(null)
        maps.values.forEach {
            it.producer.release()
            it.releaseAll()
        }
        maps.clear()
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        val id = (call.argument<Number>("id"))?.toLong() ?: -1L
        val width = call.argument<Number>("width")?.toInt() ?: 0
        val height = call.argument<Number>("height")?.toInt() ?: 0
        try {
            when (call.method) {
                "create" -> create(width, height, result)
                "resize" -> {
                    val map = maps[id] ?: return result.error("surface", "no texture $id", null)
                    map.producer.setSize(width, height)
                    // The producer may make a new surface for the new size: then the engine gets its window.
                    val window = if (map.producer.surface !== map.surface) map.window() else 0L
                    result.success(mapOf("id" to id, "window" to window))
                }
                "release" -> {
                    maps[id]?.release(call.argument<Number>("window")?.toLong() ?: 0L)
                    result.success(null)
                }
                "dispose" -> {
                    maps.remove(id)?.let {
                        it.producer.release()
                        it.releaseAll()
                    }
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        } catch (e: Throwable) {
            // UnsatisfiedLinkError among them: Dart then draws into RGBA.
            result.error("surface", e.toString(), null)
        }
    }

    /** Channels are used on the platform thread: at once if this is it, else posted there. */
    private fun onMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) block() else main.post(block)
    }

    private fun create(width: Int, height: Int, result: MethodChannel.Result) {
        if (width <= 0 || height <= 0) return result.error("surface", "no surface of $width × $height", null)
        // Reset in the background: the surface (a frame's worth of buffers) goes while the app is not shown; the
        // engine draws a new frame when it comes back.
        val producer = textures.createSurfaceProducer(TextureRegistry.SurfaceLifecycle.resetInBackground)
        producer.setSize(width, height)
        val map = MapSurface(producer)
        val window = try {
            map.window()
        } catch (e: Throwable) {
            producer.release()
            throw e
        }
        if (window == 0L) {
            producer.release()
            return result.error("surface", "no window for the producer's surface", null)
        }
        val id = producer.id()
        maps[id] = map
        producer.setCallback(object : TextureRegistry.SurfaceProducer.Callback {
            override fun onSurfaceAvailable() {
                val w = map.window()
                if (w != 0L) onMain { channel.invokeMethod("surfaceAvailable", mapOf("id" to id, "window" to w)) }
            }

            override fun onSurfaceCleanup() {
                map.surface = null
                // The window keeps its own reference until Dart gives it back, so the engine never draws into
                // freed memory; frames presented meanwhile go nowhere.
                onMain { channel.invokeMethod("surfaceCleanup", mapOf("id" to id)) }
            }
        })
        result.success(mapOf("id" to id, "window" to window))
    }
}
