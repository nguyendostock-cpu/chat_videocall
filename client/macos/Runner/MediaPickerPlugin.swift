import Cocoa
import FlutterMacOS
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Transparent NSView overlay capturing `.fileURL` drag-and-drop without blocking pointer input.
private final class MediaDropOverlayView: NSView {
  var onDragEntered: (() -> Void)?
  var onDragExited: (() -> Void)?
  var onFilesDropped: (([URL]) -> Bool)?

  override init(frame frameRect: NSRect) {
    super.init(frame: frameRect)
    autoresizingMask = [.width, .height]
    registerForDraggedTypes([.fileURL])
  }

  required init?(coder: NSCoder) { nil }
  override func hitTest(_ point: NSPoint) -> NSView? { nil }

  override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
    let opts: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
    guard sender.draggingPasteboard.canReadObject(forClasses: [NSURL.self], options: opts) else { return [] }
    onDragEntered?()
    return .copy
  }

  override func draggingExited(_ sender: NSDraggingInfo?) { onDragExited?() }

  override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
    onDragExited?()
    let opts: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
    guard let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: opts) as? [URL],
          !urls.isEmpty else { return false }
    return onFilesDropped?(urls) ?? false
  }
}

/// Zero-plugin macOS bridge for `chat.videocall/media_picker` and `chat.videocall/media_actions`.
/// Uses NSOpenPanel, NSSavePanel, NSPasteboard, NSView `.fileURL` DnD, NSWorkspace, and canonical guards.
final class MediaPickerPlugin: NSObject {
  private static let defaultMaxBytes: Int64 = 25 * 1024 * 1024
  private static let minTiffRawBytesCeiling: Int64 = 67_108_864
  private static let maxImageDimensionPx = 8192
  private static let chunkBytes = 64 * 1024
  private static let maxPathSegments = 128
  private static let blockedExecutableExtensions: Set<String> = [
    ".exe", ".com", ".bat", ".cmd", ".ps1", ".psm1", ".vbs", ".vbe", ".js", ".jse",
    ".wsf", ".wsh", ".hta", ".msi", ".msp", ".scr", ".pif", ".lnk", ".url", ".scf",
    ".reg", ".cpl", ".msc", ".jar", ".py", ".sh", ".desktop", ".command", ".terminal",
    ".pkg", ".dmg", ".app", ".appimage", ".run", ".bin",
  ]

  private weak var window: NSWindow?
  private weak var dropOverlayView: MediaDropOverlayView?
  private let pickerChannel: FlutterMethodChannel
  private let actionsChannel: FlutterMethodChannel

  init(messenger: FlutterBinaryMessenger, window: NSWindow) {
    self.window = window
    self.pickerChannel = FlutterMethodChannel(name: "chat.videocall/media_picker", binaryMessenger: messenger)
    self.actionsChannel = FlutterMethodChannel(name: "chat.videocall/media_actions", binaryMessenger: messenger)
    super.init()
    pickerChannel.setMethodCallHandler { [weak self] call, result in self?.handlePickerMethod(call, result: result) }
    actionsChannel.setMethodCallHandler { [weak self] call, result in self?.handleActionsMethod(call, result: result) }
    attachDropOverlay(to: window)
  }

  deinit {
    dropOverlayView?.removeFromSuperview()
    pickerChannel.setMethodCallHandler(nil)
    actionsChannel.setMethodCallHandler(nil)
  }

  private func attachDropOverlay(to window: NSWindow) {
    guard let contentView = window.contentView else { return }
    let overlay = MediaDropOverlayView(frame: contentView.bounds)
    overlay.onDragEntered = { [weak self] in self?.pickerChannel.invokeMethod("onDragEntered", arguments: nil) }
    overlay.onDragExited = { [weak self] in self?.pickerChannel.invokeMethod("onDragExited", arguments: nil) }
    overlay.onFilesDropped = { [weak self] urls in self?.dispatchDroppedURLs(urls) ?? false }
    contentView.addSubview(overlay)
    dropOverlayView = overlay
  }

  private func makePayload(url: URL, size: Int64, mime: String? = nil, isStaging: Bool = false) -> [String: Any] {
    let resolvedMime = mime
      ?? UTType(filenameExtension: url.pathExtension.lowercased())?.preferredMIMEType
      ?? "application/octet-stream"
    return [
      "path": url.path,
      "fileName": url.lastPathComponent,
      "mimeType": resolvedMime,
      "sizeBytes": size,
      "isStaging": isStaging,
    ]
  }

  private func dispatchDroppedURLs(_ urls: [URL]) -> Bool {
    var payloads: [[String: Any]] = []
    for url in urls {
      guard let (canonURL, size) = resolveExternalRegularFileURL(url) else { continue }
      payloads.append(makePayload(url: canonURL, size: size))
    }
    guard !payloads.isEmpty else { return false }
    pickerChannel.invokeMethod("onFilesDropped", arguments: payloads)
    return true
  }

  private func handlePickerMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let maxBytes = extractMaxBytes(args)
    switch call.method {
    case "pickVisualMedia":
      let allowVideo = (args["allowVideo"] as? Bool) ?? true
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
    case "openWithSystemApp": handleOpenWithSystemApp(path: args["path"] as? String, result: result)
    case "saveAsFile": handleSaveAsFile(args: args, result: result)
    case "shareFile": handleShareFile(path: args["path"] as? String, result: result)
    default: result(FlutterMethodNotImplemented)
    }
  }

  private func handleOpenWithSystemApp(path: String?, result: @escaping FlutterResult) {
    guard let raw = path?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
      result(FlutterError(code: "INVALID_ARGUMENT", message: "File path is required", details: nil)); return
    }
    guard let url = resolveAllowedActionFileURL(path: raw) else {
      result(FlutterError(code: "PERMISSION_DENIED", message: "File path is outside allowed media directories", details: nil)); return
    }
    if isBlockedExecutablePath(raw) || isBlockedExecutablePath(url.path) {
      result(FlutterError(code: "BLOCKED_EXECUTABLE_TYPE", message: "Opening executable or script files directly is blocked; use Save As instead", details: nil))
      return
    }
    result(NSNumber(value: NSWorkspace.shared.open(url)))
  }

  private func handleShareFile(path: String?, result: @escaping FlutterResult) {
    guard let raw = path?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
      result(FlutterError(code: "INVALID_ARGUMENT", message: "File path is required", details: nil)); return
    }
    guard let url = resolveAllowedActionFileURL(path: raw) else {
      result(FlutterError(code: "PERMISSION_DENIED", message: "File path is outside allowed media directories", details: nil)); return
    }
    NSWorkspace.shared.activateFileViewerSelecting([url])
    result(NSNumber(value: true))
  }

  private func presentOpenPanel(allowedTypes: [UTType], maxBytes: Int64, result: @escaping FlutterResult) {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    if !allowedTypes.isEmpty { panel.allowedContentTypes = allowedTypes }
    let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      guard let self else { return }
      guard response == .OK, let url = panel.url else { result(nil); return }
      self.resolvePickedURL(url, maxBytes: maxBytes, result: result)
    }
    if let window { panel.beginSheetModal(for: window, completionHandler: finish) }
    else { finish(panel.runModal()) }
  }

  private func resolvePickedURL(_ url: URL, maxBytes: Int64, result: @escaping FlutterResult) {
    guard let (canonURL, size) = resolveExternalRegularFileURL(url) else {
      result(FlutterError(code: "IO_ERROR", message: "Unable to inspect selected file", details: nil)); return
    }
    if size > maxBytes {
      result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "Selected file exceeds maxBytes limit", details: nil)); return
    }
    result(makePayload(url: canonURL, size: size))
  }

  private func hasValidImageDimensions(_ data: Data) -> Bool {
    guard let src = CGImageSourceCreateWithData(data as CFData, nil),
          let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
          let width = (props[kCGImagePropertyPixelWidth] as? NSNumber)?.intValue,
          let height = (props[kCGImagePropertyPixelHeight] as? NSNumber)?.intValue else { return false }
    return width >= 1 && width <= Self.maxImageDimensionPx
      && height >= 1 && height <= Self.maxImageDimensionPx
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
    if let rawPng = pb.data(forType: .png), !rawPng.isEmpty {
      if Int64(rawPng.count) > maxBytes {
        result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "Clipboard image exceeds maxBytes limit", details: nil)); return
      }
      guard hasValidImageDimensions(rawPng) else {
        result(FlutterError(code: "INVALID_IMAGE", message: "Clipboard image dimensions exceed 8192px limit", details: nil)); return
      }
      pngData = rawPng
    } else if let rawTiff = pb.data(forType: .tiff), !rawTiff.isEmpty {
      let scaled = maxBytes.multipliedReportingOverflow(by: 4)
      let tiffCeiling = max(scaled.overflow ? Int64.max : scaled.partialValue, Self.minTiffRawBytesCeiling)
      if Int64(rawTiff.count) > tiffCeiling {
        result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "Clipboard image exceeds maxBytes limit", details: nil)); return
      }
      guard hasValidImageDimensions(rawTiff) else {
        result(FlutterError(code: "INVALID_IMAGE", message: "Clipboard image dimensions exceed 8192px limit", details: nil)); return
      }
      guard let rep = NSBitmapImageRep(data: rawTiff) else { result(nil); return }
      pngData = rep.representation(using: .png, properties: [:])
    }
    guard let data = pngData, !data.isEmpty else { result(nil); return }
    if Int64(data.count) > maxBytes {
      result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "Clipboard image exceeds maxBytes limit", details: nil)); return
    }
    let destURL = ensureStagingDir().appendingPathComponent("clipboard_\(UUID().uuidString).png")
    do {
      try data.write(to: destURL, options: .atomic)
      result(makePayload(url: destURL, size: Int64(data.count), mime: "image/png", isStaging: true))
    } catch {
      result(FlutterError(code: "IO_ERROR", message: "Unable to write clipboard image", details: nil))
    }
  }

  private func handleSaveAsFile(args: [String: Any], result: @escaping FlutterResult) {
    guard let rawSource = (args["sourcePath"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
          !rawSource.isEmpty else {
      result(FlutterError(code: "INVALID_ARGUMENT", message: "Source file path is required", details: nil)); return
    }
    guard let sourceURL = resolveAllowedActionFileURL(path: rawSource) else {
      result(FlutterError(code: "PERMISSION_DENIED", message: "Source file is outside allowed media directories", details: nil)); return
    }
    let panel = NSSavePanel()
    let suggested = (args["suggestedFileName"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
    panel.nameFieldStringValue = (suggested?.isEmpty == false) ? suggested! : sourceURL.lastPathComponent
    let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      guard let self else { return }
      guard response == .OK, let destURL = panel.url else { result(nil); return }
      if self.streamCopyFile(from: sourceURL, to: destURL) { result(destURL.path) }
      else { result(FlutterError(code: "SAVE_FAILED", message: "Unable to save destination file", details: nil)) }
    }
    if let window { panel.beginSheetModal(for: window, completionHandler: finish) }
    else { finish(panel.runModal()) }
  }

  private func cleanupStagingFile(path: String?) -> Bool {
    guard let candURL = resolveContainedRegularFileURL(root: ensureStagingDir(), rawPath: path) else { return false }
    return (try? FileManager.default.removeItem(atPath: candURL.path)) != nil
  }

  private func resolveAllowedActionFileURL(path: String?) -> URL? {
    if let staged = resolveContainedRegularFileURL(root: ensureStagingDir(), rawPath: path) { return staged }
    guard let cacheDir = ensureMediaCacheDir() else { return nil }
    return resolveContainedRegularFileURL(root: cacheDir, rawPath: path)
  }

  private func normalizeMacSystemPrefix(_ path: String) -> String {
    for prefix in ["/var", "/tmp", "/etc"] {
      if path == prefix || path.hasPrefix(prefix + "/") { return "/private" + path }
    }
    return path
  }

  private func resolveExternalRegularFileURL(_ url: URL) -> (URL, Int64)? {
    guard url.isFileURL else { return nil }
    let rawPath = url.path
    guard !rawPath.isEmpty, !rawPath.contains("\0"), !rawPath.hasPrefix("//"), !rawPath.hasPrefix("\\\\") else { return nil }
    let fm = FileManager.default
    guard let rawAttrs = try? fm.attributesOfItem(atPath: rawPath),
          (rawAttrs[.type] as? FileAttributeType) == .typeRegular else { return nil }
    let expectedCanon = normalizeMacSystemPrefix(url.standardizedFileURL.path)
    let canon = url.resolvingSymlinksInPath().standardizedFileURL
    guard !canon.path.isEmpty, !canon.path.contains("\0"), !canon.path.hasPrefix("//"),
          canon.path == expectedCanon else { return nil }
    guard !hasSymlinkSegmentAboveRoot(candidate: URL(fileURLWithPath: expectedCanon)) else { return nil }
    guard let canonAttrs = try? fm.attributesOfItem(atPath: canon.path),
          (canonAttrs[.type] as? FileAttributeType) == .typeRegular,
          let sizeNum = canonAttrs[.size] as? NSNumber,
          sizeNum.int64Value >= 0 else { return nil }
    return (canon, sizeNum.int64Value)
  }

  private func hasSymlinkSegmentAboveRoot(candidate: URL) -> Bool {
    let fm = FileManager.default
    var cursor = candidate
    for _ in 0..<Self.maxPathSegments {
      if cursor.path == "/" { return false }
      guard let attrs = try? fm.attributesOfItem(atPath: cursor.path),
            let fileType = attrs[.type] as? FileAttributeType,
            fileType != .typeSymbolicLink else { return true }
      let parent = cursor.deletingLastPathComponent()
      if parent.path == cursor.path { return false }
      cursor = parent
    }
    return true
  }

  private func resolveContainedRegularFileURL(root: URL, rawPath: String?) -> URL? {
    guard let raw = rawPath?.trimmingCharacters(in: .whitespacesAndNewlines),
          !raw.isEmpty, !raw.hasPrefix("\\\\"), !raw.hasPrefix("//"), !raw.contains("\0") else { return nil }
    let fm = FileManager.default
    var rootIsDir: ObjCBool = false
    guard fm.fileExists(atPath: root.path, isDirectory: &rootIsDir), rootIsDir.boolValue else { return nil }
    let candidate = URL(fileURLWithPath: raw)
    guard let attrs = try? fm.attributesOfItem(atPath: candidate.path),
          (attrs[.type] as? FileAttributeType) == .typeRegular else { return nil }
    let rootCanon = root.resolvingSymlinksInPath().standardizedFileURL.path
    let candCanon = candidate.resolvingSymlinksInPath().standardizedFileURL.path
    let prefix = rootCanon.hasSuffix("/") ? rootCanon : rootCanon + "/"
    guard candCanon.hasPrefix(prefix), candCanon != rootCanon else { return nil }
    guard !hasSymlinkSegmentBelowRoot(candidate: candidate.standardizedFileURL, rootCanon: rootCanon),
          !hasSymlinkSegmentBelowRoot(candidate: URL(fileURLWithPath: candCanon), rootCanon: rootCanon) else { return nil }
    guard let canonAttrs = try? fm.attributesOfItem(atPath: candCanon),
          (canonAttrs[.type] as? FileAttributeType) == .typeRegular else { return nil }
    return URL(fileURLWithPath: candCanon)
  }

  private func hasSymlinkSegmentBelowRoot(candidate: URL, rootCanon: String) -> Bool {
    let fm = FileManager.default
    var cursor = candidate
    var checkedAny = false
    for _ in 0..<Self.maxPathSegments {
      if cursor.resolvingSymlinksInPath().standardizedFileURL.path == rootCanon { return !checkedAny }
      guard let attrs = try? fm.attributesOfItem(atPath: cursor.path),
            let fileType = attrs[.type] as? FileAttributeType,
            fileType != .typeSymbolicLink else { return true }
      checkedAny = true
      let parent = cursor.deletingLastPathComponent()
      if parent.path == cursor.path { break }
      cursor = parent
    }
    return true
  }

  private func isBlockedExecutablePath(_ path: String) -> Bool {
    let name = URL(fileURLWithPath: path).lastPathComponent.lowercased()
    guard let dot = name.lastIndex(of: ".") else { return false }
    return Self.blockedExecutableExtensions.contains(String(name[dot...]))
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

  private func ensureMediaCacheDir() -> URL? {
    PlatformStorageChannel.resolveAppFilesURL()?.appendingPathComponent("media_cache", isDirectory: true)
  }

  private func extractMaxBytes(_ args: [String: Any]) -> Int64 {
    if let num = args["maxBytes"] as? NSNumber, num.int64Value > 0 { return num.int64Value }
    return Self.defaultMaxBytes
  }
}
