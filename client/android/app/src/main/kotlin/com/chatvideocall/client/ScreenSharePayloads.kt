package com.chatvideocall.client

import android.content.Context
import android.os.Build
import android.util.DisplayMetrics
import android.view.WindowManager

internal data class ScreenMetrics(
  val widthPx: Int,
  val heightPx: Int,
  val dpiScalePercent: Int,
)

internal object ScreenSharePayloads {
  const val ANDROID_SOURCE_ID = "android:screen"

  fun queryDisplayMetrics(context: Context): ScreenMetrics {
    val wm = context.getSystemService(WindowManager::class.java)
    val dm = DisplayMetrics()
    @Suppress("DEPRECATION")
    wm?.defaultDisplay?.getRealMetrics(dm)
    val useWindowMetrics = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && wm != null
    val w = if (useWindowMetrics) {
      wm!!.currentWindowMetrics.bounds.width().coerceAtLeast(1)
    } else {
      dm.widthPixels.coerceAtLeast(1)
    }
    val h = if (useWindowMetrics) {
      wm!!.currentWindowMetrics.bounds.height().coerceAtLeast(1)
    } else {
      dm.heightPixels.coerceAtLeast(1)
    }
    val density = context.resources.displayMetrics.density.let {
      if (it > 0f) it else dm.density.coerceAtLeast(1f)
    }
    val scalePct = (density * 100f).toInt().coerceAtLeast(100)
    return ScreenMetrics(w, h, scalePct)
  }

  fun preflightMap(granted: Boolean): Map<String, Any?> = mapOf(
    "granted" to granted,
    "requiresRestart" to false,
    "canOpenSettings" to false,
    "platform" to "android",
  )

  fun deniedPermissionMap(): Map<String, Any?> = mapOf(
    "granted" to false,
    "canceled" to true,
    "errorCode" to "ANDROID_MEDIA_PROJECTION_DENIED",
    "platform" to "android",
  )

  fun sourceList(metrics: ScreenMetrics): List<Map<String, Any?>> = listOf(
    mapOf(
      "id" to ANDROID_SOURCE_ID,
      "sourceId" to ANDROID_SOURCE_ID,
      "title" to "Device Screen",
      "kind" to "display",
      "isWindow" to false,
      "isPrimary" to true,
      "width" to metrics.widthPx,
      "height" to metrics.heightPx,
      "dpiScalePercent" to metrics.dpiScalePercent,
    )
  )

  fun startedEvent(textureId: Long, width: Int, height: Int, dpiScalePercent: Int): Map<String, Any?> = mapOf(
    "type" to "screen_share_started",
    "sourceId" to ANDROID_SOURCE_ID,
    "title" to "Device Screen",
    "textureId" to textureId,
    "width" to width,
    "height" to height,
    "dpiScalePercent" to dpiScalePercent,
  )

  fun startedResponse(
    textureId: Long,
    width: Int,
    height: Int,
    dpiScalePercent: Int,
    fps: Int,
    bitrateKbps: Int,
  ): Map<String, Any?> = mapOf(
    "textureId" to textureId,
    "sourceId" to ANDROID_SOURCE_ID,
    "title" to "Device Screen",
    "width" to width,
    "height" to height,
    "dpiScalePercent" to dpiScalePercent,
    "fps" to fps,
    "bitrateKbps" to bitrateKbps,
    "contentHint" to "detail",
    "canceled" to false,
  )

  fun stoppedEvent(reason: String, sourceId: String?, textureId: Long?): Map<String, Any?> = buildMap {
    put("type", "screen_share_stopped")
    put("reason", reason)
    if (!sourceId.isNullOrEmpty()) put("sourceId", sourceId)
    if (textureId != null) put("textureId", textureId)
  }
}
