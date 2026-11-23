package com.chatvideocall.client

import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry
import java.util.concurrent.ConcurrentHashMap

/**
 * Provides 0-copy SurfaceTexture registration for Flutter `Texture(textureId: ...)`
 * video renderers over `chat.videocall/webrtc_media`.
 */
class WebRtcMediaChannel(
  private val textureRegistry: TextureRegistry,
  messenger: BinaryMessenger,
) : MethodChannel.MethodCallHandler {

  private val channel = MethodChannel(messenger, CHANNEL_NAME)
  private val textures = ConcurrentHashMap<Long, TextureRegistry.SurfaceTextureEntry>()

  init {
    channel.setMethodCallHandler(this)
  }

  override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
    when (call.method) {
      METHOD_CREATE_TEXTURE -> {
        val entry = textureRegistry.createSurfaceTexture()
        val width = (call.argument<Int>("width") ?: 640).coerceAtLeast(1)
        val height = (call.argument<Int>("height") ?: 360).coerceAtLeast(1)
        entry.surfaceTexture().setDefaultBufferSize(width, height)
        val textureId = entry.id()
        textures[textureId] = entry
        result.success(textureId)
      }

      METHOD_DISPOSE_TEXTURE -> {
        val rawId = call.argument<Number>("textureId")
        if (rawId == null) {
          result.success(false)
          return
        }
        val entry = textures.remove(rawId.toLong())
        entry?.release()
        result.success(entry != null)
      }

      else -> result.notImplemented()
    }
  }

  fun dispose() {
    channel.setMethodCallHandler(null)
    val snapshot = textures.values.toList()
    textures.clear()
    for (entry in snapshot) {
      entry.release()
    }
  }

  companion object {
    const val CHANNEL_NAME = "chat.videocall/webrtc_media"
    const val METHOD_CREATE_TEXTURE = "createRendererTexture"
    const val METHOD_DISPOSE_TEXTURE = "disposeRendererTexture"
  }
}
