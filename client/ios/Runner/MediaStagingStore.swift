import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Bounded 64 KiB disk-streaming copy, HEIC->JPEG transcoding, and canonical
/// `media_staging/` & `media_cache/` containment guards for iOS media flows.
enum MediaStagingStore {
  static let defaultMaxBytes: Int64 = 25 * 1024 * 1024
  private static let chunkBytes = 64 * 1024
  private static let maxImageDimensionPx = 8192
  private static let maxPathSegments = 128

  enum StageOutcome {
    case success([String: Any])
    case tooLarge
    case failed(String, String)
  }

  static func ensureStagingDir() -> URL {
    let dir = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
      .appendingPathComponent("media_staging", isDirectory: true)
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
  }

  static func ensureMediaCacheDir() -> URL? {
    PlatformStorageChannel.resolveAppFilesURL()?
      .appendingPathComponent("media_cache", isDirectory: true)
  }

  static func resolveAllowedActionFileURL(path: String?) -> URL? {
    if let staged = resolveContainedRegularFileURL(root: ensureStagingDir(), rawPath: path) {
      return staged
    }
    guard let cacheDir = ensureMediaCacheDir() else { return nil }
    return resolveContainedRegularFileURL(root: cacheDir, rawPath: path)
  }

  static func cleanupStagingFile(path: String?) -> Bool {
    guard let candURL = resolveContainedRegularFileURL(root: ensureStagingDir(), rawPath: path) else {
      return false
    }
    return (try? FileManager.default.removeItem(atPath: candURL.path)) != nil
  }

  static func stageFile(from sourceURL: URL, suggestedName: String?, maxBytes: Int64) -> StageOutcome {
    if let attrSize = (try? FileManager.default.attributesOfItem(atPath: sourceURL.path)[.size] as? NSNumber)?.int64Value,
       attrSize > maxBytes {
      return .tooLarge
    }
    let originalName = sanitizeFileName(suggestedName ?? sourceURL.lastPathComponent)
    let ext = sourceURL.pathExtension.lowercased()
    let utType = UTType(filenameExtension: ext)
    if utType == .heic || utType == .heif || ext == "heic" || ext == "heif" {
      return transcodeHeicToJpeg(sourceURL: sourceURL, originalName: originalName, maxBytes: maxBytes)
    }
    let destURL = ensureStagingDir().appendingPathComponent("stage_\(UUID().uuidString)_\(originalName)")
    switch streamCopy(from: sourceURL, to: destURL, maxBytes: maxBytes) {
    case .success(let size):
      let mime = utType?.preferredMIMEType ?? "application/octet-stream"
      return .success(buildPayload(path: destURL.path, fileName: originalName, mimeType: mime, sizeBytes: size))
    case .tooLarge:
      return .tooLarge
    case .failed(let msg):
      return .failed("IO_ERROR", msg)
    }
  }

  static func writeStagedData(_ data: Data, fileName: String, mimeType: String, maxBytes: Int64) -> StageOutcome {
    let size = Int64(data.count)
    if size > maxBytes { return .tooLarge }
    let safeName = sanitizeFileName(fileName)
    let dest = ensureStagingDir().appendingPathComponent(safeName)
    do {
      try data.write(to: dest, options: .atomic)
      return .success(buildPayload(path: dest.path, fileName: safeName, mimeType: mimeType, sizeBytes: size))
    } catch {
      return .failed("IO_ERROR", "Unable to write staged media file")
    }
  }

  static func sanitizeFileName(_ raw: String) -> String {
    let clean = raw.replacingOccurrences(of: "[/\\\\:*?\"<>|\\x00-\\x1F]", with: "_", options: .regularExpression)
      .trimmingCharacters(in: .whitespacesAndNewlines)
    return (clean.isEmpty || clean == "." || clean == "..") ? "attachment" : clean
  }

  static func buildPayload(path: String, fileName: String, mimeType: String, sizeBytes: Int64) -> [String: Any] {
    ["path": path, "fileName": fileName, "mimeType": mimeType, "sizeBytes": sizeBytes, "isStaging": true]
  }

  private static func resolveContainedRegularFileURL(root: URL, rawPath: String?) -> URL? {
    guard let raw = rawPath?.trimmingCharacters(in: .whitespacesAndNewlines),
          !raw.isEmpty,
          !raw.hasPrefix("\\\\"),
          !raw.hasPrefix("//"),
          !raw.contains("\0") else {
      return nil
    }
    let fm = FileManager.default
    var rootIsDir: ObjCBool = false
    guard fm.fileExists(atPath: root.path, isDirectory: &rootIsDir), rootIsDir.boolValue else {
      return nil
    }
    let candidate = URL(fileURLWithPath: raw)
    guard let attrs = try? fm.attributesOfItem(atPath: candidate.path),
          (attrs[.type] as? FileAttributeType) == .typeRegular else {
      return nil
    }
    let rootCanon = root.resolvingSymlinksInPath().standardizedFileURL.path
    let candCanon = candidate.resolvingSymlinksInPath().standardizedFileURL.path
    let prefix = rootCanon.hasSuffix("/") ? rootCanon : rootCanon + "/"
    guard candCanon.hasPrefix(prefix), candCanon != rootCanon else { return nil }
    guard !hasSymlinkSegmentBelowRoot(candidate: candidate.standardizedFileURL, rootCanon: rootCanon),
          !hasSymlinkSegmentBelowRoot(candidate: URL(fileURLWithPath: candCanon), rootCanon: rootCanon) else {
      return nil
    }
    guard let canonAttrs = try? fm.attributesOfItem(atPath: candCanon),
          (canonAttrs[.type] as? FileAttributeType) == .typeRegular else {
      return nil
    }
    return URL(fileURLWithPath: candCanon)
  }

  private static func hasSymlinkSegmentBelowRoot(candidate: URL, rootCanon: String) -> Bool {
    let fm = FileManager.default
    var cursor = candidate
    var checkedAny = false
    for _ in 0..<maxPathSegments {
      let curCanon = cursor.resolvingSymlinksInPath().standardizedFileURL.path
      if curCanon == rootCanon { return !checkedAny }
      guard let attrs = try? fm.attributesOfItem(atPath: cursor.path),
            let fileType = attrs[.type] as? FileAttributeType,
            fileType != .typeSymbolicLink else {
        return true
      }
      checkedAny = true
      let parent = cursor.deletingLastPathComponent()
      if parent.path == cursor.path { break }
      cursor = parent
    }
    return true
  }

  private enum CopyOutcome { case success(Int64), tooLarge, failed(String) }

  private static func streamCopy(from src: URL, to dst: URL, maxBytes: Int64) -> CopyOutcome {
    let fm = FileManager.default
    if let attrSize = (try? fm.attributesOfItem(atPath: src.path)[.size] as? NSNumber)?.int64Value, attrSize > maxBytes {
      return .tooLarge
    }
    guard let reader = try? FileHandle(forReadingFrom: src) else { return .failed("Unable to open source") }
    defer { try? reader.close() }
    fm.createFile(atPath: dst.path, contents: nil)
    guard let writer = try? FileHandle(forWritingTo: dst) else {
      try? fm.removeItem(at: dst); return .failed("Unable to create staging file")
    }
    var total: Int64 = 0
    while true {
      let chunk = (try? reader.read(upToCount: chunkBytes)) ?? Data()
      if chunk.isEmpty { break }
      total += Int64(chunk.count)
      if total > maxBytes {
        try? writer.close(); try? fm.removeItem(at: dst); return .tooLarge
      }
      do { try writer.write(contentsOf: chunk) } catch {
        try? writer.close(); try? fm.removeItem(at: dst); return .failed("Write failed")
      }
    }
    try? writer.close()
    return .success(total)
  }

  private static func transcodeHeicToJpeg(sourceURL: URL, originalName: String, maxBytes: Int64) -> StageOutcome {
    if let attrSize = (try? FileManager.default.attributesOfItem(atPath: sourceURL.path)[.size] as? NSNumber)?.int64Value,
       attrSize > maxBytes {
      return .tooLarge
    }
    let base = originalName.replacingOccurrences(of: "\\.(heic|heif)$", with: "", options: [.regularExpression, .caseInsensitive])
    let destURL = ensureStagingDir().appendingPathComponent("stage_\(UUID().uuidString).jpg")
    guard let src = CGImageSourceCreateWithURL(sourceURL as CFURL, nil) else {
      return .failed("TRANSCODE_FAILED", "Unable to read HEIC image source")
    }
    guard let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [String: Any],
          let width = (props[kCGImagePropertyPixelWidth as String] as? NSNumber)?.intValue,
          let height = (props[kCGImagePropertyPixelHeight as String] as? NSNumber)?.intValue,
          (1...maxImageDimensionPx).contains(width),
          (1...maxImageDimensionPx).contains(height) else {
      return .failed("TRANSCODE_FAILED", "HEIC image dimensions are invalid or exceed 8192x8192")
    }
    guard let dest = CGImageDestinationCreateWithURL(destURL as CFURL, UTType.jpeg.identifier as CFString, 1, nil) else {
      return .failed("TRANSCODE_FAILED", "Unable to transcode HEIC image")
    }
    CGImageDestinationAddImageFromSource(dest, src, 0, [kCGImageDestinationLossyCompressionQuality: 0.88] as CFDictionary)
    guard CGImageDestinationFinalize(dest),
          let size = (try? FileManager.default.attributesOfItem(atPath: destURL.path)[.size] as? NSNumber)?.int64Value else {
      try? FileManager.default.removeItem(at: destURL)
      return .failed("TRANSCODE_FAILED", "Failed writing JPEG output")
    }
    if size > maxBytes {
      try? FileManager.default.removeItem(at: destURL)
      return .tooLarge
    }
    return .success(buildPayload(path: destURL.path, fileName: "\(base).jpg", mimeType: "image/jpeg", sizeBytes: size))
  }
}
