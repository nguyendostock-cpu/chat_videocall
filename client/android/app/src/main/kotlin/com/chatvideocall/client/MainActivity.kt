package com.chatvideocall.client

import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine

/**
 * Main FlutterActivity wiring Android private storage (`filesDir`), Android 14+ call lifecycle
 * channels, and 0-copy WebRTC SurfaceTexture registration.
 */
class MainActivity : FlutterActivity() {
  private var storageChannel: PlatformStorageChannel? = null
  private var androidCallChannel: AndroidCallChannel? = null
  private var webRtcMediaChannel: WebRtcMediaChannel? = null

  override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
    super.configureFlutterEngine(flutterEngine)
    val messenger = flutterEngine.dartExecutor.binaryMessenger

    storageChannel = PlatformStorageChannel(applicationContext, messenger)
    androidCallChannel = AndroidCallChannel(applicationContext, messenger)
    webRtcMediaChannel = WebRtcMediaChannel(applicationContext, flutterEngine.renderer, messenger)

    ChatConnectionService.ensurePhoneAccountRegistered(applicationContext)
    dispatchCallIntent(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    dispatchCallIntent(intent)
  }

  override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
    storageChannel?.dispose()
    storageChannel = null
    androidCallChannel?.dispose()
    androidCallChannel = null
    webRtcMediaChannel?.dispose()
    webRtcMediaChannel = null
    super.cleanUpFlutterEngine(flutterEngine)
  }

  private fun dispatchCallIntent(incomingIntent: Intent?) {
    val action = incomingIntent?.action ?: return
    val callId = incomingIntent.getStringExtra(IncomingCallPushService.EXTRA_CALL_ID).orEmpty()
    if (callId.isEmpty()) {
      return
    }
    when (action) {
      IncomingCallPushService.ACTION_ACCEPT_CALL -> {
        IncomingCallPushService.dismissIncomingNotification(applicationContext, callId)
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "call_accepted",
            "callId" to callId,
            "conversationId" to incomingIntent.getStringExtra(IncomingCallPushService.EXTRA_CONVERSATION_ID).orEmpty(),
          )
        )
      }

      IncomingCallPushService.ACTION_SHOW_INCOMING_UI -> {
        val convId = incomingIntent.getStringExtra(
          IncomingCallPushService.EXTRA_CONVERSATION_ID,
        ).orEmpty()
        val callerUserId = incomingIntent.getStringExtra(
          IncomingCallPushService.EXTRA_CALLER_USER_ID,
        ).orEmpty()
        val callerName = incomingIntent.getStringExtra(
          IncomingCallPushService.EXTRA_CALLER_NAME,
        ).orEmpty()
        val hasVideo = incomingIntent.getBooleanExtra(
          IncomingCallPushService.EXTRA_HAS_VIDEO,
          false,
        )
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "incoming_ui_opened",
            "callId" to callId,
            "conversationId" to convId,
            "callerUserId" to callerUserId,
            "callerName" to callerName,
            "hasVideo" to hasVideo,
          )
        )
      }
    }
  }
}
