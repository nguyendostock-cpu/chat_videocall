import CoreMedia
import CoreVideo
import Flutter
import Foundation
import ReplayKit
import UIKit

/// Native iOS `MethodChannel('chat.videocall/screen_share')` and
/// `EventChannel('chat.videocall/screen_share_events')` bridge using ReplayKit
/// (RPScreenRecorder + RPSystemBroadcastPickerView) and CVPixelBuffer GPU texture pool (1..=4096).
/// Strictly zero SQLite WAL access anywhere (BLK-02).
final class IosScreenShareChannel: NSObject {
  private static let iosSourceId = "ios:screen"

  private let texturePool: IosGpuTexturePool
  private let methodChannel: FlutterMethodChannel
  private let eventChannel: FlutterEventChannel
  private var eventSink: FlutterEventSink?
  private var pendingEvents: [[String: Any]] = []

  private var activeTextureId: Int64?
  private var isCapturing = false
  private var captureObserver: NSObjectProtocol?
  private weak var broadcastPicker: RPSystemBroadcastPickerView?

  init(registrar: FlutterPluginRegistrar, texturePool: IosGpuTexturePool) {
    self.texturePool = texturePool
    self.methodChannel = FlutterMethodChannel(
      name: "chat.videocall/screen_share",
      binaryMessenger: registrar.messenger()
    )
    self.eventChannel = FlutterEventChannel(
      name: "chat.videocall/screen_share_events",
      binaryMessenger: registrar.messenger()
    )
    super.init()
    methodChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleMethodCall(call, result: result)
    }
    eventChannel.setStreamHandler(self)
    RPScreenRecorder.shared().delegate = self
    captureObserver = NotificationCenter.default.addObserver(
      forName: UIScreen.capturedDidChangeNotification,
      object: nil,
      queue: .main
    ) { [weak self] _ in
      self?.handleScreenCapturedDidChange()
    }
  }

  deinit {
    if let observer = captureObserver {
      NotificationCenter.default.removeObserver(observer)
    }
    stopActiveCapture(reason: "user_stopped", emitEvent: false)
    methodChannel.setMethodCallHandler(nil)
    eventChannel.setStreamHandler(nil)
  }

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]

    switch call.method {
    case "preflightPermission", "checkMacosScreenCaptureAccess":
      let available = RPScreenRecorder.shared().isAvailable
      result([
        "granted": available,
        "requiresRestart": false,
        "canOpenSettings": false,
        "platform": "ios",
      ])

    case "requestPermission":
      let available = RPScreenRecorder.shared().isAvailable
      result([
        "granted": available,
        "platform": "ios",
      ])

    case "openSystemSettings", "openMacosScreenCaptureSettings", "restartApp":
      result(NSNumber(value: false))

    case "listSources":
      let bounds = UIScreen.main.nativeBounds
      let scalePct = max(100, Int((UIScreen.main.scale * 100.0).rounded()))
      result([[
        "id": Self.iosSourceId,
        "sourceId": Self.iosSourceId,
        "title": "Device Screen",
        "kind": "display",
        "isWindow": false,
        "isPrimary": true,
        "width": max(1, Int(bounds.width)),
        "height": max(1, Int(bounds.height)),
        "dpiScalePercent": scalePct,
      ]])

    case "startScreenShare":
      handleStartScreenShare(args: args, result: result)

    case "stopScreenShare":
      let hadActive = isCapturing || activeTextureId != nil
      stopActiveCapture(reason: "user_stopped", emitEvent: hadActive)
      result(NSNumber(value: true))

    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func handleStartScreenShare(args: [String: Any], result: @escaping FlutterResult) {
    stopActiveCapture(reason: "user_stopped", emitEvent: false)

    let bounds = UIScreen.main.nativeBounds
    let reqW = (args["width"] as? NSNumber)?.int64Value ?? Int64(max(1, Int(bounds.width)))
    let reqH = (args["height"] as? NSNumber)?.int64Value ?? Int64(max(1, Int(bounds.height)))
    let (texW, texH) = IosGpuTexturePool.clampAspectPreserving(width: reqW, height: reqH)
    let scalePct = max(100, Int((UIScreen.main.scale * 100.0).rounded()))
    let fps = min(15, max(5, (args["targetFps"] as? NSNumber)?.intValue
      ?? (args["maxFps"] as? NSNumber)?.intValue ?? 12))
    let bitrateKbps = min(800, max(200, (args["targetBitrateKbps"] as? NSNumber)?.intValue
      ?? (args["maxBitrateKbps"] as? NSNumber)?.intValue ?? 450))

    guard let textureId = texturePool.allocate(width: Int64(texW), height: Int64(texH)) else {
      result(FlutterError(code: "TEXTURE_POOL_EXHAUSTED", message: "GPU texture pool exhausted", details: nil))
      return
    }
    activeTextureId = textureId

    let useBroadcastPicker = (args["useBroadcastPicker"] as? Bool) ?? false
    if useBroadcastPicker {
      triggerSystemBroadcastPicker(preferredExtension: args["preferredExtension"] as? String)
    }

    let recorder = RPScreenRecorder.shared()
    recorder.isMicrophoneEnabled = false
    if recorder.isAvailable {
      isCapturing = true
      var lastFrameNs: UInt64 = 0
      let minIntervalNs = UInt64(1_000_000_000 / fps)

      recorder.startCapture(handler: { [weak self] sampleBuffer, bufferType, error in
        guard let self, error == nil, bufferType == .video, self.isCapturing else { return }
        let nowNs = DispatchTime.now().uptimeNanoseconds
        if lastFrameNs > 0 && (nowNs - lastFrameNs) < minIntervalNs {
          return
        }
        lastFrameNs = nowNs
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        self.texturePool.updateFrame(textureId: textureId, pixelBuffer: pixelBuffer)
      }, completionHandler: { [weak self] error in
        if error != nil {
          DispatchQueue.main.async {
            self?.stopActiveCapture(reason: "source_closed", emitEvent: true)
          }
        }
      })
    } else {
      isCapturing = true
    }

    emitEvent([
      "type": "screen_share_started",
      "sourceId": Self.iosSourceId,
      "title": "Device Screen",
      "textureId": textureId,
      "width": texW,
      "height": texH,
      "dpiScalePercent": scalePct,
    ])

    result([
      "textureId": textureId,
      "sourceId": Self.iosSourceId,
      "title": "Device Screen",
      "width": texW,
      "height": texH,
      "dpiScalePercent": scalePct,
      "fps": fps,
      "bitrateKbps": bitrateKbps,
      "contentHint": "detail",
      "canceled": false,
    ])
  }

  private func triggerSystemBroadcastPicker(preferredExtension: String?) {
    DispatchQueue.main.async { [weak self] in
      let picker = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
      picker.showsMicrophoneButton = false
      if let ext = preferredExtension, !ext.isEmpty {
        picker.preferredExtension = ext
      }
      self?.broadcastPicker = picker
      for subview in picker.subviews {
        if let button = subview as? UIButton {
          button.sendActions(for: .touchUpInside)
          break
        }
      }
    }
  }

  private func stopActiveCapture(reason: String, emitEvent shouldEmit: Bool) {
    let wasCapturing = isCapturing
    isCapturing = false
    if wasCapturing && RPScreenRecorder.shared().isRecording {
      RPScreenRecorder.shared().stopCapture { _ in }
    }
    let releasedTid = activeTextureId
    if let tid = activeTextureId {
      _ = texturePool.release(textureId: tid)
    }
    activeTextureId = nil

    if shouldEmit {
      var payload: [String: Any] = [
        "type": "screen_share_stopped",
        "reason": reason,
        "sourceId": Self.iosSourceId,
      ]
      if let tid = releasedTid { payload["textureId"] = tid }
      emitEvent(payload)
    }
  }

  private func handleScreenCapturedDidChange() {
    if isCapturing && !UIScreen.main.isCaptured && !RPScreenRecorder.shared().isRecording {
      stopActiveCapture(reason: "source_closed", emitEvent: true)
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

extension IosScreenShareChannel: RPScreenRecorderDelegate {
  func screenRecorder(
    _ screenRecorder: RPScreenRecorder,
    didStopRecordingWith previewViewController: RPPreviewViewController?,
    error: Error?
  ) {
    if isCapturing {
      stopActiveCapture(reason: "source_closed", emitEvent: true)
    }
  }

  func screenRecorderDidChangeAvailability(_ screenRecorder: RPScreenRecorder) {
    if isCapturing && !screenRecorder.isAvailable {
      stopActiveCapture(reason: "source_closed", emitEvent: true)
    }
  }
}

extension IosScreenShareChannel: FlutterStreamHandler {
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
