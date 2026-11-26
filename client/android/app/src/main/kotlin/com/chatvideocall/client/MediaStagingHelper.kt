package com.chatvideocall.client

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.util.Locale
import java.util.UUID

/**
 * Bounded 64 KiB disk-streaming staging, HEIC->JPEG transcode (API 28+),
 * canonical containment guards, and FileProvider URI helpers for Android media.
 */
object MediaStagingHelper {
  const val DEFAULT_MAX_BYTES = 25L * 1024L * 1024L
  private const val COPY_BUFFER_BYTES = 64 * 1024
  private const val JPEG_QUALITY = 88
  private const val MAX_IMAGE_DIMENSION_PX = 8192
  private const val MAX_PATH_SEGMENTS = 128

  sealed class StageOutcome {
    data class Success(val payload: Map<String, Any?>) : StageOutcome()
    data class TooLarge(val limitBytes: Long) : StageOutcome()
    data class Failed(val code: String, val message: String) : StageOutcome()
  }

  fun ensureStagingDir(context: Context): File =
    File(context.cacheDir, PlatformStorageChannel.MEDIA_STAGING_FOLDER).apply { if (!exists()) mkdirs() }

  fun ensureMediaCacheDir(context: Context): File =
    File(File(context.filesDir, "chat_videocall"), "media_cache")

  fun createCameraStagingFile(context: Context): File =
    File(ensureStagingDir(context), "capture_${UUID.randomUUID()}.jpg")

  fun fileProviderUri(context: Context, file: File): Uri =
    FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)

  fun cleanupStagingFile(context: Context, rawPath: String?): Boolean {
    val trimmed = rawPath?.trim().orEmpty()
    if (trimmed.isEmpty() || trimmed.startsWith("\\\\") || trimmed.contains('\u0000')) return false
    val resolved = resolveContainedRegularFile(ensureStagingDir(context), File(trimmed)) ?: return false
    return resolved.delete()
  }

  fun resolveAllowedActionFile(context: Context, rawPath: String?): File? {
    val trimmed = rawPath?.trim().orEmpty()
    if (trimmed.isEmpty() || trimmed.startsWith("\\\\") || trimmed.contains('\u0000')) return null
    val candidate = File(trimmed)
    return resolveContainedRegularFile(ensureStagingDir(context), candidate)
      ?: resolveContainedRegularFile(ensureMediaCacheDir(context), candidate)
  }

  fun isContainedRegularFile(rootDir: File, candidate: File): Boolean =
    resolveContainedRegularFile(rootDir, candidate) != null

  private fun resolveContainedRegularFile(rootDir: File, candidate: File): File? = try {
    if (!rootDir.exists() || !rootDir.isDirectory) {
      null
    } else if (!candidate.exists() || !candidate.isFile || Files.isSymbolicLink(candidate.toPath())) {
      null
    } else {
      val rootCanon = rootDir.canonicalPath
      val candCanon = candidate.canonicalPath
      val prefix = if (rootCanon.endsWith(File.separator)) rootCanon else rootCanon + File.separator
      if (!candCanon.startsWith(prefix) || candCanon == rootCanon) {
        null
      } else if (hasSymlinkSegmentBelowRoot(candidate, rootCanon) ||
        hasSymlinkSegmentBelowRoot(File(candCanon), rootCanon)
      ) {
        null
      } else {
        val canonFile = File(candCanon)
        if (Files.isRegularFile(canonFile.toPath(), LinkOption.NOFOLLOW_LINKS)) canonFile else null
      }
    }
  } catch (_: Exception) {
    null
  }

  private fun hasSymlinkSegmentBelowRoot(candidate: File, rootCanon: String): Boolean {
    var cursor: File? = candidate.toPath().toAbsolutePath().normalize().toFile()
    var checkedAny = false
    var steps = 0
    while (cursor != null && steps < MAX_PATH_SEGMENTS) {
      if (cursor.canonicalPath == rootCanon) return !checkedAny
      if (Files.isSymbolicLink(cursor.toPath())) return true
      checkedAny = true
      cursor = cursor.parentFile
      steps++
    }
    return true
  }

  fun copyUriToStaging(context: Context, uri: Uri, maxBytes: Long): StageOutcome {
    val limit = if (maxBytes > 0L) maxBytes else DEFAULT_MAX_BYTES
    val (rawName, reportedSize, rawMime) = queryUriMetadata(context, uri)
    if (reportedSize != null && reportedSize > limit) return StageOutcome.TooLarge(limit)

    val safeName = sanitizeFileName(rawName)
    val mime = rawMime ?: guessMimeType(safeName)
    val stagingDir = ensureStagingDir(context)
    val stagedFile = File(stagingDir, "stage_${UUID.randomUUID()}${extractExt(safeName, mime)}")

    val copied = try {
      streamUriToFile(context, uri, stagedFile, limit)
    } catch (_: IOException) {
      stagedFile.delete()
      return StageOutcome.Failed("IO_ERROR", "Unable to read selected media stream")
    } catch (_: SecurityException) {
      stagedFile.delete()
      return StageOutcome.Failed("PERMISSION_DENIED", "Permission denied reading selected URI")
    }

    if (copied < 0L) {
      stagedFile.delete()
      return StageOutcome.TooLarge(limit)
    }
    if (isHeicMedia(mime, safeName) && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
      return transcodeHeicToJpeg(stagedFile, safeName, stagingDir, limit)
    }
    return StageOutcome.Success(buildPayload(stagedFile.absolutePath, safeName, mime, copied, true))
  }

  fun copyFileToUri(context: Context, sourceFile: File, destUri: Uri): Boolean {
    if (!sourceFile.exists() || !sourceFile.isFile) return false
    return try {
      context.contentResolver.openOutputStream(destUri)?.use { out ->
        FileInputStream(sourceFile).use { input ->
          val buffer = ByteArray(COPY_BUFFER_BYTES)
          while (true) {
            val read = input.read(buffer)
            if (read <= 0) break
            out.write(buffer, 0, read)
          }
          out.flush()
        }
        true
      } ?: false
    } catch (_: IOException) {
      false
    } catch (_: SecurityException) {
      false
    }
  }

  fun sanitizeFileName(raw: String?): String =
    raw?.trim()?.replace(Regex("[/\\\\:*?\"<>|\\p{Cntrl}]"), "_")
      ?.takeIf { it.isNotEmpty() && it != "." && it != ".." } ?: "attachment"

  fun guessMimeType(fileName: String): String {
    val dot = fileName.lastIndexOf('.')
    if (dot > 0 && dot < fileName.length - 1) {
      val ext = fileName.substring(dot + 1).lowercase(Locale.US)
      MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)?.let { return it }
    }
    return "application/octet-stream"
  }

  fun buildPayload(path: String, fileName: String, mimeType: String, sizeBytes: Long, isStaging: Boolean) =
    mapOf("path" to path, "fileName" to fileName, "mimeType" to mimeType, "sizeBytes" to sizeBytes, "isStaging" to isStaging)

  private fun queryUriMetadata(context: Context, uri: Uri): Triple<String?, Long?, String?> {
    var name: String? = null
    var size: Long? = null
    try {
      context.contentResolver.query(
        uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null,
      )?.use { c ->
        if (c.moveToFirst()) {
          val nIdx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
          if (nIdx >= 0 && !c.isNull(nIdx)) name = c.getString(nIdx)
          val sIdx = c.getColumnIndex(OpenableColumns.SIZE)
          if (sIdx >= 0 && !c.isNull(sIdx)) size = c.getLong(sIdx)
        }
      }
    } catch (_: RuntimeException) {
    }
    val mime = try { context.contentResolver.getType(uri) } catch (_: RuntimeException) { null }
    return Triple(name, size, mime)
  }

  private fun streamUriToFile(context: Context, uri: Uri, dest: File, maxBytes: Long): Long {
    val input = context.contentResolver.openInputStream(uri) ?: throw IOException("Stream unavailable")
    input.use { stream ->
      FileOutputStream(dest).use { out ->
        val buffer = ByteArray(COPY_BUFFER_BYTES)
        var total = 0L
        while (true) {
          val read = stream.read(buffer)
          if (read <= 0) break
          total += read.toLong()
          if (total > maxBytes) return -1L
          out.write(buffer, 0, read)
        }
        out.flush()
        return total
      }
    }
  }

  private fun isHeicMedia(mime: String, fileName: String): Boolean {
    val m = mime.lowercase(Locale.US)
    val n = fileName.lowercase(Locale.US)
    return m == "image/heic" || m == "image/heif" || n.endsWith(".heic") || n.endsWith(".heif")
  }

  private fun transcodeHeicToJpeg(heicFile: File, origName: String, stagingDir: File, maxBytes: Long): StageOutcome {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
      return StageOutcome.Success(buildPayload(heicFile.absolutePath, origName, "image/heic", heicFile.length(), true))
    }
    val jpgFile = File(stagingDir, "stage_${UUID.randomUUID()}.jpg")
    var bitmap: Bitmap? = null
    return try {
      bitmap = ImageDecoder.decodeBitmap(ImageDecoder.createSource(heicFile)) { decoder, info, _ ->
        val width = info.size.width
        val height = info.size.height
        if (width !in 1..MAX_IMAGE_DIMENSION_PX || height !in 1..MAX_IMAGE_DIMENSION_PX) {
          throw IOException("HEIC dimensions exceed ${MAX_IMAGE_DIMENSION_PX}x${MAX_IMAGE_DIMENSION_PX}")
        }
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
      }
      FileOutputStream(jpgFile).use { out ->
        if (!bitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, out)) throw IOException("JPEG compress failed")
        out.flush()
      }
      heicFile.delete()
      val size = jpgFile.length()
      if (size > maxBytes) {
        jpgFile.delete()
        StageOutcome.TooLarge(maxBytes)
      } else {
        val base = origName.replace(Regex("\\.(heic|heif)$", RegexOption.IGNORE_CASE), "")
        StageOutcome.Success(buildPayload(jpgFile.absolutePath, "$base.jpg", "image/jpeg", size, true))
      }
    } catch (_: IOException) {
      jpgFile.delete(); heicFile.delete()
      StageOutcome.Failed("TRANSCODE_FAILED", "Unable to transcode HEIC image to JPEG")
    } catch (_: OutOfMemoryError) {
      jpgFile.delete(); heicFile.delete()
      StageOutcome.Failed("TRANSCODE_FAILED", "Insufficient memory to transcode HEIC image")
    } catch (_: RuntimeException) {
      jpgFile.delete(); heicFile.delete()
      StageOutcome.Failed("TRANSCODE_FAILED", "Unexpected error transcoding HEIC image")
    } finally {
      bitmap?.recycle()
    }
  }

  private fun extractExt(fileName: String, mimeType: String): String {
    val dot = fileName.lastIndexOf('.')
    if (dot > 0 && dot < fileName.length - 1) return "." + fileName.substring(dot + 1).lowercase(Locale.US)
    return MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType)?.takeIf { it.isNotBlank() }?.let { ".$it" } ?: ""
  }
}
