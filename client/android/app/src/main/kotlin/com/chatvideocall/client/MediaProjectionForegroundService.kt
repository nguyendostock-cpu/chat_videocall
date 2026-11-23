package com.chatvideocall.client

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import android.view.Surface
import androidx.core.app.ServiceCompat

/**
 * Android 14+ (API 34/35) compliant foreground service for MediaProjection screen sharing.
 * Enforces the mandatory sequence:
 * 1) User grants consent via MediaProjectionManager.createScreenCaptureIntent()
 * 2) ServiceCompat.startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
 * 3) mediaProjectionManager.getMediaProjection(resultCode, data) & MediaProjection.Callback.onStop
 */
class MediaProjectionForegroundService : Service() {

  private val mainHandler = Handler(Looper.getMainLooper())
  private var mediaProjection: MediaProjection? = null
  private var virtualDisplay: VirtualDisplay? = null
  private var projectionCallback: MediaProjection.Callback? = null

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    when (intent?.action) {
      ACTION_STOP_PROJECTION -> {
        teardownProjection(reason = "user_stopped", notifyChannel = false)
        stopSelf()
        return START_NOT_STICKY
      }

      ACTION_STOP_FROM_NOTIFICATION -> {
        teardownProjection(reason = "user_stopped", notifyChannel = true)
        stopSelf()
        return START_NOT_STICKY
      }

      ACTION_START_PROJECTION -> {
        startProjectionSafely(intent)
        return START_NOT_STICKY
      }

      else -> {
        stopSelf(startId)
        return START_NOT_STICKY
      }
    }
  }

  override fun onDestroy() {
    teardownProjection(reason = "source_closed", notifyChannel = false)
    super.onDestroy()
  }

  private fun startProjectionSafely(intent: Intent) {
    ensureScreenShareChannel(this)
    val notification = buildScreenShareNotification()

    // MANDATORY Android 14+: startForeground with FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
    // MUST run BEFORE calling mediaProjectionManager.getMediaProjection(...).
    try {
      val fgsType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
      } else {
        0
      }
      ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, fgsType)
    } catch (sec: SecurityException) {
      Log.e(TAG, "Blocked SecurityException on startForeground(MEDIA_PROJECTION)")
      activeListener?.onProjectionFailed("ANDROID_MEDIA_PROJECTION_DENIED", "Foreground service permission denied")
      stopSelf()
      return
    } catch (illegal: IllegalStateException) {
      Log.e(TAG, "Foreground service start blocked by OS state")
      activeListener?.onProjectionFailed("ANDROID_MEDIA_PROJECTION_DENIED", "Foreground service unavailable")
      stopSelf()
      return
    }

    val pending = synchronized(sessionLock) { pendingStartRequest.also { pendingStartRequest = null } }
    if (pending == null || pending.resultCode != Activity.RESULT_OK) {
      stopForegroundCleanly()
      stopSelf()
      activeListener?.onProjectionFailed("ANDROID_MEDIA_PROJECTION_DENIED", "Missing MediaProjection user consent")
      return
    }

    val manager = getSystemService(MediaProjectionManager::class.java)
    if (manager == null) {
      stopForegroundCleanly()
      stopSelf()
      activeListener?.onProjectionFailed("PROJECTION_UNAVAILABLE", "MediaProjectionManager unavailable")
      return
    }

    try {
      val projection = manager.getMediaProjection(pending.resultCode, pending.data)
      if (projection == null) {
        stopForegroundCleanly()
        stopSelf()
        activeListener?.onProjectionFailed("ANDROID_MEDIA_PROJECTION_DENIED", "getMediaProjection returned null")
        return
      }
      mediaProjection = projection

      val callback = object : MediaProjection.Callback() {
        override fun onStop() {
          teardownProjection(reason = "source_closed", notifyChannel = true)
          stopSelf()
        }
      }
      projectionCallback = callback
      projection.registerCallback(callback, mainHandler)

      val densityDpi = resources.displayMetrics.densityDpi.coerceAtLeast(160)
      virtualDisplay = projection.createVirtualDisplay(
        "ChatScreenShareDisplay",
        pending.width,
        pending.height,
        densityDpi,
        DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
        pending.surface,
        null,
        mainHandler,
      )
      activeListener?.onProjectionStarted()
    } catch (sec: SecurityException) {
      Log.e(TAG, "Blocked SecurityException inside getMediaProjection/createVirtualDisplay")
      teardownProjection(reason = "source_closed", notifyChannel = false)
      stopSelf()
      activeListener?.onProjectionFailed("ANDROID_MEDIA_PROJECTION_DENIED", "MediaProjection consent invalid or reused")
    }
  }

  private fun teardownProjection(reason: String, notifyChannel: Boolean) {
    virtualDisplay?.release()
    virtualDisplay = null

    val projection = mediaProjection
    mediaProjection = null
    val callback = projectionCallback
    projectionCallback = null
    if (projection != null) {
      if (callback != null) {
        try {
          projection.unregisterCallback(callback)
        } catch (_: RuntimeException) {}
      }
      try {
        projection.stop()
      } catch (_: RuntimeException) {}
    }

    stopForegroundCleanly()
    if (notifyChannel) {
      activeListener?.onProjectionStopped(reason)
    }
  }

  private fun stopForegroundCleanly() {
    try {
      ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
    } catch (_: RuntimeException) {}
  }

  private fun buildScreenShareNotification(): Notification {
    val openIntent = Intent(this, MainActivity::class.java).apply {
      flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
    }
    val openPending = PendingIntent.getActivity(
      this,
      REQUEST_CODE_OPEN,
      openIntent,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    val stopIntent = Intent(this, MediaProjectionForegroundService::class.java).apply {
      action = ACTION_STOP_FROM_NOTIFICATION
    }
    val stopPending = PendingIntent.getService(
      this,
      REQUEST_CODE_STOP,
      stopIntent,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    return Notification.Builder(this, CHANNEL_ID)
      .setSmallIcon(android.R.drawable.presence_video_online)
      .setContentTitle("Screen sharing active")
      .setContentText("Tap Stop to end screen sharing")
      .setOngoing(true)
      .setContentIntent(openPending)
      .addAction(Notification.Action.Builder(null, "Stop", stopPending).build())
      .build()
  }

  interface ProjectionListener {
    fun onProjectionStarted()
    fun onProjectionStopped(reason: String)
    fun onProjectionFailed(code: String, message: String)
  }

  private data class StartRequest(
    val resultCode: Int,
    val data: Intent,
    val surface: Surface,
    val width: Int,
    val height: Int,
  )

  companion object {
    private const val TAG = "MediaProjectionFgs"
    private const val CHANNEL_ID = "chat_videocall_screen_share"
    private const val NOTIFICATION_ID = 43001
    private const val REQUEST_CODE_OPEN = 4301
    private const val REQUEST_CODE_STOP = 4302

    const val ACTION_START_PROJECTION = "com.chatvideocall.client.action.START_MEDIA_PROJECTION"
    const val ACTION_STOP_PROJECTION = "com.chatvideocall.client.action.STOP_MEDIA_PROJECTION"
    const val ACTION_STOP_FROM_NOTIFICATION = "com.chatvideocall.client.action.STOP_PROJECTION_NOTIF"

    private val sessionLock = Any()
    private var pendingStartRequest: StartRequest? = null
    @Volatile
    private var activeListener: ProjectionListener? = null

    fun startSession(
      context: Context,
      resultCode: Int,
      data: Intent,
      surface: Surface,
      width: Int,
      height: Int,
      listener: ProjectionListener,
    ): Boolean {
      synchronized(sessionLock) {
        activeListener = listener
        pendingStartRequest = StartRequest(resultCode, data, surface, width, height)
      }
      val intent = Intent(context, MediaProjectionForegroundService::class.java).apply {
        action = ACTION_START_PROJECTION
      }
      return try {
        context.startForegroundService(intent)
        true
      } catch (e: SecurityException) {
        synchronized(sessionLock) { pendingStartRequest = null }
        false
      } catch (e: IllegalStateException) {
        synchronized(sessionLock) { pendingStartRequest = null }
        false
      }
    }

    fun stopSession(context: Context) {
      synchronized(sessionLock) {
        pendingStartRequest = null
      }
      val intent = Intent(context, MediaProjectionForegroundService::class.java).apply {
        action = ACTION_STOP_PROJECTION
      }
      context.stopService(intent)
    }

    fun clearListener(listener: ProjectionListener) {
      synchronized(sessionLock) {
        if (activeListener === listener) {
          activeListener = null
        }
      }
    }

    private fun ensureScreenShareChannel(context: Context) {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      if (manager.getNotificationChannel(CHANNEL_ID) != null) return
      val channel = NotificationChannel(
        CHANNEL_ID,
        "Screen Sharing",
        NotificationManager.IMPORTANCE_LOW,
      ).apply {
        description = "Active screen sharing status"
        setShowBadge(false)
      }
      manager.createNotificationChannel(channel)
    }
  }
}
