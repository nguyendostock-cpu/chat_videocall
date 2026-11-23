import Cocoa
import CoreGraphics
import FlutterMacOS
import Foundation
import UserNotifications

/// macOS native bridge wiring UNUserNotificationCenter (Accept/Decline actions),
/// private Application Support storage lookup, and 0-copy WebRTC pixel-buffer textures.
final class DesktopCallBridge: NSObject {
  private static let incomingCallCategoryId = "CHAT_VIDEOCALL_INCOMING_CALL"
  private static let acceptActionId = "ACCEPT_CALL"
  private static let declineActionId = "DECLINE_CALL"

  private weak var window: NSWindow?
  private weak var textureRegistry: FlutterTextureRegistry?
  private var textures: [Int64: MacOsWebRtcPixelTexture] = [:]
  private var eventSink: FlutterEventSink?
  private var attentionRequestId: Int?

  init(controller: FlutterViewController, window: NSWindow) {
    self.window = window
    self.textureRegistry = controller.engine.textureRegistry
    super.init()
    configureNotificationCategories()
    attachChannels(messenger: controller.engine.binaryMessenger)
  }

  private func configureNotificationCategories() {
    let center = UNUserNotificationCenter.current()
    center.delegate = self

    let acceptAction = UNNotificationAction(
      identifier: DesktopCallBridge.acceptActionId,
      title: "Accept",
      options: [.foreground]
    )
    let declineAction = UNNotificationAction(
      identifier: DesktopCallBridge.declineActionId,
      title: "Decline",
      options: [.destructive]
    )
    let callCategory = UNNotificationCategory(
      identifier: DesktopCallBridge.incomingCallCategoryId,
      actions: [acceptAction, declineAction],
      intentIdentifiers: [],
      options: [.customDismissAction]
    )
    center.setNotificationCategories([callCategory])
  }

  private func attachChannels(messenger: FlutterBinaryMessenger) {
    let notifyChannel = FlutterMethodChannel(
      name: "chat.videocall/desktop_notify",
      binaryMessenger: messenger
    )
    notifyChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleNotifyMethod(call, result: result)
    }

    let eventChannel = FlutterEventChannel(
      name: "chat.videocall/desktop_notify_events",
      binaryMessenger: messenger
    )
    eventChannel.setStreamHandler(self)

    let storageChannel = FlutterMethodChannel(
      name: "chat.videocall/platform_storage",
      binaryMessenger: messenger
    )
    storageChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleStorageMethod(call, result: result)
    }

    let mediaChannel = FlutterMethodChannel(
      name: "chat.videocall/webrtc_media",
      binaryMessenger: messenger
    )
    mediaChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleMediaMethod(call, result: result)
    }
  }

  private func handleNotifyMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]

    switch call.method {
    case "requestNotificationPermission":
      UNUserNotificationCenter.current().requestAuthorization(
        options: [.alert, .sound, .badge]
      ) { granted, _ in
        DispatchQueue.main.async {
          result(NSNumber(value: granted))
        }
      }

    case "showIncomingCallNotification":
      let callId = (args["callId"] as? String) ?? UUID().uuidString
      let conversationId = (args["conversationId"] as? String) ?? ""
      let callerName = (args["callerName"] as? String) ?? "Incoming Call"
      let hasVideo = (args["hasVideo"] as? Bool) ?? false
      let title = (args["title"] as? String) ?? callerName
      let body = (args["body"] as? String)
        ?? (hasVideo ? "Incoming video call" : "Incoming voice call")
      postIncomingCallNotification(
        callId: callId,
        conversationId: conversationId,
        title: title,
        body: body,
        result: result
      )

    case "showMessageNotification":
      let notificationId = (args["notificationId"] as? String) ?? UUID().uuidString
      let conversationId = (args["conversationId"] as? String) ?? ""
      let title = (args["title"] as? String) ?? "New Message"
      let body = (args["body"] as? String) ?? ""
      postMessageNotification(
        notificationId: notificationId,
        conversationId: conversationId,
        title: title,
        body: body,
        result: result
      )

    case "dismissNotification":
      let identifier = (args["callId"] as? String) ?? (args["notificationId"] as? String) ?? ""
      if !identifier.isEmpty {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [identifier])
        UNUserNotificationCenter.current().removePendingNotificationRequests(withIdentifiers: [identifier])
      }
      clearAttention()
      result(NSNumber(value: true))

    case "requestAttention":
      let urgent = (args["urgent"] as? Bool) ?? true
      requestAttention(critical: urgent)
      result(NSNumber(value: true))

    case "clearAttention":
      clearAttention()
      result(NSNumber(value: true))

    case "activateWindow":
      activateMainWindow()
      result(NSNumber(value: true))

    case "checkScreenCaptureAccess":
      result(NSNumber(value: CGPreflightScreenCaptureAccess()))

    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func postIncomingCallNotification(
    callId: String,
    conversationId: String,
    title: String,
    body: String,
    result: @escaping FlutterResult
  ) {
    let content = UNMutableNotificationContent()
    content.title = title
    content.body = body
    content.sound = .default
    content.categoryIdentifier = DesktopCallBridge.incomingCallCategoryId
    content.interruptionLevel = .timeSensitive
    content.userInfo = [
      "kind": "call",
      "callId": callId,
      "conversationId": conversationId,
    ]

    let request = UNNotificationRequest(identifier: callId, content: content, trigger: nil)
    UNUserNotificationCenter.current().add(request) { [weak self] error in
      DispatchQueue.main.async {
        if error != nil {
          self?.requestAttention(critical: true)
          NSSound.beep()
          result(NSNumber(value: false))
          return
        }
        self?.requestAttention(critical: true)
        result(NSNumber(value: true))
      }
    }
  }

  private func postMessageNotification(
    notificationId: String,
    conversationId: String,
    title: String,
    body: String,
    result: @escaping FlutterResult
  ) {
    let content = UNMutableNotificationContent()
    content.title = title
    content.body = body
    content.sound = .default
    content.userInfo = [
      "kind": "message",
      "notificationId": notificationId,
      "conversationId": conversationId,
    ]

    let request = UNNotificationRequest(identifier: notificationId, content: content, trigger: nil)
    UNUserNotificationCenter.current().add(request) { error in
      DispatchQueue.main.async {
        result(NSNumber(value: error == nil))
      }
    }
  }

  private func requestAttention(critical: Bool) {
    let type: NSApplication.RequestUserAttentionType = critical ? .criticalRequest : .informationalRequest
    attentionRequestId = NSApp.requestUserAttention(type)
  }

  private func clearAttention() {
    if let requestId = attentionRequestId {
      NSApp.cancelUserAttentionRequest(requestId)
      attentionRequestId = nil
    }
  }

  private func activateMainWindow() {
    clearAttention()
    NSApp.activate(ignoringOtherApps: true)
    window?.deminiaturize(nil)
    window?.makeKeyAndOrderFront(nil)
  }

  private func handleStorageMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    guard call.method == "getAppFilesDir" else {
      result(FlutterMethodNotImplemented)
      return
    }
    let fileManager = FileManager.default
    guard let baseURL = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first else {
      result(FlutterError(code: "STORAGE_UNAVAILABLE", message: "Application Support unavailable", details: nil))
      return
    }
    let appDir = baseURL.appendingPathComponent("chat_videocall", isDirectory: true)
    do {
      try fileManager.createDirectory(at: appDir, withIntermediateDirectories: true)
      result(appDir.path)
    } catch {
      result(FlutterError(code: "STORAGE_CREATE_FAILED", message: "Failed to create storage dir", details: nil))
    }
  }

  private func handleMediaMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    guard let registry = textureRegistry else {
      result(FlutterError(code: "TEXTURE_UNAVAILABLE", message: "Texture registry missing", details: nil))
      return
    }
    switch call.method {
    case "createRendererTexture":
      let args = call.arguments as? [String: Any]
      let width = max(1, (args?["width"] as? Int) ?? 640)
      let height = max(1, (args?["height"] as? Int) ?? 360)
      let texture = MacOsWebRtcPixelTexture(width: width, height: height)
      let textureId = registry.register(texture)
      textures[textureId] = texture
      result(NSNumber(value: textureId))

    case "disposeRendererTexture":
      guard let args = call.arguments as? [String: Any],
            let rawId = args["textureId"] as? NSNumber else {
        result(NSNumber(value: false))
        return
      }
      let textureId = rawId.int64Value
      textures.removeValue(forKey: textureId)
      registry.unregisterTexture(textureId)
      result(NSNumber(value: true))

    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func emitEvent(_ payload: [String: Any]) {
    DispatchQueue.main.async { [weak self] in
      self?.eventSink?(payload)
    }
  }
}

extension DesktopCallBridge: UNUserNotificationCenterDelegate {
  func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    willPresent notification: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    completionHandler([.banner, .sound])
  }

  func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    let userInfo = response.notification.request.content.userInfo
    let kind = (userInfo["kind"] as? String) ?? "message"
    let callId = (userInfo["callId"] as? String) ?? response.notification.request.identifier
    let conversationId = (userInfo["conversationId"] as? String) ?? ""

    switch response.actionIdentifier {
    case DesktopCallBridge.acceptActionId:
      activateMainWindow()
      emitEvent(["type": "call_accepted", "callId": callId, "conversationId": conversationId])
    case DesktopCallBridge.declineActionId, UNNotificationDismissActionIdentifier:
      clearAttention()
      if kind == "call" {
        emitEvent(["type": "call_declined", "callId": callId, "conversationId": conversationId])
      } else {
        emitEvent(["type": "notification_closed", "notificationId": callId])
      }
    default:
      activateMainWindow()
      if kind == "call" {
        emitEvent(["type": "notification_clicked", "callId": callId, "conversationId": conversationId])
      } else {
        emitEvent([
          "type": "notification_clicked",
          "notificationId": callId,
          "conversationId": conversationId,
        ])
      }
    }
    completionHandler()
  }
}

extension DesktopCallBridge: FlutterStreamHandler {
  func onListen(withArguments arguments: Any?, eventSink events: @escaping FlutterEventSink) -> FlutterError? {
    eventSink = events
    return nil
  }

  func onCancel(withArguments arguments: Any?) -> FlutterError? {
    eventSink = nil
    return nil
  }
}

final class MacOsWebRtcPixelTexture: NSObject, FlutterTexture {
  private let lock = NSLock()
  private var pixelBuffer: CVPixelBuffer?

  init(width: Int, height: Int) {
    super.init()
    let attrs: [String: Any] = [
      kCVPixelBufferCGImageCompatibilityKey as String: true,
      kCVPixelBufferCGBitmapContextCompatibilityKey as String: true,
      kCVPixelBufferIOSurfacePropertiesKey as String: [:],
    ]
    var buffer: CVPixelBuffer?
    CVPixelBufferCreate(
      kCFAllocatorDefault,
      width,
      height,
      kCVPixelFormatType_32BGRA,
      attrs as CFDictionary,
      &buffer
    )
    self.pixelBuffer = buffer
  }

  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.lock()
    defer { lock.unlock() }
    guard let buffer = pixelBuffer else { return nil }
    return Unmanaged.passRetained(buffer)
  }
}
