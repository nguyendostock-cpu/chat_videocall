package com.chatvideocall.client

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Zero-plugin Android bridges for `chat.videocall/media_picker` and
 * `chat.videocall/media_actions` with single-settlement results and FileProvider isolation.
 */
class MediaPickerChannel(
  private val activity: Activity,
  private val context: Context,
  messenger: BinaryMessenger,
) {
  private class PendingOp(
    val requestCode: Int,
    val maxBytes: Long,
    val result: MethodChannel.Result,
    val cameraFile: File? = null,
    val saveSourceFile: File? = null,
  ) {
    private val settled = AtomicBoolean(false)
    fun success(value: Any?) { if (settled.compareAndSet(false, true)) result.success(value) }
    fun error(code: String, msg: String) { if (settled.compareAndSet(false, true)) result.error(code, msg, null) }
  }

  private val pickerChannel = MethodChannel(messenger, PICKER_CHANNEL_NAME)
  private val actionsChannel = MethodChannel(messenger, ACTIONS_CHANNEL_NAME)
  private val ioExecutor = Executors.newSingleThreadExecutor()
  private val mainHandler = Handler(Looper.getMainLooper())
  private val lock = Any()

  private var activeOp: PendingOp? = null
  private var pendingCameraMaxBytes: Long? = null
  private var pendingCameraPermResult: MethodChannel.Result? = null

  init {
    pickerChannel.setMethodCallHandler { call, result -> handlePickerMethod(call, result) }
    actionsChannel.setMethodCallHandler { call, result -> handleActionsMethod(call, result) }
  }

  private fun handlePickerMethod(call: MethodCall, result: MethodChannel.Result) {
    val maxBytes = call.argument<Number>("maxBytes")?.toLong()?.takeIf { it > 0L }
      ?: MediaStagingHelper.DEFAULT_MAX_BYTES
    when (call.method) {
      "pickVisualMedia" -> launchVisualPicker(maxBytes, call.argument<Boolean>("allowVideo") ?: true, result)
      "pickDocument" -> launchDocumentPicker(maxBytes, result)
      "capturePhoto" -> launchCapturePhoto(maxBytes, result)
      "readClipboardImage" -> handleReadClipboardImage(maxBytes, result)
      "cleanupStagingFile" -> result.success(MediaStagingHelper.cleanupStagingFile(context, call.argument<String>("path")))
      else -> result.notImplemented()
    }
  }

  private fun handleActionsMethod(call: MethodCall, result: MethodChannel.Result) {
    when (call.method) {
      "openWithSystemApp" -> handleOpenOrShare(call, result, isShare = false)
      "shareFile" -> handleOpenOrShare(call, result, isShare = true)
      "saveAsFile" -> handleSaveAsFile(call, result)
      else -> result.notImplemented()
    }
  }

  private fun launchVisualPicker(maxBytes: Long, allowVideo: Boolean, result: MethodChannel.Result) {
    val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      Intent(MediaStore.ACTION_PICK_IMAGES).apply { if (!allowVideo) type = "image/*" }
    } else {
      Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
        addCategory(Intent.CATEGORY_OPENABLE)
        type = if (allowVideo) "*/*" else "image/*"
        if (allowVideo) putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("image/*", "video/*"))
      }
    }
    startPendingActivity(PendingOp(REQ_PICK_VISUAL, maxBytes, result), intent)
  }

  private fun launchDocumentPicker(maxBytes: Long, result: MethodChannel.Result) {
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply { addCategory(Intent.CATEGORY_OPENABLE); type = "*/*" }
    startPendingActivity(PendingOp(REQ_PICK_DOCUMENT, maxBytes, result), intent)
  }

  private fun launchCapturePhoto(maxBytes: Long, result: MethodChannel.Result) {
    if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
      synchronized(lock) {
        pendingCameraPermResult?.success(null); pendingCameraMaxBytes = maxBytes; pendingCameraPermResult = result
      }
      ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.CAMERA), REQ_CAMERA_PERM)
      return
    }
    startCameraCaptureIntent(maxBytes, result)
  }

  private fun startCameraCaptureIntent(maxBytes: Long, result: MethodChannel.Result) {
    val outputFile = MediaStagingHelper.createCameraStagingFile(context)
    val outputUri = try { MediaStagingHelper.fileProviderUri(context, outputFile) } catch (_: IllegalArgumentException) {
      outputFile.delete(); result.error("UNAVAILABLE", "FileProvider unavailable for camera capture", null); return
    }
    val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
      putExtra(MediaStore.EXTRA_OUTPUT, outputUri)
      addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION)
      clipData = ClipData.newRawUri("capture", outputUri)
    }
    startPendingActivity(PendingOp(REQ_CAPTURE_PHOTO, maxBytes, result, cameraFile = outputFile), intent)
  }

  private fun handleReadClipboardImage(maxBytes: Long, result: MethodChannel.Result) {
    val clip = (context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager)?.primaryClip
    val uri = if (clip != null && clip.itemCount > 0) clip.getItemAt(0).uri else null
    if (uri == null || !context.contentResolver.getType(uri).orEmpty().startsWith("image/", ignoreCase = true)) {
      result.success(null); return
    }
    stageUriAsync(uri, PendingOp(0, maxBytes, result))
  }

  private fun handleOpenOrShare(call: MethodCall, result: MethodChannel.Result, isShare: Boolean) {
    val rawPath = call.argument<String>("path")?.trim().orEmpty()
    if (rawPath.isEmpty()) {
      result.error("INVALID_ARGUMENT", "File path is required", null)
      return
    }
    val file = MediaStagingHelper.resolveAllowedActionFile(context, rawPath)
    if (file == null) {
      result.error("PERMISSION_DENIED", "File path is outside allowed media directories", null)
      return
    }
    val mime = call.argument<String>("mimeType")?.takeIf { it.isNotBlank() }
      ?: MediaStagingHelper.guessMimeType(file.name)
    try {
      val uri = MediaStagingHelper.fileProviderUri(context, file)
      val launchIntent = if (isShare) {
        val send = Intent(Intent.ACTION_SEND).apply {
          type = mime
          putExtra(Intent.EXTRA_STREAM, uri)
          clipData = ClipData.newRawUri("share", uri)
          addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        Intent.createChooser(send, call.argument<String>("title")?.takeIf { it.isNotBlank() })
          .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      } else {
        Intent(Intent.ACTION_VIEW).apply {
          setDataAndType(uri, mime)
          addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
      }
      context.startActivity(launchIntent)
      result.success(true)
    } catch (_: RuntimeException) {
      result.success(false)
    }
  }

  private fun handleSaveAsFile(call: MethodCall, result: MethodChannel.Result) {
    val rawPath = call.argument<String>("sourcePath")?.trim().orEmpty()
    if (rawPath.isEmpty()) {
      result.error("INVALID_ARGUMENT", "Source file path is required", null)
      return
    }
    val sourceFile = MediaStagingHelper.resolveAllowedActionFile(context, rawPath)
    if (sourceFile == null) {
      result.error("PERMISSION_DENIED", "Source file is outside allowed media directories", null)
      return
    }
    val suggested = MediaStagingHelper.sanitizeFileName(call.argument<String>("suggestedFileName"))
    val mime = call.argument<String>("mimeType")?.takeIf { it.isNotBlank() } ?: MediaStagingHelper.guessMimeType(suggested)
    val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
      addCategory(Intent.CATEGORY_OPENABLE); type = mime; putExtra(Intent.EXTRA_TITLE, suggested)
    }
    startPendingActivity(PendingOp(REQ_SAVE_AS, MediaStagingHelper.DEFAULT_MAX_BYTES, result, saveSourceFile = sourceFile), intent)
  }

  private fun startPendingActivity(op: PendingOp, intent: Intent) {
    synchronized(lock) { activeOp?.cameraFile?.delete(); activeOp?.success(null); activeOp = op }
    try {
      @Suppress("DEPRECATION")
      activity.startActivityForResult(intent, op.requestCode)
    } catch (_: ActivityNotFoundException) {
      synchronized(lock) { if (activeOp === op) activeOp = null }
      op.cameraFile?.delete()
      op.error("UNAVAILABLE", "No compatible Android activity available")
    } catch (_: SecurityException) {
      synchronized(lock) { if (activeOp === op) activeOp = null }
      op.cameraFile?.delete()
      op.error("PERMISSION_DENIED", "Permission denied launching Android picker")
    }
  }

  fun onRequestPermissionsResult(requestCode: Int, grantResults: IntArray): Boolean {
    if (requestCode != REQ_CAMERA_PERM) return false
    val (maxBytes, pendingResult) = synchronized(lock) {
      Pair(pendingCameraMaxBytes.also { pendingCameraMaxBytes = null },
        pendingCameraPermResult.also { pendingCameraPermResult = null })
    }
    if (pendingResult == null) return true
    if (grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
      startCameraCaptureIntent(maxBytes ?: MediaStagingHelper.DEFAULT_MAX_BYTES, pendingResult)
    } else {
      pendingResult.error("PERMISSION_DENIED", "Camera permission denied", null)
    }
    return true
  }

  fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
    val op = synchronized(lock) {
      activeOp?.takeIf { it.requestCode == requestCode }?.also { activeOp = null }
    } ?: return false
    if (resultCode != Activity.RESULT_OK) { op.cameraFile?.delete(); op.success(null); return true }
    when (requestCode) {
      REQ_PICK_VISUAL, REQ_PICK_DOCUMENT -> data?.data?.let { stageUriAsync(it, op) } ?: op.success(null)
      REQ_CAPTURE_PHOTO -> handleCapturePhotoResult(op)
      REQ_SAVE_AS -> handleSaveAsResult(op, data?.data)
      else -> op.success(null)
    }
    return true
  }

  private fun stageUriAsync(uri: Uri, op: PendingOp) {
    ioExecutor.execute {
      val outcome = MediaStagingHelper.copyUriToStaging(context, uri, op.maxBytes)
      mainHandler.post {
        when (outcome) {
          is MediaStagingHelper.StageOutcome.Success -> op.success(outcome.payload)
          is MediaStagingHelper.StageOutcome.TooLarge ->
            op.error("PAYLOAD_TOO_LARGE", "Selected file exceeds ${outcome.limitBytes} bytes")
          is MediaStagingHelper.StageOutcome.Failed -> op.error(outcome.code, outcome.message)
        }
      }
    }
  }

  private fun handleCapturePhotoResult(op: PendingOp) {
    val file = op.cameraFile
    if (file == null || !file.exists() || file.length() <= 0L) { file?.delete(); op.success(null); return }
    val size = file.length()
    if (size > op.maxBytes) {
      file.delete(); op.error("PAYLOAD_TOO_LARGE", "Captured photo exceeds ${op.maxBytes} bytes"); return
    }
    op.success(MediaStagingHelper.buildPayload(file.absolutePath, file.name, "image/jpeg", size, true))
  }

  private fun handleSaveAsResult(op: PendingOp, destUri: Uri?) {
    val source = op.saveSourceFile
    if (source == null || destUri == null) { op.success(null); return }
    ioExecutor.execute {
      val copied = MediaStagingHelper.copyFileToUri(context, source, destUri)
      mainHandler.post {
        if (copied) op.success(destUri.toString()) else op.error("SAVE_FAILED", "Unable to write destination file")
      }
    }
  }

  fun dispose() {
    pickerChannel.setMethodCallHandler(null)
    actionsChannel.setMethodCallHandler(null)
    synchronized(lock) {
      activeOp?.cameraFile?.delete(); activeOp?.success(null); activeOp = null
      pendingCameraPermResult?.success(null); pendingCameraPermResult = null; pendingCameraMaxBytes = null
    }
    ioExecutor.shutdownNow()
  }

  companion object {
    const val PICKER_CHANNEL_NAME = "chat.videocall/media_picker"
    const val ACTIONS_CHANNEL_NAME = "chat.videocall/media_actions"
    const val REQ_PICK_VISUAL = 43101
    const val REQ_PICK_DOCUMENT = 43102
    const val REQ_CAPTURE_PHOTO = 43103
    const val REQ_SAVE_AS = 43104
    const val REQ_CAMERA_PERM = 43105
  }
}
