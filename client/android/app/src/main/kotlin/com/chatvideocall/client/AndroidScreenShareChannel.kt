package com.chatvideocall.client

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.DisplayMetrics
import android.view.Surface
import android.view.WindowManager
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry

/**
 * Native Android 14+ `MethodChannel('chat.videocall/screen_share')` and
 * `EventChannel('chat.videocall/screen_share_events')` bridge managing MediaProjection consent,
 * MediaProjectionForegroundService ordering, and SurfaceTexture rendering (1..=4096).
 */
class AndroidScreenShareChannel(
  private val activity: Activity,
  private val context: Context,
  private val texturePool: GpuTexturePool,
  messenger: BinaryMessenger,
) : MethodChannel.MethodCallHandler,
  EventChannel.StreamHandler,
  MediaProjectionForegroundService.ProjectionListener {

  private data class CachedConsent(val resultCode: Int, val data: Intent)
  private data class PendingStart(
    val width: Int,
    val height: Int,
    val fps: Int,
    val bitrateKbps: Int,
    val dpiScalePercent: Int,
    val result: MethodChannel.Result,
  )

  private val methodChannel = MethodChannel(messenger, METHOD_CHANNEL_NAME)
  private val eventChannel = EventChannel(messenger, EVENT_CHANNEL_NAME)
  private val mainHandler = Handler(Looper.getMainLooper())
  private val lock = Any()

  private var eventSink: EventChannel.EventSink? = null
  private val pendingEvents = ArrayDeque<Map<String, Any?>>()

  private var cachedConsent: CachedConsent? = null
  private var pendingPermissionResult: MethodChannel.Result? = null
  private var pendingStart: PendingStart? = null
  private var pendingStartReply: PendingStart? = null

  private var activeTextureEntry: TextureRegistry.SurfaceTextureEntry? = null
  private var activeSurface: Surface? = null
  private var activeSourceId: String? = null

  init {
    methodChannel.setMethodCallHandler(this)
    eventChannel.setStreamHandler(this)
  }

  override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
    when (call.method) {
      "preflightPermission", "checkMacosScreenCaptureAccess" -> {
        val granted = synchronized(lock) { cachedConsent != null }
        result.success(
          mapOf(
            "granted" to granted,
            "requiresRestart" to false,
            "canOpenSettings" to false,
            "platform" to "android",
          )
        )
      }

      "requestPermission" -> handleRequestPermission(result)

      "openSystemSettings", "openMacosScreenCaptureSettings", "restartApp" -> {
        result.success(false)
      }

      "listSources" -> {
        val metrics = queryDisplayMetrics()
        result.success(
          listOf(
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
        )
      }

      "startScreenShare" -> handleStartScreenShare(call, result)

      "stopScreenShare" -> {
        val hadActive = activeTextureEntry != null || activeSourceId != null
        stopActiveShare(reason = "user_stopped", emitEvent = hadActive, stopService = true)
        result.success(true)
      }

      else -> result.notImplemented()
    }
  }

  fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
    if (requestCode != REQUEST_CODE_MEDIA_PROJECTION) {
      return false
    }
    val permResult = synchronized(lock) { pendingPermissionResult.also { pendingPermissionResult = null } }
    val startReq = synchronized(lock) { pendingStart.also { pendingStart = null } }

    if (resultCode == Activity.RESULT_OK && data != null) {
      val consent = CachedConsent(resultCode, Intent(data))
      if (permResult != null) {
        synchronized(lock) { cachedConsent = consent }
        permResult.success(mapOf("granted" to true, "platform" to "android"))
      }
      if (startReq != null) {
        launchForegroundProjection(consent, startReq)
      }
    } else {
      synchronized(lock) { cachedConsent = null }
      permResult?.success(
        mapOf(
          "granted" to false,
          "canceled" to true,
          "errorCode" to "ANDROID_MEDIA_PROJECTION_DENIED",
          "platform" to "android",
        )
      )
      startReq?.result?.error(
        "ANDROID_MEDIA_PROJECTION_DENIED",
        "User canceled MediaProjection permission",
        mapOf("canceled" to true),
      )
    }
    return true
  }

  override fun onProjectionStarted() {
    mainHandler.post {
      val start = synchronized(lock) { pendingStartReply.also { pendingStartReply = null } } ?: return@post
      val tid = activeTextureEntry?.id() ?: return@post
      emitEvent(
        mapOf(
          "type" to "screen_share_started",
          "sourceId" to ANDROID_SOURCE_ID,
          "title" to "Device Screen",
          "textureId" to tid,
          "width" to start.width,
          "height" to start.height,
          "dpiScalePercent" to start.dpiScalePercent,
        )
      )
      start.result.success(
        mapOf(
          "textureId" to tid,
          "sourceId" to ANDROID_SOURCE_ID,
          "title" to "Device Screen",
          "width" to start.width,
          "height" to start.height,
          "dpiScalePercent" to start.dpiScalePercent,
          "fps" to start.fps,
          "bitrateKbps" to start.bitrateKbps,
          "contentHint" to "detail",
          "canceled" to false,
        )
      )
    }
  }

  override fun onProjectionStopped(reason: String) {
    mainHandler.post {
      val hadActive = activeTextureEntry != null || activeSourceId != null
      stopActiveShare(reason = reason, emitEvent = hadActive, stopService = false)
    }
  }

  override fun onProjectionFailed(code: String, message: String) {
    mainHandler.post {
      val start = synchronized(lock) { pendingStartReply.also { pendingStartReply = null } }
      stopActiveShare(reason = "source_closed", emitEvent = false, stopService = false)
      start?.result?.error(code, message, null)
    }
  }

  override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
    synchronized(lock) {
      eventSink = events
      if (events != null && pendingEvents.isNotEmpty()) {
        pendingEvents.toList().forEach { events.success(it) }
        pendingEvents.clear()
      }
    }
  }

  override fun onCancel(arguments: Any?) {
    synchronized(lock) { eventSink = null }
  }

  fun dispose() {
    methodChannel.setMethodCallHandler(null)
    eventChannel.setStreamHandler(null)
    MediaProjectionForegroundService.clearListener(this)
    stopActiveShare(reason = "user_stopped", emitEvent = false, stopService = true)
    synchronized(lock) {
      eventSink = null
      pendingPermissionResult = null
      pendingStart = null
      pendingStartReply = null
      cachedConsent = null
    }
  }

  private fun handleRequestPermission(result: MethodChannel.Result) {
    val manager = context.getSystemService(MediaProjectionManager::class.java)
    if (manager == null) {
      result.error("PROJECTION_UNAVAILABLE", "MediaProjectionManager unavailable", null)
      return
    }
    synchronized(lock) {
      pendingPermissionResult?.error("SUPERSEDED", "Replaced by newer permission request", null)
      pendingPermissionResult = result
    }
    try {
      @Suppress("DEPRECATION")
      activity.startActivityForResult(manager.createScreenCaptureIntent(), REQUEST_CODE_MEDIA_PROJECTION)
    } catch (e: RuntimeException) {
      synchronized(lock) { pendingPermissionResult = null }
      result.error("ANDROID_MEDIA_PROJECTION_DENIED", "Unable to launch MediaProjection prompt", null)
    }
  }

  private fun handleStartScreenShare(call: MethodCall, result: MethodChannel.Result) {
    val metrics = queryDisplayMetrics()
    val reqW = call.argument<Number>("width")?.toLong() ?: metrics.widthPx.toLong()
    val reqH = call.argument<Number>("height")?.toLong() ?: metrics.heightPx.toLong()
    val (clampedW, clampedH) = GpuTexturePool.clampAspectPreserving(reqW, reqH)
    val fps = (call.argument<Number>("targetFps")?.toInt()
      ?: call.argument<Number>("maxFps")?.toInt()
      ?: 12).coerceIn(5, 15)
    val bitrateKbps = (call.argument<Number>("targetBitrateKbps")?.toInt()
      ?: call.argument<Number>("maxBitrateKbps")?.toInt()
      ?: 450).coerceIn(200, 800)

    val startReq = PendingStart(clampedW, clampedH, fps, bitrateKbps, metrics.dpiScalePercent, result)
    val consent = synchronized(lock) { cachedConsent.also { cachedConsent = null } }
    if (consent != null) {
      launchForegroundProjection(consent, startReq)
      return
    }

    val manager = context.getSystemService(MediaProjectionManager::class.java)
    if (manager == null) {
      result.error("PROJECTION_UNAVAILABLE", "MediaProjectionManager unavailable", null)
      return
    }
    synchronized(lock) {
      pendingStart?.result?.error("SUPERSEDED", "Replaced by newer startScreenShare call", null)
      pendingStart = startReq
    }
    try {
      @Suppress("DEPRECATION")
      activity.startActivityForResult(manager.createScreenCaptureIntent(), REQUEST_CODE_MEDIA_PROJECTION)
    } catch (e: RuntimeException) {
      synchronized(lock) { pendingStart = null }
      result.error("ANDROID_MEDIA_PROJECTION_DENIED", "Unable to launch MediaProjection prompt", null)
    }
  }

  private fun launchForegroundProjection(consent: CachedConsent, startReq: PendingStart) {
    stopActiveShare(reason = "user_stopped", emitEvent = false, stopService = true)

    val entry = texturePool.allocate(startReq.width.toLong(), startReq.height.toLong())
    if (entry == null) {
      startReq.result.error("TEXTURE_POOL_EXHAUSTED", "GPU texture pool unavailable or full", null)
      return
    }
    val surface = Surface(entry.surfaceTexture())
    activeTextureEntry = entry
    activeSurface = surface
    activeSourceId = ANDROID_SOURCE_ID
    synchronized(lock) { pendingStartReply = startReq }

    val started = MediaProjectionForegroundService.startSession(
      context = context,
      resultCode = consent.resultCode,
      data = consent.data,
      surface = surface,
      width = startReq.width,
      height = startReq.height,
      listener = this,
    )
    if (!started) {
      synchronized(lock) { pendingStartReply = null }
      stopActiveShare(reason = "source_closed", emitEvent = false, stopService = false)
      startReq.result.error("ANDROID_MEDIA_PROJECTION_DENIED", "Failed to start MediaProjection FGS", null)
    }
  }

  private fun stopActiveShare(reason: String, emitEvent: Boolean, stopService: Boolean) {
    if (stopService) {
      MediaProjectionForegroundService.stopSession(context)
    }
    val releasedTid = activeTextureEntry?.id()
    val releasedSid = activeSourceId
    activeSurface?.release()
    activeSurface = null
    if (releasedTid != null) {
      texturePool.release(releasedTid)
    }
    activeTextureEntry = null
    activeSourceId = null

    if (emitEvent) {
      val ev = buildMap<String, Any?> {
        put("type", "screen_share_stopped")
        put("reason", reason)
        if (!releasedSid.isNullOrEmpty()) put("sourceId", releasedSid)
        if (releasedTid != null) put("textureId", releasedTid)
      }
      emitEvent(ev)
    }
  }

  private fun emitEvent(payload: Map<String, Any?>) {
    mainHandler.post {
      synchronized(lock) {
        val sink = eventSink
        if (sink != null) {
          sink.success(payload)
        } else {
          if (pendingEvents.size >= 16) pendingEvents.removeFirst()
          pendingEvents.addLast(payload)
        }
      }
    }
  }

  private data class ScreenMetrics(val widthPx: Int, val heightPx: Int, val dpiScalePercent: Int)

  private fun queryDisplayMetrics(): ScreenMetrics {
    val wm = context.getSystemService(WindowManager::class.java)
    val dm = DisplayMetrics()
    @Suppress("DEPRECATION")
    wm?.defaultDisplay?.getRealMetrics(dm)
    val w = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && wm != null) {
      wm.currentWindowMetrics.bounds.width().coerceAtLeast(1)
    } else {
      dm.widthPixels.coerceAtLeast(1)
    }
    val h = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && wm != null) {
      wm.currentWindowMetrics.bounds.height().coerceAtLeast(1)
    } else {
      dm.heightPixels.coerceAtLeast(1)
    }
    val scalePct = (resourcesDisplayDensity(dm) * 100f).toInt().coerceAtLeast(100)
    return ScreenMetrics(w, h, scalePct)
  }

  private fun resourcesDisplayDensity(dm: DisplayMetrics): Float {
    val d = context.resources.displayMetrics.density
    return if (d > 0f) d else dm.density.coerceAtLeast(1f)
  }

  companion object {
    const val METHOD_CHANNEL_NAME = "chat.videocall/screen_share"
    const val EVENT_CHANNEL_NAME = "chat.videocall/screen_share_events"
    const val ANDROID_SOURCE_ID = "android:screen"
    const val REQUEST_CODE_MEDIA_PROJECTION = 43010
  }
}
