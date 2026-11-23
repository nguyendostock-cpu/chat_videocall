package com.chatvideocall.client

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Handler
import android.os.Looper
import android.view.Surface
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
    val width: Int, val height: Int, val fps: Int, val bitrateKbps: Int,
    val dpiScalePercent: Int, val result: MethodChannel.Result,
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
      "preflightPermission", "checkMacosScreenCaptureAccess" ->
        result.success(ScreenSharePayloads.preflightMap(synchronized(lock) { cachedConsent != null }))
      "requestPermission" -> handleRequestPermission(result)
      "openSystemSettings", "openMacosScreenCaptureSettings", "restartApp" -> result.success(false)
      "listSources" -> result.success(ScreenSharePayloads.sourceList(ScreenSharePayloads.queryDisplayMetrics(context)))
      "startScreenShare" -> handleStartScreenShare(call, result)
      "stopScreenShare" -> {
        val hadActive = synchronized(lock) { activeTextureEntry != null || activeSourceId != null }
        stopActiveShare(reason = "user_stopped", emitEvent = hadActive, stopService = true)
        result.success(true)
      }
      else -> result.notImplemented()
    }
  }

  fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
    if (requestCode != REQUEST_CODE_MEDIA_PROJECTION) return false
    val (permResult, startReq) = synchronized(lock) {
      Pair(pendingPermissionResult.also { pendingPermissionResult = null }, pendingStart.also { pendingStart = null })
    }
    if (resultCode != Activity.RESULT_OK || data == null) {
      synchronized(lock) { cachedConsent = null }
      permResult?.success(ScreenSharePayloads.deniedPermissionMap())
      startReq?.result?.error("ANDROID_MEDIA_PROJECTION_DENIED", "User canceled MediaProjection permission", mapOf("canceled" to true))
      return true
    }
    val consent = CachedConsent(resultCode, Intent(data))
    if (permResult != null) {
      synchronized(lock) { cachedConsent = consent }
      permResult.success(mapOf("granted" to true, "platform" to "android"))
    }
    if (startReq != null) launchForegroundProjection(consent, startReq)
    return true
  }

  override fun onProjectionStarted() {
    mainHandler.post {
      val (start, tid) = synchronized(lock) {
        Pair(pendingStartReply.also { pendingStartReply = null }, activeTextureEntry?.id())
      }
      if (start == null || tid == null) return@post
      emitEvent(ScreenSharePayloads.startedEvent(tid, start.width, start.height, start.dpiScalePercent))
      start.result.success(
        ScreenSharePayloads.startedResponse(tid, start.width, start.height, start.dpiScalePercent, start.fps, start.bitrateKbps)
      )
    }
  }

  override fun onProjectionStopped(reason: String) {
    mainHandler.post {
      val hadActive = synchronized(lock) { activeTextureEntry != null || activeSourceId != null }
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
    val queued = synchronized(lock) {
      eventSink = events
      if (events != null && pendingEvents.isNotEmpty()) pendingEvents.toList().also { pendingEvents.clear() } else emptyList()
    }
    if (events != null) queued.forEach { events.success(it) }
  }

  override fun onCancel(arguments: Any?) { synchronized(lock) { eventSink = null } }

  fun dispose() {
    methodChannel.setMethodCallHandler(null)
    eventChannel.setStreamHandler(null)
    MediaProjectionForegroundService.clearListener(this)
    stopActiveShare(reason = "user_stopped", emitEvent = false, stopService = true)
    synchronized(lock) {
      eventSink = null; pendingPermissionResult = null; pendingStart = null
      pendingStartReply = null; cachedConsent = null; pendingEvents.clear()
    }
  }

  private fun handleRequestPermission(result: MethodChannel.Result) {
    val manager = context.getSystemService(MediaProjectionManager::class.java)
    if (manager == null) { result.error("PROJECTION_UNAVAILABLE", "MediaProjectionManager unavailable", null); return }
    synchronized(lock) {
      pendingPermissionResult?.error("SUPERSEDED", "Replaced by newer permission request", null)
      pendingPermissionResult = result
    }
    launchConsentPrompt(manager, isPermissionOnly = true)
  }

  private fun handleStartScreenShare(call: MethodCall, result: MethodChannel.Result) {
    val metrics = ScreenSharePayloads.queryDisplayMetrics(context)
    val reqW = call.argument<Number>("width")?.toLong() ?: metrics.widthPx.toLong()
    val reqH = call.argument<Number>("height")?.toLong() ?: metrics.heightPx.toLong()
    val (clampedW, clampedH) = GpuTexturePool.clampAspectPreserving(reqW, reqH)
    val fps = (call.argument<Number>("targetFps")?.toInt() ?: call.argument<Number>("maxFps")?.toInt() ?: 12).coerceIn(5, 15)
    val bitrateKbps = (call.argument<Number>("targetBitrateKbps")?.toInt() ?: call.argument<Number>("maxBitrateKbps")?.toInt() ?: 450).coerceIn(200, 800)

    val startReq = PendingStart(clampedW, clampedH, fps, bitrateKbps, metrics.dpiScalePercent, result)
    val consent = synchronized(lock) { cachedConsent.also { cachedConsent = null } }
    if (consent != null) { launchForegroundProjection(consent, startReq); return }

    val manager = context.getSystemService(MediaProjectionManager::class.java)
    if (manager == null) { result.error("PROJECTION_UNAVAILABLE", "MediaProjectionManager unavailable", null); return }
    synchronized(lock) {
      pendingStart?.result?.error("SUPERSEDED", "Replaced by newer startScreenShare call", null)
      pendingStart = startReq
    }
    launchConsentPrompt(manager, isPermissionOnly = false, fallbackResult = result)
  }

  private fun launchConsentPrompt(manager: MediaProjectionManager, isPermissionOnly: Boolean, fallbackResult: MethodChannel.Result? = null) {
    try {
      @Suppress("DEPRECATION")
      activity.startActivityForResult(manager.createScreenCaptureIntent(), REQUEST_CODE_MEDIA_PROJECTION)
    } catch (_: RuntimeException) {
      val resultToError = synchronized(lock) {
        if (isPermissionOnly) pendingPermissionResult.also { pendingPermissionResult = null }
        else { pendingStart = null; fallbackResult }
      }
      resultToError?.error("ANDROID_MEDIA_PROJECTION_DENIED", "Unable to launch MediaProjection prompt", null)
    }
  }

  private fun launchForegroundProjection(consent: CachedConsent, startReq: PendingStart) {
    stopActiveShare(reason = "user_stopped", emitEvent = false, stopService = true)
    val entry = texturePool.allocate(startReq.width.toLong(), startReq.height.toLong())
    if (entry == null) { startReq.result.error("TEXTURE_POOL_EXHAUSTED", "GPU texture pool unavailable or full", null); return }
    val surface = Surface(entry.surfaceTexture())
    synchronized(lock) {
      activeTextureEntry = entry; activeSurface = surface
      activeSourceId = ANDROID_SOURCE_ID; pendingStartReply = startReq
    }
    val started = MediaProjectionForegroundService.startSession(
      context = context, resultCode = consent.resultCode, data = consent.data,
      surface = surface, width = startReq.width, height = startReq.height, listener = this,
    )
    if (!started) {
      synchronized(lock) { pendingStartReply = null }
      stopActiveShare(reason = "source_closed", emitEvent = false, stopService = false)
      startReq.result.error("ANDROID_MEDIA_PROJECTION_DENIED", "Failed to start MediaProjection FGS", null)
    }
  }

  @Synchronized
  private fun detachActiveResources(): Pair<Long?, String?> {
    val releasedTid = activeTextureEntry?.id()
    val releasedSid = activeSourceId
    activeSurface?.release()
    activeSurface = null; activeTextureEntry = null; activeSourceId = null
    return Pair(releasedTid, releasedSid)
  }

  private fun stopActiveShare(reason: String, emitEvent: Boolean, stopService: Boolean) {
    if (stopService) MediaProjectionForegroundService.stopSession(context)
    val (releasedTid, releasedSid) = synchronized(lock) { detachActiveResources() }
    if (releasedTid != null) texturePool.release(releasedTid)
    if (emitEvent) emitEvent(ScreenSharePayloads.stoppedEvent(reason, releasedSid, releasedTid))
  }

  private fun emitEvent(payload: Map<String, Any?>) {
    mainHandler.post {
      val sink = synchronized(lock) {
        val current = eventSink
        if (current == null) {
          if (pendingEvents.size >= 16) pendingEvents.removeFirst()
          pendingEvents.addLast(payload)
        }
        current
      }
      sink?.success(payload)
    }
  }

  companion object {
    const val METHOD_CHANNEL_NAME = "chat.videocall/screen_share"
    const val EVENT_CHANNEL_NAME = "chat.videocall/screen_share_events"
    const val ANDROID_SOURCE_ID = ScreenSharePayloads.ANDROID_SOURCE_ID
    const val REQUEST_CODE_MEDIA_PROJECTION = 43010
  }
}
