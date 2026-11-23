package com.chatvideocall.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * Handles FCM High-Priority Data messages (TTL 35s) for incoming calls on Android.
 * Enforces the 45,000 ms stale-push drop filter and Android 14+ canUseFullScreenIntent() check:
 * - true  -> Full-screen incoming call notification intent
 * - false -> High-priority heads-up notification with Accept / Decline action buttons
 */
class IncomingCallPushService : Service() {

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent == null) {
      stopSelf(startId)
      return START_NOT_STICKY
    }

    val callId = intent.getStringExtra(EXTRA_CALL_ID).orEmpty()
    when (intent.action) {
      ACTION_DECLINE_CALL -> {
        dismissIncomingNotification(this, callId)
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "call_declined",
            "callId" to callId,
          )
        )
        stopSelf(startId)
        return START_NOT_STICKY
      }

      ACTION_ACCEPT_CALL -> {
        dismissIncomingNotification(this, callId)
        val launchIntent = Intent(this, MainActivity::class.java).apply {
          action = ACTION_ACCEPT_CALL
          addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
          putExtra(EXTRA_CALL_ID, callId)
          putExtra(EXTRA_CONVERSATION_ID, intent.getStringExtra(EXTRA_CONVERSATION_ID).orEmpty())
          putExtra(EXTRA_CALLER_USER_ID, intent.getStringExtra(EXTRA_CALLER_USER_ID).orEmpty())
          putExtra(EXTRA_HAS_VIDEO, intent.getBooleanExtra(EXTRA_HAS_VIDEO, false))
        }
        startActivity(launchIntent)
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "call_accepted",
            "callId" to callId,
          )
        )
        stopSelf(startId)
        return START_NOT_STICKY
      }

      else -> {
        val extras = intent.extras
        if (extras != null) {
          val payload = mutableMapOf<String, String>()
          for (key in extras.keySet()) {
            val value = extras.get(key)
            if (value != null) {
              payload[key] = value.toString()
            }
          }
          handleFcmDataPayload(this, payload)
        }
        stopSelf(startId)
        return START_NOT_STICKY
      }
    }
  }

  companion object {
    private const val TAG = "IncomingCallPushService"
    const val STALE_PUSH_THRESHOLD_MS = 45_000L
    const val INCOMING_CHANNEL_ID = "chat_videocall_incoming_call"
    private const val NOTIFICATION_BASE_ID = 42000

    const val ACTION_ACCEPT_CALL = "com.chatvideocall.client.action.ACCEPT_INCOMING_CALL"
    const val ACTION_DECLINE_CALL = "com.chatvideocall.client.action.DECLINE_INCOMING_CALL"
    const val ACTION_SHOW_INCOMING_UI = "com.chatvideocall.client.action.SHOW_INCOMING_CALL"

    const val EXTRA_CALL_ID = "call_id"
    const val EXTRA_CONVERSATION_ID = "conversation_id"
    const val EXTRA_CALLER_USER_ID = "caller_user_id"
    const val EXTRA_CALLER_NAME = "caller_display_name"
    const val EXTRA_HAS_VIDEO = "has_video"
    const val EXTRA_CREATED_AT_MS = "created_at_ms"

    /**
     * Processes an FCM High-Priority Data payload (TTL 35s).
     * Drops any call push older than 45,000 ms to prevent phantom rings after Doze wakeups.
     */
    fun handleFcmDataPayload(
      context: Context,
      data: Map<String, String>,
      nowMs: Long = System.currentTimeMillis(),
    ): Boolean {
      val callId = data["call_id"].orEmpty().trim()
      if (callId.isEmpty()) {
        return false
      }

      val status = data["status"]?.lowercase() ?: data["event"]?.lowercase() ?: "ringing"
      if (status == "canceled" || status == "cancelled" || status == "answered_elsewhere") {
        dismissIncomingNotification(context, callId)
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "call_ended",
            "callId" to callId,
            "reason" to status,
          )
        )
        return false
      }

      val createdAtMs = data["created_at_ms"]?.toLongOrNull() ?: 0L
      if (isStalePush(createdAtMs, nowMs)) {
        Log.i(TAG, "Dropped stale incoming call push exceeding 45,000 ms threshold")
        return false
      }

      val conversationId = data["conversation_id"].orEmpty()
      val callerUserId = data["caller_user_id"].orEmpty()
        .ifEmpty { data["callerUserId"].orEmpty() }
      val callerName = data["caller_display_name"].orEmpty()
        .ifEmpty { data["caller_name"].orEmpty() }
        .ifEmpty { "Incoming Call" }
      val mediaKind = data["media_kind"]?.lowercase() ?: "audio"
      val hasVideo = mediaKind == "video" || data["has_video"].equals("true", ignoreCase = true)

      return showIncomingCallNotification(
        context = context,
        callId = callId,
        conversationId = conversationId,
        callerUserId = callerUserId,
        callerName = callerName,
        hasVideo = hasVideo,
        createdAtMs = createdAtMs,
      )
    }

    fun isStalePush(createdAtMs: Long, nowMs: Long = System.currentTimeMillis()): Boolean {
      return createdAtMs > 0L && (nowMs - createdAtMs) > STALE_PUSH_THRESHOLD_MS
    }

    fun canUseFullScreenIntent(context: Context): Boolean {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return false
      return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        manager.canUseFullScreenIntent()
      } else {
        true
      }
    }

    fun showIncomingCallNotification(
      context: Context,
      callId: String,
      conversationId: String,
      callerName: String,
      hasVideo: Boolean,
      createdAtMs: Long,
      callerUserId: String = "",
    ): Boolean {
      if (isStalePush(createdAtMs)) {
        return false
      }
      val manager = context.getSystemService(NotificationManager::class.java) ?: return false
      ensureIncomingChannel(manager)

      val reqCodeBase = notificationIdFor(callId)
      val fullScreenIntent = Intent(context, MainActivity::class.java).apply {
        action = ACTION_SHOW_INCOMING_UI
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        putExtra(EXTRA_CALL_ID, callId)
        putExtra(EXTRA_CONVERSATION_ID, conversationId)
        putExtra(EXTRA_CALLER_USER_ID, callerUserId)
        putExtra(EXTRA_CALLER_NAME, callerName)
        putExtra(EXTRA_HAS_VIDEO, hasVideo)
      }
      val fullScreenPending = PendingIntent.getActivity(
        context,
        reqCodeBase,
        fullScreenIntent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )

      val acceptIntent = Intent(context, IncomingCallPushService::class.java).apply {
        action = ACTION_ACCEPT_CALL
        putExtra(EXTRA_CALL_ID, callId)
        putExtra(EXTRA_CONVERSATION_ID, conversationId)
        putExtra(EXTRA_CALLER_USER_ID, callerUserId)
        putExtra(EXTRA_HAS_VIDEO, hasVideo)
      }
      val acceptPending = PendingIntent.getService(
        context,
        reqCodeBase + 1,
        acceptIntent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )

      val declineIntent = Intent(context, IncomingCallPushService::class.java).apply {
        action = ACTION_DECLINE_CALL
        putExtra(EXTRA_CALL_ID, callId)
      }
      val declinePending = PendingIntent.getService(
        context,
        reqCodeBase + 2,
        declineIntent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )

      val builder = Notification.Builder(context, INCOMING_CHANNEL_ID)
        .setSmallIcon(android.R.drawable.sym_call_incoming)
        .setContentTitle(callerName)
        .setContentText(if (hasVideo) "Incoming video call" else "Incoming voice call")
        .setCategory(Notification.CATEGORY_CALL)
        .setOngoing(true)
        .setAutoCancel(false)
        .setContentIntent(fullScreenPending)
        .addAction(Notification.Action.Builder(null, "Accept", acceptPending).build())
        .addAction(Notification.Action.Builder(null, "Decline", declinePending).build())

      if (canUseFullScreenIntent(context)) {
        builder.setFullScreenIntent(fullScreenPending, true)
      }

      manager.notify(reqCodeBase, builder.build())

      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "incoming_push",
          "callId" to callId,
          "conversationId" to conversationId,
          "callerUserId" to callerUserId,
          "callerName" to callerName,
          "hasVideo" to hasVideo,
          "createdAtMs" to createdAtMs,
          "fullScreenAllowed" to canUseFullScreenIntent(context),
        )
      )
      return true
    }

    fun dismissIncomingNotification(context: Context, callId: String) {
      val manager = context.getSystemService(NotificationManager::class.java) ?: return
      manager.cancel(notificationIdFor(callId))
    }

    private fun ensureIncomingChannel(manager: NotificationManager) {
      if (manager.getNotificationChannel(INCOMING_CHANNEL_ID) != null) {
        return
      }
      val channel = NotificationChannel(
        INCOMING_CHANNEL_ID,
        "Incoming Calls",
        NotificationManager.IMPORTANCE_HIGH,
      ).apply {
        description = "High-priority alerts for incoming voice and video calls"
        lockscreenVisibility = Notification.VISIBILITY_PUBLIC
      }
      manager.createNotificationChannel(channel)
    }

    private fun notificationIdFor(callId: String): Int {
      val hash = callId.hashCode() and 0x7FFF
      return NOTIFICATION_BASE_ID + hash
    }
  }
}
