import AVFoundation
import Flutter
import Foundation
import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// Zero-plugin iOS bridge for `chat.videocall/media_picker` and `chat.videocall/media_actions`.
/// Uses PHPickerViewController, UIDocumentPickerViewController, UIImagePickerController,
/// UIPasteboard, UIDocumentInteractionController, and UIActivityViewController.
final class MediaPickerPlugin: NSObject {
  private let pickerChannel: FlutterMethodChannel
  private let actionsChannel: FlutterMethodChannel
  private let ioQueue = DispatchQueue(label: "com.chatvideocall.ios.media_picker", qos: .userInitiated)

  private var pendingResult: FlutterResult?
  private var pendingMaxBytes: Int64 = MediaStagingStore.defaultMaxBytes
  private var pendingExportTempURL: URL?
  private var activeDocInteraction: UIDocumentInteractionController?

  init(registrar: FlutterPluginRegistrar) {
    self.pickerChannel = FlutterMethodChannel(name: "chat.videocall/media_picker", binaryMessenger: registrar.messenger())
    self.actionsChannel = FlutterMethodChannel(name: "chat.videocall/media_actions", binaryMessenger: registrar.messenger())
    super.init()
    pickerChannel.setMethodCallHandler { [weak self] call, result in self?.handlePickerMethod(call, result: result) }
    actionsChannel.setMethodCallHandler { [weak self] call, result in self?.handleActionsMethod(call, result: result) }
  }

  deinit {
    pickerChannel.setMethodCallHandler(nil)
    actionsChannel.setMethodCallHandler(nil)
    settlePending(nil)
  }

  private func handlePickerMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let maxBytes = (args["maxBytes"] as? NSNumber)?.int64Value.nonZeroPositive ?? MediaStagingStore.defaultMaxBytes
    switch call.method {
    case "pickVisualMedia":
      presentPhotoPicker(allowVideo: (args["allowVideo"] as? Bool) ?? true, maxBytes: maxBytes, result: result)
    case "pickDocument":
      presentDocumentPicker(maxBytes: maxBytes, result: result)
    case "capturePhoto":
      presentCameraPicker(maxBytes: maxBytes, result: result)
    case "readClipboardImage":
      handleReadClipboardImage(maxBytes: maxBytes, result: result)
    case "cleanupStagingFile":
      result(NSNumber(value: MediaStagingStore.cleanupStagingFile(path: args["path"] as? String)))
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

  private func presentPhotoPicker(allowVideo: Bool, maxBytes: Int64, result: @escaping FlutterResult) {
    guard let presenter = topViewController() else {
      result(FlutterError(code: "UNAVAILABLE", message: "No active view controller", details: nil)); return
    }
    settlePending(nil); pendingResult = result; pendingMaxBytes = maxBytes
    var config = PHPickerConfiguration()
    config.selectionLimit = 1
    config.filter = allowVideo ? .any(of: [.images, .videos]) : .images
    let picker = PHPickerViewController(configuration: config)
    picker.delegate = self; picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  private func presentDocumentPicker(maxBytes: Int64, result: @escaping FlutterResult) {
    guard let presenter = topViewController() else {
      result(FlutterError(code: "UNAVAILABLE", message: "No active view controller", details: nil)); return
    }
    settlePending(nil); pendingResult = result; pendingMaxBytes = maxBytes
    let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: false)
    picker.allowsMultipleSelection = false
    picker.delegate = self; picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  private func presentCameraPicker(maxBytes: Int64, result: @escaping FlutterResult) {
    guard UIImagePickerController.isSourceTypeAvailable(.camera), let presenter = topViewController() else {
      result(FlutterError(code: "UNAVAILABLE", message: "Camera unavailable on this device", details: nil)); return
    }
    let status = AVCaptureDevice.authorizationStatus(for: .video)
    if status == .denied || status == .restricted {
      result(FlutterError(code: "PERMISSION_DENIED", message: "Camera permission denied", details: nil)); return
    }
    settlePending(nil); pendingResult = result; pendingMaxBytes = maxBytes
    let picker = UIImagePickerController()
    picker.sourceType = .camera; picker.mediaTypes = [UTType.image.identifier]
    picker.delegate = self; picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  private func handleReadClipboardImage(maxBytes: Int64, result: @escaping FlutterResult) {
    guard let image = UIPasteboard.general.image else { result(nil); return }
    ioQueue.async {
      guard let data = image.pngData() ?? image.jpegData(compressionQuality: 0.88) else {
        DispatchQueue.main.async { result(nil) }; return
      }
      let isPng = data.prefix(4) == Data([0x89, 0x50, 0x4E, 0x47])
      let name = "clipboard_\(UUID().uuidString).\(isPng ? "png" : "jpg")"
      let outcome = MediaStagingStore.writeStagedData(data, fileName: name, mimeType: isPng ? "image/png" : "image/jpeg", maxBytes: maxBytes)
      DispatchQueue.main.async { Self.deliver(outcome: outcome, to: result) }
    }
  }

  private func handleOpenWithSystemApp(path: String?, result: @escaping FlutterResult) {
    guard let raw = path?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
      result(FlutterError(code: "INVALID_ARGUMENT", message: "File path is required", details: nil)); return
    }
    guard let url = MediaStagingStore.resolveAllowedActionFileURL(path: raw) else {
      result(FlutterError(code: "PERMISSION_DENIED", message: "File path is outside allowed media directories", details: nil)); return
    }
    guard let presenter = topViewController() else {
      result(NSNumber(value: false)); return
    }
    let controller = UIDocumentInteractionController(url: url)
    controller.delegate = self; activeDocInteraction = controller
    let opened = controller.presentPreview(animated: true)
      || controller.presentOpenInMenu(from: presenter.view.bounds, in: presenter.view, animated: true)
    result(NSNumber(value: opened))
  }

  private func handleSaveAsFile(args: [String: Any], result: @escaping FlutterResult) {
    guard let rawPath = (args["sourcePath"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
          !rawPath.isEmpty else {
      result(FlutterError(code: "INVALID_ARGUMENT", message: "Source file path is required", details: nil)); return
    }
    guard let srcURL = MediaStagingStore.resolveAllowedActionFileURL(path: rawPath) else {
      result(FlutterError(code: "PERMISSION_DENIED", message: "Source file is outside allowed media directories", details: nil)); return
    }
    guard let presenter = topViewController() else {
      result(FlutterError(code: "UNAVAILABLE", message: "No active view controller", details: nil)); return
    }
    let suggested = MediaStagingStore.sanitizeFileName(args["suggestedFileName"] as? String ?? srcURL.lastPathComponent)
    let exportURL = MediaStagingStore.ensureStagingDir().appendingPathComponent("export_\(UUID().uuidString)_\(suggested)")
    do { try FileManager.default.copyItem(at: srcURL, to: exportURL) } catch {
      result(FlutterError(code: "IO_ERROR", message: "Unable to prepare export file", details: nil)); return
    }
    settlePending(nil); pendingResult = result; pendingExportTempURL = exportURL
    let picker = UIDocumentPickerViewController(forExporting: [exportURL], asCopy: true)
    picker.delegate = self; picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  private func handleShareFile(path: String?, result: @escaping FlutterResult) {
    guard let raw = path?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
      result(FlutterError(code: "INVALID_ARGUMENT", message: "File path is required", details: nil)); return
    }
    guard let url = MediaStagingStore.resolveAllowedActionFileURL(path: raw) else {
      result(FlutterError(code: "PERMISSION_DENIED", message: "File path is outside allowed media directories", details: nil)); return
    }
    guard let presenter = topViewController() else {
      result(NSNumber(value: false)); return
    }
    let activity = UIActivityViewController(activityItems: [url], applicationActivities: nil)
    if let popover = activity.popoverPresentationController {
      popover.sourceView = presenter.view
      popover.sourceRect = CGRect(x: presenter.view.bounds.midX, y: presenter.view.bounds.midY, width: 1, height: 1)
    }
    presenter.present(activity, animated: true)
    result(NSNumber(value: true))
  }

  private func settlePending(_ value: Any?) {
    if let temp = pendingExportTempURL { try? FileManager.default.removeItem(at: temp); pendingExportTempURL = nil }
    let cb = pendingResult; pendingResult = nil; cb?(value)
  }

  private func settleOutcome(_ outcome: MediaStagingStore.StageOutcome) {
    switch outcome {
    case .success(let payload): settlePending(payload)
    case .tooLarge: settlePending(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "File exceeds maxBytes limit", details: nil))
    case .failed(let code, let msg): settlePending(FlutterError(code: code, message: msg, details: nil))
    }
  }

  private static func deliver(outcome: MediaStagingStore.StageOutcome, to result: FlutterResult) {
    switch outcome {
    case .success(let payload): result(payload)
    case .tooLarge: result(FlutterError(code: "PAYLOAD_TOO_LARGE", message: "File exceeds maxBytes limit", details: nil))
    case .failed(let code, let msg): result(FlutterError(code: code, message: msg, details: nil))
    }
  }

  private func topViewController() -> UIViewController? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    var current = scenes.flatMap { $0.windows }.first(where: { $0.isKeyWindow })?.rootViewController
    while let presented = current?.presentedViewController { current = presented }
    return current
  }
}

extension MediaPickerPlugin: PHPickerViewControllerDelegate, UIDocumentPickerDelegate,
  UIImagePickerControllerDelegate, UINavigationControllerDelegate,
  UIDocumentInteractionControllerDelegate, UIAdaptivePresentationControllerDelegate {

  func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
    picker.dismiss(animated: true)
    guard let provider = results.first?.itemProvider else { settlePending(nil); return }
    let typeId = provider.registeredTypeIdentifiers.first ?? UTType.image.identifier
    let limit = pendingMaxBytes
    provider.loadFileRepresentation(forTypeIdentifier: typeId) { [weak self] url, error in
      guard let self else { return }
      guard let url, error == nil else {
        DispatchQueue.main.async { self.settlePending(FlutterError(code: "IO_ERROR", message: "Unable to load selected item", details: nil)) }
        return
      }
      let outcome = MediaStagingStore.stageFile(from: url, suggestedName: provider.suggestedName ?? url.lastPathComponent, maxBytes: limit)
      DispatchQueue.main.async { self.settleOutcome(outcome) }
    }
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    if pendingExportTempURL != nil { settlePending(urls.first?.path); return }
    guard let url = urls.first else { settlePending(nil); return }
    let limit = pendingMaxBytes
    ioQueue.async { [weak self] in
      let scoped = url.startAccessingSecurityScopedResource()
      defer { if scoped { url.stopAccessingSecurityScopedResource() } }
      let outcome = MediaStagingStore.stageFile(from: url, suggestedName: url.lastPathComponent, maxBytes: limit)
      DispatchQueue.main.async { self?.settleOutcome(outcome) }
    }
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { settlePending(nil) }

  func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
    picker.dismiss(animated: true)
    guard let image = info[.originalImage] as? UIImage else { settlePending(nil); return }
    let limit = pendingMaxBytes
    ioQueue.async { [weak self] in
      guard let data = image.jpegData(compressionQuality: 0.88) else {
        DispatchQueue.main.async { self?.settlePending(FlutterError(code: "IO_ERROR", message: "Failed encoding photo", details: nil)) }
        return
      }
      let outcome = MediaStagingStore.writeStagedData(data, fileName: "capture_\(UUID().uuidString).jpg", mimeType: "image/jpeg", maxBytes: limit)
      DispatchQueue.main.async { self?.settleOutcome(outcome) }
    }
  }

  func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { picker.dismiss(animated: true); settlePending(nil) }
  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) { settlePending(nil) }
  func documentInteractionControllerViewControllerForPreview(_ controller: UIDocumentInteractionController) -> UIViewController {
    topViewController() ?? UIViewController()
  }
}

private extension Int64 {
  var nonZeroPositive: Int64? { self > 0 ? self : nil }
}
