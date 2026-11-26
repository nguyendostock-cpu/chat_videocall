import Flutter
import Foundation

/// Dedicated iOS bridge for `chat.videocall/platform_storage` (LOW-W51-01, STO-04, STO-07).
/// Marks `media_cache` and `ios_nse_spool` as excluded from iCloud backup at launch.
final class PlatformStorageChannel: NSObject {
  private static let maxPathWalkDepth = 128
  private let channel: FlutterMethodChannel

  init(registrar: FlutterPluginRegistrar) {
    self.channel = FlutterMethodChannel(
      name: "chat.videocall/platform_storage",
      binaryMessenger: registrar.messenger()
    )
    super.init()
    ensureDefaultBackupExclusions()
    channel.setMethodCallHandler { [weak self] call, result in
      self?.handleMethodCall(call, result: result)
    }
  }

  deinit { channel.setMethodCallHandler(nil) }

  static func resolveAppFilesURL() -> URL? {
    let fm = FileManager.default
    guard let base = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
      ?? fm.urls(for: .documentDirectory, in: .userDomainMask).first else { return nil }
    return base.appendingPathComponent("chat_videocall", isDirectory: true)
  }

  private static func resolveTempDirURL() -> URL {
    URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
  }

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "getAppFilesDir":
      guard let dir = Self.resolveAppFilesURL() else {
        result(FlutterError(code: "STORAGE_UNAVAILABLE", message: "Application Support unavailable", details: nil))
        return
      }
      do {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        result(dir.path)
      } catch {
        result(FlutterError(code: "STORAGE_CREATE_FAILED", message: "Failed to create app dir", details: nil))
      }
    case "getAvailableDiskBytes":
      result(queryAvailableDiskBytes(requestedPath: args["path"] as? String))
    case "getMediaStagingDir":
      let dir = Self.resolveTempDirURL().appendingPathComponent("media_staging", isDirectory: true)
      do {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        result(dir.path)
      } catch {
        result(FlutterError(code: "STORAGE_CREATE_FAILED", message: "Failed to create staging dir", details: nil))
      }
    case "excludeFromBackup":
      result(NSNumber(value: applyExcludeFromBackup(paths: args["paths"] as? [String] ?? [])))
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func queryAvailableDiskBytes(requestedPath: String?) -> NSNumber? {
    guard let url = resolveExistingVolumeURL(requestedPath: requestedPath) else { return nil }
    let keys: Set<URLResourceKey> = [.volumeAvailableCapacityForImportantUsageKey, .volumeAvailableCapacityKey]
    guard let values = try? url.resourceValues(forKeys: keys) else { return nil }
    if let important = values.volumeAvailableCapacityForImportantUsage, important >= 0 {
      return NSNumber(value: important)
    }
    if let standard = values.volumeAvailableCapacity, standard >= 0 {
      return NSNumber(value: Int64(standard))
    }
    return nil
  }

  private func ensureDefaultBackupExclusions() {
    guard let appDir = Self.resolveAppFilesURL() else { return }
    for sub in ["media_cache", "ios_nse_spool"] {
      var dir = appDir.appendingPathComponent(sub, isDirectory: true)
      try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      try? dir.setResourceValues(values)
    }
  }

  private func applyExcludeFromBackup(paths: [String]) -> Bool {
    var allOk = true
    let fm = FileManager.default
    let allowedRoots = [Self.resolveAppFilesURL(), Self.resolveTempDirURL()].compactMap { $0 }
    for raw in paths {
      let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
      if trimmed.isEmpty { continue }
      if Self.isUnsafeRawPath(trimmed) { allOk = false; continue }
      let rawURL = URL(fileURLWithPath: trimmed)
      let candCanon = Self.canonicalPathPreservingMissingSuffix(rawURL)
      guard allowedRoots.contains(where: { Self.isPath(candCanon, insideRoot: $0) }) else {
        allOk = false
        continue
      }
      if fm.fileExists(atPath: rawURL.path),
         let attrs = try? fm.attributesOfItem(atPath: rawURL.path),
         (attrs[.type] as? FileAttributeType) == .typeSymbolicLink {
        allOk = false
        continue
      }
      var targetURL = URL(fileURLWithPath: candCanon)
      if !fm.fileExists(atPath: targetURL.path) {
        do { try fm.createDirectory(at: targetURL, withIntermediateDirectories: true) } catch {
          allOk = false
          continue
        }
      }
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      do { try targetURL.setResourceValues(values) } catch { allOk = false }
    }
    return allOk
  }

  private func resolveExistingVolumeURL(requestedPath: String?) -> URL? {
    let fm = FileManager.default
    let allowedRoots = [
      Self.resolveAppFilesURL(),
      Self.resolveTempDirURL(),
      fm.urls(for: .cachesDirectory, in: .userDomainMask).first,
    ].compactMap { $0 }

    if let raw = requestedPath?.trimmingCharacters(in: .whitespacesAndNewlines),
       !raw.isEmpty,
       !Self.isUnsafeRawPath(raw) {
      let candCanon = Self.canonicalPathPreservingMissingSuffix(URL(fileURLWithPath: raw))
      if allowedRoots.contains(where: { Self.isPath(candCanon, insideRoot: $0) }) {
        var cursor = URL(fileURLWithPath: candCanon)
        for _ in 0..<Self.maxPathWalkDepth {
          if !allowedRoots.contains(where: { Self.isPath(cursor.path, insideRoot: $0) }) { break }
          if fm.fileExists(atPath: cursor.path) { return cursor }
          let parent = cursor.deletingLastPathComponent()
          if parent.path == cursor.path { break }
          cursor = parent
        }
      }
    }
    guard let appDir = Self.resolveAppFilesURL() else { return nil }
    try? fm.createDirectory(at: appDir, withIntermediateDirectories: true)
    return appDir
  }

  private static func isUnsafeRawPath(_ raw: String) -> Bool {
    raw.hasPrefix("\\\\") || raw.hasPrefix("//") || raw.contains("\0")
      || raw.split(separator: "/").contains("..")
  }

  private static func canonicalPathPreservingMissingSuffix(_ url: URL) -> String {
    let fm = FileManager.default
    var cursor = url.standardizedFileURL
    var missing: [String] = []
    for _ in 0..<maxPathWalkDepth {
      if fm.fileExists(atPath: cursor.path) || cursor.path == "/" { break }
      missing.append(cursor.lastPathComponent)
      let parent = cursor.deletingLastPathComponent()
      if parent.path == cursor.path { break }
      cursor = parent
    }
    var resolved = cursor.resolvingSymlinksInPath().standardizedFileURL
    for component in missing.reversed() {
      resolved.appendPathComponent(component)
    }
    return resolved.standardizedFileURL.path
  }

  private static func isPath(_ candPath: String, insideRoot root: URL) -> Bool {
    let rootCanon = canonicalPathPreservingMissingSuffix(root)
    let prefix = rootCanon.hasSuffix("/") ? rootCanon : rootCanon + "/"
    return candPath == rootCanon || candPath.hasPrefix(prefix)
  }
}
