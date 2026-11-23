package com.chatvideocall.client

import io.flutter.view.TextureRegistry
import kotlin.math.min

/**
 * Shared thread-safe GPU SurfaceTexture pool clamped strictly to 1..=4096 (SEC-G2-L03).
 * Supports >= 18 simultaneous textures (1 local camera + 16 SFU remote tiles + 1 screen share).
 */
class GpuTexturePool(
  private val textureRegistry: TextureRegistry,
) {
  private val lock = Any()
  private val textures = HashMap<Long, TextureRegistry.SurfaceTextureEntry>()

  fun activeCount(): Int = synchronized(lock) { textures.size }

  fun allocate(width: Long, height: Long): TextureRegistry.SurfaceTextureEntry? {
    val entry = synchronized(lock) {
      if (textures.size >= MAX_CONCURRENT_TEXTURES) {
        return null
      }
      val w = clampDimension(width)
      val h = clampDimension(height)
      val created = textureRegistry.createSurfaceTexture()
      created.surfaceTexture().setDefaultBufferSize(w, h)
      textures[created.id()] = created
      created
    }
    return entry
  }

  fun release(textureId: Long): Boolean {
    val entry = synchronized(lock) { textures.remove(textureId) } ?: return false
    entry.release()
    return true
  }

  fun releaseAll() {
    val snapshot = synchronized(lock) {
      textures.values.toList().also { textures.clear() }
    }
    snapshot.forEach { it.release() }
  }

  companion object {
    const val MIN_DIM = 1
    const val MAX_DIM = 4096
    const val MAX_CONCURRENT_TEXTURES = 64

    fun clampDimension(value: Long): Int {
      return value.coerceIn(MIN_DIM.toLong(), MAX_DIM.toLong()).toInt()
    }

    fun clampAspectPreserving(width: Long, height: Long): Pair<Int, Int> {
      val safeW = width.coerceAtLeast(MIN_DIM.toLong())
      val safeH = height.coerceAtLeast(MIN_DIM.toLong())
      if (safeW <= MAX_DIM && safeH <= MAX_DIM) {
        return Pair(safeW.toInt(), safeH.toInt())
      }
      val scale = min(
        MAX_DIM.toDouble() / safeW.toDouble(),
        MAX_DIM.toDouble() / safeH.toDouble(),
      )
      return Pair(
        clampDimension((safeW * scale).toLong()),
        clampDimension((safeH * scale).toLong()),
      )
    }
  }
}
