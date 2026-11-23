import AVFoundation
import CallKit
import Flutter
import Foundation
import os.log

/// Manages AVAudioSession routing, the 10-second network-lost CallKit cleanup watchdog,
/// private App Support storage lookup, and 0-copy WebRTC pixel-buffer textures on iOS.
final class CallKitAudioController: NSObject {
  static let connectTimeoutSeconds: TimeInterval = 10.0

  private let logger = OSLog(subsystem: "com.chatvideocall.client", category: "CallKitAudio")
  private let queue = DispatchQueue(label: "com.chatvideocall.client.callkit.audio")
  private var connectTimers: [String: DispatchWorkItem] = [:]
  private var connectedCallIds: Set<String> = []
  private var textures: [Int64: IosWebRtcPixelTexture] = [:]
  private var textureRegistry: FlutterTextureRegistry?

  func attachMediaChannel(registrar: FlutterPluginRegistrar) {
    textureRegistry = registrar.textures()

    let storageChannel = FlutterMethodChannel(
      name: "chat.videocall/platform_storage",
      binaryMessenger: registrar.messenger()
    )
    storageChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleStorageMethod(call, result: result)
    }

    let mediaChannel = FlutterMethodChannel(
      name: "chat.videocall/webrtc_media",
      binaryMessenger: registrar.messenger()
    )
    mediaChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleMediaMethod(call, result: result)
    }
  }

  /// Configures AVAudioSession for a VoIP audio or video call before CallKit activates audio.
  func configureAudioSession(hasVideo: Bool) {
    let session = AVAudioSession.sharedInstance()
    let mode: AVAudioSession.Mode = hasVideo ? .videoChat : .voiceChat
    let options: AVAudioSession.CategoryOptions = [
      .allowBluetooth,
      .allowBluetoothA2DP,
    ]
    do {
      try session.setCategory(.playAndRecord, mode: mode, options: options)
      try session.setPreferredIOBufferDuration(0.02)
      try session.setPreferredSampleRate(48_000)
    } catch {
      os_log("AVAudioSession configure failed", log: logger, type: .error)
    }
  }

  func setAudioRoute(_ route: String) -> Bool {
    let session = AVAudioSession.sharedInstance()
    do {
      switch route.lowercased() {
      case "speaker":
        try session.overrideOutputAudioPort(.speaker)
      case "earpiece", "default", "bluetooth":
        try session.overrideOutputAudioPort(.none)
      default:
        return false
      }
      return true
    } catch {
      os_log("AVAudioSession route override failed", log: logger, type: .error)
      return false
    }
  }

  func deactivateAudioSession() {
    let session = AVAudioSession.sharedInstance()
    do {
      try session.overrideOutputAudioPort(.none)
      try session.setActive(false, options: [.notifyOthersOnDeactivation])
    } catch {
      os_log("AVAudioSession deactivate failed", log: logger, type: .debug)
    }
  }

  /// Starts the strict 10-second network-lost cleanup watchdog when a CallKit call is answered.
  /// If Flutter/WebRTC does not invoke markCallConnected within 10.0s, the call is ended cleanly.
  func startConnectWatchdog(
    callId: String,
    callUUID: UUID,
    onTimeout: @escaping (_ callId: String, _ callUUID: UUID) -> Void
  ) {
    queue.async { [weak self] in
      guard let self else { return }
      self.connectTimers[callId]?.cancel()
      self.connectedCallIds.remove(callId)

      let workItem = DispatchWorkItem { [weak self] in
        guard let self else { return }
        if self.connectedCallIds.contains(callId) {
          return
        }
        self.connectTimers.removeValue(forKey: callId)
        os_log("CallKit 10s network-lost timeout triggered", log: self.logger, type: .default)
        self.deactivateAudioSession()
        DispatchQueue.main.async {
          onTimeout(callId, callUUID)
        }
      }

      self.connectTimers[callId] = workItem
      self.queue.asyncAfter(
        deadline: .now() + CallKitAudioController.connectTimeoutSeconds,
        execute: workItem
      )
    }
  }

  func markCallConnected(callId: String) {
    queue.async { [weak self] in
      guard let self else { return }
      self.connectedCallIds.insert(callId)
      self.connectTimers[callId]?.cancel()
      self.connectTimers.removeValue(forKey: callId)
    }
  }

  func cancelWatchdog(callId: String) {
    queue.async { [weak self] in
      guard let self else { return }
      self.connectTimers[callId]?.cancel()
      self.connectTimers.removeValue(forKey: callId)
      self.connectedCallIds.remove(callId)
    }
  }

  func isCallConnected(callId: String) -> Bool {
    return queue.sync {
      connectedCallIds.contains(callId)
    }
  }

  private func handleStorageMethod(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    guard call.method == "getAppFilesDir" else {
      result(FlutterMethodNotImplemented)
      return
    }
    // Strictly private Main App sandbox (never shared App Group container).
    let fileManager = FileManager.default
    let baseURL = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
      ?? fileManager.urls(for: .documentDirectory, in: .userDomainMask).first
    guard let baseURL else {
      result(FlutterError(code: "STORAGE_UNAVAILABLE", message: "Private container unavailable", details: nil))
      return
    }
    var appDir = baseURL.appendingPathComponent("chat_videocall", isDirectory: true)
    do {
      try fileManager.createDirectory(at: appDir, withIntermediateDirectories: true)
      var resourceValues = URLResourceValues()
      resourceValues.isExcludedFromBackup = true
      try? appDir.setResourceValues(resourceValues)
      result(appDir.path)
    } catch {
      result(FlutterError(code: "STORAGE_CREATE_FAILED", message: "Failed to prepare private dir", details: nil))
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
      let texture = IosWebRtcPixelTexture(width: width, height: height)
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
}

/// Lightweight 0-copy CVPixelBuffer-backed FlutterTexture holder for WebRTC video frames.
final class IosWebRtcPixelTexture: NSObject, FlutterTexture {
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
