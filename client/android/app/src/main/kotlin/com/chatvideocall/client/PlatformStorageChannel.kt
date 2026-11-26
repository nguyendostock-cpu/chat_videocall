package com.chatvideocall.client

import android.content.Context
import android.os.StatFs
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File

/**
 * Exposes Android private storage paths, real volume free space (`StatFs`),
 * and media staging directory over `chat.videocall/platform_storage`.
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
    when (call.method) {
      METHOD_GET_APP_FILES_DIR -> handleGetAppFilesDir(result)
      METHOD_GET_AVAILABLE_DISK_BYTES -> handleGetAvailableDiskBytes(call, result)
      METHOD_GET_MEDIA_STAGING_DIR -> handleGetMediaStagingDir(result)
      METHOD_EXCLUDE_FROM_BACKUP -> result.success(true)
      else -> result.notImplemented()
    }
  }

  private fun handleGetAppFilesDir(result: MethodChannel.Result) {
    try {
      val filesDir = context.filesDir
      if (!filesDir.exists()) {
        filesDir.mkdirs()
      }
      result.success(filesDir.absolutePath)
    } catch (_: SecurityException) {
      result.error("STORAGE_UNAVAILABLE", "Unable to access private filesDir", null)
    }
  }

  private fun handleGetAvailableDiskBytes(call: MethodCall, result: MethodChannel.Result) {
    val requestedPath = call.argument<String>("path")?.trim()
    val targetDir = resolveExistingPath(requestedPath)
    if (targetDir == null) {
      result.success(null)
      return
    }
    try {
      val stat = StatFs(targetDir.absolutePath)
      result.success(stat.availableBytes)
    } catch (_: IllegalArgumentException) {
      result.success(null)
    } catch (_: SecurityException) {
      result.success(null)
    }
  }

  private fun handleGetMediaStagingDir(result: MethodChannel.Result) {
    try {
      val stagingDir = File(context.cacheDir, MEDIA_STAGING_FOLDER)
      if (!stagingDir.exists()) {
        stagingDir.mkdirs()
      }
      result.success(stagingDir.absolutePath)
    } catch (_: SecurityException) {
      result.error("STORAGE_UNAVAILABLE", "Unable to create media_staging dir", null)
    }
  }

  private fun resolveExistingPath(requestedPath: String?): File? {
    val fallback = context.filesDir
    if (!fallback.exists()) {
      fallback.mkdirs()
    }
    if (!requestedPath.isNullOrEmpty() && !requestedPath.startsWith("\\\\") && !requestedPath.contains('\u0000')) {
      try {
        val filesCanon = fallback.canonicalPath
        val cacheCanon = context.cacheDir.canonicalPath
        val candCanonFile = File(requestedPath).canonicalFile
        if (isWithinAppDirs(candCanonFile.path, filesCanon, cacheCanon)) {
          var cursor: File? = candCanonFile
          var steps = 0
          while (cursor != null && steps < 128) {
            if (!isWithinAppDirs(cursor.path, filesCanon, cacheCanon)) break
            if (cursor.exists()) {
              val dir = if (cursor.isDirectory) cursor else cursor.parentFile
              if (dir != null && isWithinAppDirs(dir.canonicalPath, filesCanon, cacheCanon)) {
                return dir
              }
              break
            }
            cursor = cursor.parentFile
            steps++
          }
        }
      } catch (_: Exception) {
      }
    }
    return if (fallback.exists()) fallback else null
  }

  private fun isWithinAppDirs(candCanon: String, filesCanon: String, cacheCanon: String): Boolean {
    val filesPrefix = if (filesCanon.endsWith(File.separator)) filesCanon else filesCanon + File.separator
    val cachePrefix = if (cacheCanon.endsWith(File.separator)) cacheCanon else cacheCanon + File.separator
    return candCanon == filesCanon || candCanon.startsWith(filesPrefix) ||
      candCanon == cacheCanon || candCanon.startsWith(cachePrefix)
  }

  fun dispose() {
    channel.setMethodCallHandler(null)
  }

  companion object {
    const val CHANNEL_NAME = "chat.videocall/platform_storage"
    const val METHOD_GET_APP_FILES_DIR = "getAppFilesDir"
    const val METHOD_GET_AVAILABLE_DISK_BYTES = "getAvailableDiskBytes"
    const val METHOD_GET_MEDIA_STAGING_DIR = "getMediaStagingDir"
    const val METHOD_EXCLUDE_FROM_BACKUP = "excludeFromBackup"
    const val MEDIA_STAGING_FOLDER = "media_staging"
  }
}
