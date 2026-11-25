package com.chatvideocall.client

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * Android 14+ (API 34+) compliant call foreground service.
 * Strictly validates runtime permissions (RECORD_AUDIO, CAMERA, POST_NOTIFICATIONS)
 * BEFORE every startForeground(...) call to guarantee 0 SecurityException crashes.
 */
class CallForegroundService : Service() {

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val action = intent?.action ?: ACTION_START_CALL
    val callId = intent?.getStringExtra(EXTRA_CALL_ID).orEmpty()

    when (action) {
      ACTION_STOP_CALL -> {
        stopForegroundSafely()
        stopSelf()
        return START_NOT_STICKY
      }

      ACTION_HANGUP_CALL -> {
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "call_ended",
            "callId" to callId,
            "reason" to "notification_hangup",
          )
        )
        stopForegroundSafely()
        stopSelf()
        return START_NOT_STICKY
      }

      else -> {
        val callerName = intent?.getStringExtra(EXTRA_CALLER_NAME).orEmpty().ifEmpty { "Active Call" }
        val wantMic = intent?.getBooleanExtra(EXTRA_INCLUDE_MIC, true) ?: true
        val wantCamera = intent?.getBooleanExtra(EXTRA_INCLUDE_CAMERA, false) ?: false
        val isGroup = intent?.getBooleanExtra(EXTRA_IS_GROUP, false) ?: false
        startCallForeground(callId, callerName, wantMic, wantCamera, isGroup)
        return START_NOT_STICKY
      }
    }
  }

  override fun onTaskRemoved(rootIntent: Intent?) {
    stopForegroundSafely()
    getSystemService(NotificationManager::class.java)?.cancel(ONGOING_NOTIFICATION_ID)
    stopSelf()
    super.onTaskRemoved(rootIntent)
  }

  private fun startCallForeground(
    callId: String,
    callerName: String,
    wantMic: Boolean,
    wantCamera: Boolean,
    isGroup: Boolean,
  ) {
    ensureOngoingCallChannel(this)

    if (!hasNotificationRuntimePermission(this)) {
      Log.w(TAG, "POST_NOTIFICATIONS missing; foreground notification may be suppressed")
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "fgs_permission_missing",
          "callId" to callId,
          "permission" to Manifest.permission.POST_NOTIFICATIONS,
        )
      )
    }

    val permittedTypes = resolvePermittedServiceTypes(this, wantMic, wantCamera)
    if (wantMic && !hasPermission(this, Manifest.permission.RECORD_AUDIO)) {
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "fgs_permission_missing",
          "callId" to callId,
          "permission" to Manifest.permission.RECORD_AUDIO,
        )
      )
    }
    if (wantCamera && !hasPermission(this, Manifest.permission.CAMERA)) {
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "fgs_permission_missing",
          "callId" to callId,
          "permission" to Manifest.permission.CAMERA,
        )
      )
    }

    val notification = buildOngoingCallNotification(callId, callerName, wantCamera, isGroup)

    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        startForeground(ONGOING_NOTIFICATION_ID, notification, permittedTypes)
      } else {
        startForeground(ONGOING_NOTIFICATION_ID, notification)
      }
    } catch (sec: SecurityException) {
      Log.e(TAG, "Blocked SecurityException on startForeground; stopping service cleanly")
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "fgs_permission_missing",
          "callId" to callId,
          "permission" to "FOREGROUND_SERVICE",
        )
      )
      stopSelf()
    }
  }

  private fun buildOngoingCallNotification(
    callId: String,
    callerName: String,
    hasVideo: Boolean,
    isGroup: Boolean,
  ): Notification {
    val openIntent = Intent(this, MainActivity::class.java).apply {
      action = ACTION_OPEN_ACTIVE_CALL
      flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
      putExtra(EXTRA_CALL_ID, callId)
      putExtra(EXTRA_IS_GROUP, isGroup)
    }
    val openPending = PendingIntent.getActivity(
      this,
      REQUEST_CODE_OPEN,
      openIntent,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    val hangupIntent = Intent(this, CallForegroundService::class.java).apply {
      action = ACTION_HANGUP_CALL
      putExtra(EXTRA_CALL_ID, callId)
    }
    val hangupPending = PendingIntent.getService(
      this,
      REQUEST_CODE_HANGUP,
      hangupIntent,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    val hangupAction = Notification.Action.Builder(
      null,
      "Hang Up",
      hangupPending,
    ).build()

    return Notification.Builder(this, ONGOING_CHANNEL_ID)
      .setSmallIcon(android.R.drawable.sym_call_outgoing)
      .setContentTitle(callerName)
      .setContentText(if (hasVideo) "Video call in progress" else "Voice call in progress")
      .setCategory(Notification.CATEGORY_CALL)
      .setOngoing(true)
      .setContentIntent(openPending)
      .addAction(hangupAction)
      .build()
  }

  private fun stopForegroundSafely() {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
      stopForeground(STOP_FOREGROUND_REMOVE)
    } else {
      @Suppress("DEPRECATION")
      stopForeground(true)
    }
  }

  companion object {
    private const val TAG = "CallForegroundService"
    private const val ONGOING_CHANNEL_ID = "chat_videocall_ongoing_call"
    private const val ONGOING_NOTIFICATION_ID = 41001
    private const val REQUEST_CODE_OPEN = 4101
    private const val REQUEST_CODE_HANGUP = 4102

    const val ACTION_START_CALL = "com.chatvideocall.client.action.START_CALL_FGS"
    const val ACTION_STOP_CALL = "com.chatvideocall.client.action.STOP_CALL_FGS"
    const val ACTION_HANGUP_CALL = "com.chatvideocall.client.action.HANGUP_CALL_FGS"
    const val ACTION_OPEN_ACTIVE_CALL = "com.chatvideocall.client.action.OPEN_ACTIVE_CALL"

    const val EXTRA_CALL_ID = "extra_call_id"
    const val EXTRA_CALLER_NAME = "extra_caller_name"
    const val EXTRA_INCLUDE_MIC = "extra_include_mic"
    const val EXTRA_INCLUDE_CAMERA = "extra_include_camera"
    const val EXTRA_IS_GROUP = "extra_is_group"

    fun hasPermission(context: Context, permission: String): Boolean {
      return context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
    }

    fun hasNotificationRuntimePermission(context: Context): Boolean {
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
        return true
      }
      return hasPermission(context, Manifest.permission.POST_NOTIFICATIONS)
    }

    /**
     * Computes the exact Android 14+ foregroundServiceType bitmask allowed by currently granted
     * runtime permissions so startForeground(...) never throws SecurityException.
     */
    fun resolvePermittedServiceTypes(
      context: Context,
      wantMic: Boolean,
      wantCamera: Boolean,
    ): Int {
      var mask = 0
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        mask = mask or ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL
      }
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        if (wantMic && hasPermission(context, Manifest.permission.RECORD_AUDIO)) {
          mask = mask or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        }
        if (wantCamera && hasPermission(context, Manifest.permission.CAMERA)) {
          mask = mask or ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
        }
      }
      return mask
    }

    fun ensureOngoingCallChannel(context: Context) {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      if (manager.getNotificationChannel(ONGOING_CHANNEL_ID) != null) {
        return
      }
      val channel = NotificationChannel(
        ONGOING_CHANNEL_ID,
        "Active Calls",
        NotificationManager.IMPORTANCE_LOW,
      ).apply {
        description = "Ongoing voice and video call status"
        setShowBadge(false)
      }
      manager.createNotificationChannel(channel)
    }

    fun start(
      context: Context,
      callId: String,
      callerName: String,
      includeMic: Boolean,
      includeCamera: Boolean,
      isGroup: Boolean = false,
    ): Boolean {
      val intent = Intent(context, CallForegroundService::class.java).apply {
        action = ACTION_START_CALL
        putExtra(EXTRA_CALL_ID, callId)
        putExtra(EXTRA_CALLER_NAME, callerName)
        putExtra(EXTRA_INCLUDE_MIC, includeMic)
        putExtra(EXTRA_INCLUDE_CAMERA, includeCamera)
        putExtra(EXTRA_IS_GROUP, isGroup)
      }
      return try {
        context.startForegroundService(intent)
        true
      } catch (e: IllegalStateException) {
        Log.e(TAG, "Foreground service launch blocked by OS background restrictions")
        false
      } catch (e: SecurityException) {
        Log.e(TAG, "Foreground service launch denied by missing runtime permission")
        false
      }
    }

    fun stop(context: Context, callId: String = ""): Boolean {
      val intent = Intent(context, CallForegroundService::class.java).apply {
        action = ACTION_STOP_CALL
        putExtra(EXTRA_CALL_ID, callId)
      }
      context.stopService(intent)
      return true
    }
  }
}
