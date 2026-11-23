package com.chatvideocall.client

import android.content.Context
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/**
 * Exposes Android's real private sandbox directory (`context.filesDir.absolutePath`)
 * over `chat.videocall/platform_storage` to close LOW-G3-R2-01.
 */
class PlatformStorageChannel(
  private val context: Context,
  messenger: BinaryMessenger,
) : MethodChannel.MethodCallHandler {

  private val channel = MethodChannel(messenger, CHANNEL_NAME)

  init {
    channel.setMethodCallHandler(this)
  }

  override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
    if (call.method != METHOD_GET_APP_FILES_DIR) {
      result.notImplemented()
      return
    }
    try {
      val filesDir = context.filesDir
      if (!filesDir.exists()) {
        filesDir.mkdirs()
      }
      result.success(filesDir.absolutePath)
    } catch (e: SecurityException) {
      result.error("STORAGE_UNAVAILABLE", "Unable to access private filesDir", null)
    }
  }

  fun dispose() {
    channel.setMethodCallHandler(null)
  }

  companion object {
    const val CHANNEL_NAME = "chat.videocall/platform_storage"
    const val METHOD_GET_APP_FILES_DIR = "getAppFilesDir"
  }
}
