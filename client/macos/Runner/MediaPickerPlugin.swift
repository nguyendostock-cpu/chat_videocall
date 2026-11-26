import Cocoa
import FlutterMacOS
import Foundation
import UniformTypeIdentifiers

/// Zero-plugin macOS bridge for `chat.videocall/media_picker` and `chat.videocall/media_actions`.
/// Uses NSOpenPanel, NSSavePanel, NSPasteboard, NSWorkspace, and canonical media_staging guards.
final class MediaPickerPlugin: NSObject {
  private static let defaultMaxBytes: Int64 = 25 * 1024 * 1024
  private static let chunkBytes = 64 * 1024

  private weak var window: NSWindow?
  private let pickerChannel: FlutterMethodChannel
  private let actionsChannel: FlutterMethodChannel

  init(messenger: FlutterBinaryMessenger, window: NSWindow) {
    self.window = window
    self.pickerChannel = FlutterMethodChannel(name: "chat.videocall/media_picker", binaryMessenger: messenger)
    self.actionsChannel = FlutterMethodChannel(name: "chat.videocall/media_actions", binaryMessenger: messenger)
    super.init()
    pickerChannel.setMethodCallHandler { [weak self] call, result in
      self?.handlePickerMethod(call, result: result)
    }
    actionsChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleActionsMethod(call, result: result)
    }
  }

  deinit {
    pickerChannel.setMethodCallHandler(nil)
    actionsChannel.setMethodCallHandler(nil)
  }

  private func handlePickerMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let maxBytes = extractMaxBytes(args)
    switch call.method {
    case "pickVisualMedia":
      let allowVideo = (args["allowVideo"] as? Bool) ?? false
      let types: [UTType] = allowVideo ? [.image, .movie, .audiovisualContent] : [.image]
      presentOpenPanel(allowedTypes: types, maxBytes: maxBytes, result: result)
    case "pickDocument":
      presentOpenPanel(allowedTypes: [], maxBytes: maxBytes, result: result)
    case "capturePhoto":
      result(FlutterError(code: "UNAVAILABLE", message: "Camera capture is unavailable on desktop", details: nil))
    case "readClipboardImage":
      handleReadClipboardImage(maxBytes: maxBytes, result: result)
    case "cleanupStagingFile":
      result(NSNumber(value: cleanupStagingFile(path: args["path"] as? String)))
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func handleActionsMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "openWithSystemApp":
      guard let url = resolveExistingFileURL(path: args["path"] as? String) else {
        result(NSNumber(value: false))
        return
      }
      result(NSNumber(value: NSWorkspace.shared.open(url)))
    case "saveAsFile":
      handleSaveAsFile(args: args, result: result)
    case "shareFile":
      guard let url = resolveExistingFileURL(path: args["path"] as? String) else {
        result(NSNumber(value: false))
        return
      }
      NSWorkspace.shared.activateFileViewerSelecting([url])
      result(NSNumber(value: true))
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func presentOpenPanel(
    allowedTypes: [UTType],
    maxBytes: Int64,
    result: @escaping FlutterResult
  ) {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    if !allowedTypes.isEmpty {
      panel.allowedContentTypes = allowedTypes
    }
    let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      guard let self else { return }
      guard response == .OK, let url = panel.url else {
        result(nil)
        return
      }
      self.resolvePickedURL(url, maxBytes: maxBytes, result: result)
    }
    if let window {
      panel.beginSheetModal(for: window, completionHandler: finish)
    } else {
      finish(panel.runModal())
    }
  }

  private func resolvePickedURL(_ url: URL, maxBytes: Int64, result: @escaping FlutterResult) {
    guard let size = fileSizeBytes(url: url) else {
      result(FlutterError(code: "IO_ERROR", message: "Unable to inspect selected file", details: nil))
      return
    }
    if size > maxBytes {
      result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "Selected file exceeds maxBytes limit", details: nil))
      return
    }
    let mime = UTType(filenameExtension: url.pathExtension.lowercased())?.preferredMIMEType
      ?? "application/octet-stream"
    result([
      "path": url.path,
      "fileName": url.lastPathComponent,
      "mimeType": mime,
      "sizeBytes": size,
      "isStaging": false,
    ])
  }

  private func handleReadClipboardImage(maxBytes: Int64, result: @escaping FlutterResult) {
    let pb = NSPasteboard.general
    if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
       let firstURL = urls.first,
       let ut = UTType(filenameExtension: firstURL.pathExtension.lowercased()),
       ut.conforms(to: .image) {
      resolvePickedURL(firstURL, maxBytes: maxBytes, result: result)
      return
    }
    var pngData: Data?
    if let rawPng = pb.data(forType: .png) {
      pngData = rawPng
    } else if let rawTiff = pb.data(forType: .tiff),
              let rep = NSBitmapImageRep(data: rawTiff) {
      pngData = rep.representation(using: .png, properties: [:])
    }
    guard let data = pngData, !data.isEmpty else {
      result(nil)
      return
    }
    if Int64(data.count) > maxBytes {
      result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "Clipboard image exceeds maxBytes limit", details: nil))
      return
    }
    let fileName = "clipboard_\(UUID().uuidString).png"
    let destURL = ensureStagingDir().appendingPathComponent(fileName)
    do {
      try data.write(to: destURL, options: .atomic)
      result([
        "path": destURL.path,
        "fileName": fileName,
        "mimeType": "image/png",
        "sizeBytes": Int64(data.count),
        "isStaging": true,
      ])
    } catch {
      result(FlutterError(code: "IO_ERROR", message: "Unable to write clipboard image", details: nil))
    }
  }

  private func handleSaveAsFile(args: [String: Any], result: @escaping FlutterResult) {
    guard let sourceURL = resolveExistingFileURL(path: args["sourcePath"] as? String) else {
      result(FlutterError(code: "NOT_FOUND", message: "Source file unavailable", details: nil))
      return
    }
    let panel = NSSavePanel()
    let suggested = (args["suggestedFileName"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
    panel.nameFieldStringValue = (suggested?.isEmpty == false) ? suggested! : sourceURL.lastPathComponent
    let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      guard let self else { return }
      guard response == .OK, let destURL = panel.url else {
        result(nil)
        return
      }
      if self.streamCopyFile(from: sourceURL, to: destURL) {
        result(destURL.path)
      } else {
        result(FlutterError(code: "SAVE_FAILED", message: "Unable to save destination file", details: nil))
      }
    }
    if let window {
      panel.beginSheetModal(for: window, completionHandler: finish)
    } else {
      finish(panel.runModal())
    }
  }

  private func cleanupStagingFile(path: String?) -> Bool {
    guard let raw = path?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return false }
    let fm = FileManager.default
    let candidate = URL(fileURLWithPath: raw)
    guard let attrs = try? fm.attributesOfItem(atPath: candidate.path),
          let fileType = attrs[.type] as? FileAttributeType,
          fileType == .typeRegular else {
      return false
    }
    let stagingCanon = ensureStagingDir().resolvingSymlinksInPath().standardizedFileURL.path
    let candCanon = candidate.resolvingSymlinksInPath().standardizedFileURL.path
    let prefix = stagingCanon.hasSuffix("/") ? stagingCanon : stagingCanon + "/"
    guard candCanon.hasPrefix(prefix), candCanon != stagingCanon else { return false }
    return (try? fm.removeItem(atPath: candCanon)) != nil
  }

  private func streamCopyFile(from src: URL, to dst: URL) -> Bool {
    guard let reader = try? FileHandle(forReadingFrom: src) else { return false }
    defer { try? reader.close() }
    FileManager.default.createFile(atPath: dst.path, contents: nil)
    guard let writer = try? FileHandle(forWritingTo: dst) else { return false }
    defer { try? writer.close() }
    while true {
      let chunk = (try? reader.read(upToCount: Self.chunkBytes)) ?? Data()
      if chunk.isEmpty { break }
      do { try writer.write(contentsOf: chunk) } catch { return false }
    }
    return true
  }

  private func ensureStagingDir() -> URL {
    let dir = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
      .appendingPathComponent("media_staging", isDirectory: true)
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
  }

  private func resolveExistingFileURL(path: String?) -> URL? {
    guard let raw = path?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return nil }
    let url = URL(fileURLWithPath: raw)
    var isDir: ObjCBool = false
    guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir), !isDir.boolValue else { return nil }
    return url
  }

  private func fileSizeBytes(url: URL) -> Int64? {
    guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
          let num = attrs[.size] as? NSNumber else { return nil }
    return num.int64Value
  }

  private func extractMaxBytes(_ args: [String: Any]) -> Int64 {
    if let num = args["maxBytes"] as? NSNumber, num.int64Value > 0 { return num.int64Value }
    return Self.defaultMaxBytes
  }
}
