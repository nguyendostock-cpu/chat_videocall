package com.chatvideocall.client

import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/**
 * Flutter MethodChannel (`chat.videocall/android_call`) and EventChannel
 * (`chat.videocall/android_call_events`) bridge exposing Android 14+ call permissions,
 * Full-Screen Intent settings, battery optimization settings, FGS, and Telecom ConnectionService.
 */
class AndroidCallChannel(
  private val context: Context,
  messenger: BinaryMessenger,
) : MethodChannel.MethodCallHandler, EventChannel.StreamHandler {

  private val methodChannel = MethodChannel(messenger, METHOD_CHANNEL_NAME)
  private val eventChannel = EventChannel(messenger, EVENT_CHANNEL_NAME)

  init {
    methodChannel.setMethodCallHandler(this)
    eventChannel.setStreamHandler(this)
  }

  override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
    when (call.method) {
      "canUseFullScreenIntent" -> {
        result.success(IncomingCallPushService.canUseFullScreenIntent(context))
      }

      "openFullScreenIntentSettings" -> {
        result.success(openFullScreenIntentSettings())
      }

      "isIgnoringBatteryOptimizations" -> {
        val power = context.getSystemService(PowerManager::class.java)
        result.success(power?.isIgnoringBatteryOptimizations(context.packageName) ?: false)
      }

      "openBatterySettings" -> {
        result.success(openBatterySettings())
      }

      "hasNotificationPermission", "hasPostNotificationsPermission" -> {
        val manager = context.getSystemService(NotificationManager::class.java)
        val granted = CallForegroundService.hasNotificationRuntimePermission(context) &&
          (manager?.areNotificationsEnabled() ?: false)
        result.success(granted)
      }

      "openNotificationSettings" -> {
        result.success(openNotificationSettings())
      }

      "startCallForegroundService" -> {
        val callId = call.argument<String>("callId").orEmpty()
        val callerName = call.argument<String>("callerName").orEmpty().ifEmpty { "Active Call" }
        val includeMic = call.argument<Boolean>("includeMic") ?: true
        val includeCamera = call.argument<Boolean>("includeCamera")
          ?: call.argument<Boolean>("hasVideo")
          ?: false
        val isGroup = call.argument<Boolean>("isGroup") ?: false
        result.success(
          CallForegroundService.start(
            context = context,
            callId = callId,
            callerName = callerName,
            includeMic = includeMic,
            includeCamera = includeCamera,
            isGroup = isGroup,
          )
        )
      }

      "stopCallForegroundService" -> {
        val callId = call.argument<String>("callId").orEmpty()
        result.success(CallForegroundService.stop(context, callId))
      }

      "showIncomingCallNotification" -> {
        val callId = call.argument<String>("callId").orEmpty()
        val conversationId = call.argument<String>("conversationId").orEmpty()
        val callerName = call.argument<String>("callerName").orEmpty().ifEmpty { "Incoming Call" }
        val hasVideo = call.argument<Boolean>("hasVideo") ?: false
        val createdAtMs = call.argument<Number>("createdAtMs")?.toLong() ?: System.currentTimeMillis()
        result.success(
          IncomingCallPushService.showIncomingCallNotification(
            context = context,
            callId = callId,
            conversationId = conversationId,
            callerName = callerName,
            hasVideo = hasVideo,
            createdAtMs = createdAtMs,
          )
        )
      }

      "dismissIncomingCallNotification" -> {
        val callId = call.argument<String>("callId").orEmpty()
        IncomingCallPushService.dismissIncomingNotification(context, callId)
        result.success(true)
      }

      "registerTelecomConnection" -> {
        val callId = call.argument<String>("callId").orEmpty()
        val callerName = call.argument<String>("callerName").orEmpty().ifEmpty { "Call" }
        val isOutgoing = call.argument<Boolean>("isOutgoing") ?: false
        result.success(ChatConnectionService.registerCall(context, callId, callerName, isOutgoing))
      }

      "endTelecomConnection" -> {
        val callId = call.argument<String>("callId").orEmpty()
        val reason = call.argument<String>("reason").orEmpty().ifEmpty { "normal" }
        result.success(ChatConnectionService.endCall(callId, reason))
      }

      else -> result.notImplemented()
    }
  }

  override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
    synchronized(eventLock) {
      activeSink = events
      if (events != null && pendingEvents.isNotEmpty()) {
        val buffered = pendingEvents.toList()
        pendingEvents.clear()
        for (event in buffered) {
          events.success(event)
        }
      }
    }
  }

  override fun onCancel(arguments: Any?) {
    synchronized(eventLock) {
      activeSink = null
    }
  }

  fun dispose() {
    methodChannel.setMethodCallHandler(null)
    eventChannel.setStreamHandler(null)
    synchronized(eventLock) {
      activeSink = null
    }
  }

  private fun openFullScreenIntentSettings(): Boolean {
    val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
      Intent(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT).apply {
        data = Uri.parse("package:${context.packageName}")
      }
    } else {
      Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
        putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
      }
    }
    return startSettingsIntent(intent)
  }

  private fun openBatterySettings(): Boolean {
    val intent = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
    return startSettingsIntent(intent)
  }

  private fun openNotificationSettings(): Boolean {
    val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
      putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
    }
    return startSettingsIntent(intent)
  }

  private fun startSettingsIntent(intent: Intent): Boolean {
    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    return try {
      context.startActivity(intent)
      true
    } catch (e: RuntimeException) {
      false
    }
  }

  companion object {
    const val METHOD_CHANNEL_NAME = "chat.videocall/android_call"
    const val EVENT_CHANNEL_NAME = "chat.videocall/android_call_events"

    private const val MAX_PENDING_EVENTS = 32
    private val mainHandler = Handler(Looper.getMainLooper())
    private val eventLock = Any()
    private val pendingEvents = ArrayDeque<Map<String, Any?>>()
    private var activeSink: EventChannel.EventSink? = null

    fun emitEvent(event: Map<String, Any?>) {
      mainHandler.post {
        synchronized(eventLock) {
          val sink = activeSink
          if (sink != null) {
            sink.success(event)
          } else {
            if (pendingEvents.size >= MAX_PENDING_EVENTS) {
              pendingEvents.removeFirst()
            }
            pendingEvents.addLast(event)
          }
        }
      }
    }
  }
}
