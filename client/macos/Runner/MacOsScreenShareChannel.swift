import Cocoa
import FlutterMacOS
import Foundation

/// Native macOS `MethodChannel('chat.videocall/screen_share')` and
/// `EventChannel('chat.videocall/screen_share_events')` enforcing CGPreflightScreenCaptureAccess().
final class MacOsScreenShareChannel: NSObject {
  private static let settingsUri = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"

  private let texturePool: MacOsGpuTexturePool
  private let captureEngine = MacOsScreenCaptureEngine()
  private let methodChannel: FlutterMethodChannel
  private let eventChannel: FlutterEventChannel
  private var eventSink: FlutterEventSink?
  private var pendingEvents: [[String: Any]] = []

  private var activeTextureId: Int64?
  private var activeSourceId: String?

  init(messenger: FlutterBinaryMessenger, texturePool: MacOsGpuTexturePool) {
    self.texturePool = texturePool
    self.methodChannel = FlutterMethodChannel(
      name: "chat.videocall/screen_share",
      binaryMessenger: messenger
    )
    self.eventChannel = FlutterEventChannel(
      name: "chat.videocall/screen_share_events",
      binaryMessenger: messenger
    )
    super.init()
    methodChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleMethodCall(call, result: result)
    }
    eventChannel.setStreamHandler(self)
  }

  deinit {
    stopActiveCapture(reason: "user_stopped", emitEvent: false)
    methodChannel.setMethodCallHandler(nil)
    eventChannel.setStreamHandler(nil)
  }

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]

    switch call.method {
    case "preflightPermission", "checkMacosScreenCaptureAccess":
      let granted = MacOsScreenCaptureEngine.preflightAccess()
      var payload: [String: Any] = [
        "granted": granted,
        "requiresRestart": !granted,
        "canOpenSettings": true,
        "platform": "macos",
      ]
      if !granted { payload["errorCode"] = "MACOS_TCC_DENIED" }
      result(payload)

    case "requestPermission":
      let granted = MacOsScreenCaptureEngine.requestAccess()
      var payload: [String: Any] = [
        "granted": granted,
        "requiresRestart": !granted,
        "canOpenSettings": true,
        "platform": "macos",
      ]
      if !granted { payload["errorCode"] = "MACOS_TCC_DENIED" }
      result(payload)

    case "openSystemSettings", "openMacosScreenCaptureSettings":
      let opened = openScreenCaptureSettings()
      result(["opened": opened, "requiresRestart": true])

    case "restartApp":
      relaunchBundleCleanly(result: result)

    case "listSources":
      guard MacOsScreenCaptureEngine.preflightAccess() else {
        result(FlutterError(
          code: "MACOS_TCC_DENIED",
          message: "Screen Recording permission is required before listing sources.",
          details: ["requiresRestart": true]
        ))
        return
      }
      let sources = MacOsScreenCaptureEngine.listSources().map { $0.toChannelMap() }
      result(sources)

    case "startScreenShare":
      handleStartScreenShare(args: args, result: result)

    case "stopScreenShare":
      let hadActive = activeTextureId != nil || activeSourceId != nil
      stopActiveCapture(reason: "user_stopped", emitEvent: hadActive)
      result(NSNumber(value: true))

    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func handleStartScreenShare(args: [String: Any], result: @escaping FlutterResult) {
    guard MacOsScreenCaptureEngine.preflightAccess() else {
      result(FlutterError(
        code: "MACOS_TCC_DENIED",
        message: "Screen Recording permission is required before starting screen share.",
        details: ["requiresRestart": true]
      ))
      return
    }

    let sources = MacOsScreenCaptureEngine.listSources()
    let requestedId = (args["sourceId"] as? String) ?? (args["id"] as? String) ?? ""
    guard let chosen = sources.first(where: { !requestedId.isEmpty && $0.id == requestedId })
      ?? sources.first(where: { $0.isPrimary })
      ?? sources.first else {
      result(FlutterError(code: "SOURCE_UNAVAILABLE", message: "No display or window source available", details: nil))
      return
    }

    stopActiveCapture(reason: "user_stopped", emitEvent: false)

    let rawFps = (args["targetFps"] as? NSNumber)?.intValue
      ?? (args["maxFps"] as? NSNumber)?.intValue
      ?? 12
    let targetFps = min(15, max(5, rawFps))
    let rawBitrate = (args["targetBitrateKbps"] as? NSNumber)?.intValue
      ?? (args["maxBitrateKbps"] as? NSNumber)?.intValue
      ?? 450
    let bitrateKbps = min(800, max(200, rawBitrate))
    let reqW = (args["width"] as? NSNumber)?.int64Value ?? Int64(chosen.width)
    let reqH = (args["height"] as? NSNumber)?.int64Value ?? Int64(chosen.height)
    let (texW, texH) = MacOsGpuTexturePool.clampAspectPreserving(width: reqW, height: reqH)

    guard let textureId = texturePool.allocate(width: Int64(texW), height: Int64(texH)) else {
      result(FlutterError(code: "TEXTURE_POOL_EXHAUSTED", message: "Unable to allocate GPU texture", details: nil))
      return
    }

    activeTextureId = textureId
    activeSourceId = chosen.id

    captureEngine.start(
      source: chosen,
      targetFps: targetFps,
      width: texW,
      height: texH,
      onFrame: { [weak self] pixelBuffer in
        self?.texturePool.updateFrame(textureId: textureId, pixelBuffer: pixelBuffer)
      },
      onClosed: { [weak self] reason in
        self?.stopActiveCapture(reason: reason, emitEvent: true)
      }
    )

    emitEvent([
      "type": "screen_share_started",
      "sourceId": chosen.id,
      "title": chosen.title,
      "textureId": textureId,
      "width": texW,
      "height": texH,
      "dpiScalePercent": chosen.dpiScalePercent,
    ])

    result([
      "textureId": textureId,
      "sourceId": chosen.id,
      "title": chosen.title,
      "width": texW,
      "height": texH,
      "dpiScalePercent": chosen.dpiScalePercent,
      "fps": targetFps,
      "bitrateKbps": bitrateKbps,
      "contentHint": "detail",
      "canceled": false,
    ])
  }

  private func stopActiveCapture(reason: String, emitEvent shouldEmit: Bool) {
    captureEngine.stop()
    let releasedTid = activeTextureId
    let releasedSource = activeSourceId
    if let tid = activeTextureId {
      _ = texturePool.release(textureId: tid)
    }
    activeTextureId = nil
    activeSourceId = nil

    if shouldEmit {
      var payload: [String: Any] = ["type": "screen_share_stopped", "reason": reason]
      if let sid = releasedSource { payload["sourceId"] = sid }
      if let tid = releasedTid { payload["textureId"] = tid }
      emitEvent(payload)
    }
  }

  private func openScreenCaptureSettings() -> Bool {
    guard let url = URL(string: Self.settingsUri) else { return false }
    return NSWorkspace.shared.open(url)
  }

  private func relaunchBundleCleanly(result: @escaping FlutterResult) {
    let bundleURL = Bundle.main.bundleURL
    if bundleURL.pathExtension == "app" {
      let config = NSWorkspace.OpenConfiguration()
      config.createsNewApplicationInstance = true
      config.activates = true
      NSWorkspace.shared.openApplication(at: bundleURL, configuration: config) { _, error in
        DispatchQueue.main.async {
          if error != nil {
            result(NSNumber(value: Self.relaunchViaOpenProcess(bundlePath: bundleURL.path)))
          } else {
            result(NSNumber(value: true))
          }
          DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
            NSApp.terminate(nil)
          }
        }
      }
      return
    }
    let launched = Self.relaunchViaOpenProcess(bundlePath: bundleURL.path)
    result(NSNumber(value: launched))
    if launched {
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
        NSApp.terminate(nil)
      }
    }
  }

  private static func relaunchViaOpenProcess(bundlePath: String) -> Bool {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/open")
    process.arguments = ["-n", bundlePath]
    do {
      try process.run()
      return true
    } catch {
      return false
    }
  }

  private func emitEvent(_ payload: [String: Any]) {
    DispatchQueue.main.async { [weak self] in
      guard let self else { return }
      if let sink = self.eventSink {
        sink(payload)
      } else {
        if self.pendingEvents.count >= 16 { self.pendingEvents.removeFirst() }
        self.pendingEvents.append(payload)
      }
    }
  }
}

extension MacOsScreenShareChannel: FlutterStreamHandler {
  func onListen(withArguments arguments: Any?, eventSink events: @escaping FlutterEventSink) -> FlutterError? {
    eventSink = events
    pendingEvents.forEach { events($0) }
    pendingEvents.removeAll()
    return nil
  }

  func onCancel(withArguments arguments: Any?) -> FlutterError? {
    eventSink = nil
    return nil
  }
}
