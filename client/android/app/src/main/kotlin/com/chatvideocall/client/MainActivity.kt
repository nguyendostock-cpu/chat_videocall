package com.chatvideocall.client

import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine

/**
 * Main FlutterActivity wiring Android private storage (`filesDir`), Android 14+ call lifecycle
 * channels, 0-copy WebRTC multi-texture pool, and MediaProjection screen share channels.
 */
class MainActivity : FlutterActivity() {
  private var storageChannel: PlatformStorageChannel? = null
  private var mediaPickerChannel: MediaPickerChannel? = null
  private var androidCallChannel: AndroidCallChannel? = null
  private var texturePool: GpuTexturePool? = null
  private var webRtcMediaChannel: WebRtcMediaChannel? = null
  private var screenShareChannel: AndroidScreenShareChannel? = null

  override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
    super.configureFlutterEngine(flutterEngine)
    val messenger = flutterEngine.dartExecutor.binaryMessenger
    val pool = GpuTexturePool(flutterEngine.renderer)
    texturePool = pool

    storageChannel = PlatformStorageChannel(applicationContext, messenger)
    mediaPickerChannel = MediaPickerChannel(this, applicationContext, messenger)
    androidCallChannel = AndroidCallChannel(applicationContext, messenger)
    webRtcMediaChannel = WebRtcMediaChannel(applicationContext, flutterEngine.renderer, messenger, pool)
    screenShareChannel = AndroidScreenShareChannel(this, applicationContext, pool, messenger)

    ChatConnectionService.ensurePhoneAccountRegistered(applicationContext)
    dispatchCallIntent(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    dispatchCallIntent(intent)
  }

  @Suppress("DEPRECATION")
  override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
    if (screenShareChannel?.onActivityResult(requestCode, resultCode, data) == true) {
      return
    }
    if (mediaPickerChannel?.onActivityResult(requestCode, resultCode, data) == true) {
      return
    }
    super.onActivityResult(requestCode, resultCode, data)
  }

  override fun onRequestPermissionsResult(
    requestCode: Int,
    permissions: Array<out String>,
    grantResults: IntArray,
  ) {
    if (mediaPickerChannel?.onRequestPermissionsResult(requestCode, grantResults) == true) {
      return
    }
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
  }

  override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
    storageChannel?.dispose()
    storageChannel = null
    mediaPickerChannel?.dispose()
    mediaPickerChannel = null
    androidCallChannel?.dispose()
    androidCallChannel = null
    screenShareChannel?.dispose()
    screenShareChannel = null
    webRtcMediaChannel?.dispose()
    webRtcMediaChannel = null
    texturePool?.releaseAll()
    texturePool = null
    super.cleanUpFlutterEngine(flutterEngine)
  }

  private fun dispatchCallIntent(incomingIntent: Intent?) {
    val action = incomingIntent?.action ?: return
    val callId = incomingIntent.getStringExtra(CallForegroundService.EXTRA_CALL_ID)
      ?.takeIf { it.isNotEmpty() }
      ?: incomingIntent.getStringExtra(IncomingCallPushService.EXTRA_CALL_ID).orEmpty()
    if (callId.isEmpty()) {
      return
    }
    when (action) {
      CallForegroundService.ACTION_OPEN_ACTIVE_CALL -> {
        val isGroup = incomingIntent.getBooleanExtra(
          CallForegroundService.EXTRA_IS_GROUP,
          false,
        )
        AndroidCallChannel.emitEvent(
          mapOf(
            "type" to "active_call_opened",
            "callId" to callId,
            "isGroup" to isGroup,
          )
        )
      }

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
