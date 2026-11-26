import Flutter
import Foundation

/// Dedicated iOS bridge for `chat.videocall/platform_storage` (LOW-W51-01, STO-04, STO-07).
/// Marks `media_cache` and `ios_nse_spool` as excluded from iCloud backup at launch.
final class PlatformStorageChannel: NSObject {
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

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "getAppFilesDir":
      guard let dir = resolveAppFilesURL() else {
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
      let dir = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        .appendingPathComponent("media_staging", isDirectory: true)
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
    guard let appDir = resolveAppFilesURL() else { return }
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
    for raw in paths {
      let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
      if trimmed.isEmpty { continue }
      var url = URL(fileURLWithPath: trimmed)
      if !fm.fileExists(atPath: url.path) {
        try? fm.createDirectory(at: url, withIntermediateDirectories: true)
      }
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      do { try url.setResourceValues(values) } catch { allOk = false }
    }
    return allOk
  }

  private func resolveAppFilesURL() -> URL? {
    let fm = FileManager.default
    guard let base = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
      ?? fm.urls(for: .documentDirectory, in: .userDomainMask).first else { return nil }
    return base.appendingPathComponent("chat_videocall", isDirectory: true)
  }

  private func resolveExistingVolumeURL(requestedPath: String?) -> URL? {
    let fm = FileManager.default
    if let raw = requestedPath?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
      var cursor = URL(fileURLWithPath: raw)
      while cursor.path != "/" {
        if fm.fileExists(atPath: cursor.path) { return cursor }
        let parent = cursor.deletingLastPathComponent()
        if parent.path == cursor.path { break }
        cursor = parent
      }
    }
    guard let appDir = resolveAppFilesURL() else { return nil }
    try? fm.createDirectory(at: appDir, withIntermediateDirectories: true)
    return appDir
  }
}
