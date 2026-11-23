import AVFoundation
import CallKit
import Flutter
import Foundation
import PushKit
import os.log

/// Native iOS PushKit + CallKit bridge enforcing Apple's iOS 13+ Unconditional Report-Then-End
/// invariant synchronously inside pushRegistry(_:didReceiveIncomingPushWith:completion:).
/// Zero SQLite WAL access occurs here or in any extension (BLK-02).
final class PushKitCallBridge: NSObject {
  static let stalePushThresholdMs: Int64 = 45_000

  private let logger = OSLog(subsystem: "com.chatvideocall.client", category: "PushKitBridge")
  private let audioController: CallKitAudioController
  private let callController = CXCallController()
  private let provider: CXProvider
  private var voipRegistry: PKPushRegistry?

  private var callIdToUUID: [String: UUID] = [:]
  private var uuidToCallId: [UUID: String] = [:]
  private var uuidHasVideo: [UUID: Bool] = [:]
  private var latestVoipTokenHex: String?
  private var eventSink: FlutterEventSink?
  private var pendingEvents: [[String: Any]] = []

  init(audioController: CallKitAudioController) {
    self.audioController = audioController
    let config = CXProviderConfiguration(localizedName: "Chat & Video Call")
    config.supportsVideo = true
    config.maximumCallsPerCallGroup = 1
    config.maximumCallGroups = 1
    config.supportedHandleTypes = [.generic]
    config.includesCallsInRecents = false
    self.provider = CXProvider(configuration: config)
    super.init()
    self.provider.setDelegate(self, queue: DispatchQueue.main)
  }

  func registerPushKit() {
    let registry = PKPushRegistry(queue: DispatchQueue.main)
    registry.delegate = self
    registry.desiredPushTypes = [.voIP]
    voipRegistry = registry
  }

  func attachFlutterChannels(registrar: FlutterPluginRegistrar) {
    let methodChannel = FlutterMethodChannel(name: "chat.videocall/callkit", binaryMessenger: registrar.messenger())
    methodChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleMethodCall(call, result: result)
    }
    let eventChannel = FlutterEventChannel(name: "chat.videocall/callkit_events", binaryMessenger: registrar.messenger())
    eventChannel.setStreamHandler(self)
  }

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "getVoipPushToken": result(latestVoipTokenHex)
    case "reportIncomingCall": handleReportIncomingCall(args, result: result)
    case "startOutgoingCall", "reportOutgoingCall": handleStartOutgoingCall(args, result: result)
    case "markCallConnected", "reportCallConnected": handleMarkConnected(args, result: result)
    case "endCall":
      guard let callId = nonEmptyString(args["callId"]) else { result(NSNumber(value: false)); return }
      endCall(callId: callId, reason: mapEndReason(args["reason"] as? String))
      result(NSNumber(value: true))
    case "setMuted": handleSetMuted(args, result: result)
    case "setAudioRoute":
      result(NSNumber(value: audioController.setAudioRoute((args["route"] as? String) ?? "default")))
    default: result(FlutterMethodNotImplemented)
    }
  }

  private func handleReportIncomingCall(_ args: [String: Any], result: @escaping FlutterResult) {
    guard let callId = nonEmptyString(args["callId"]) else {
      result(FlutterError(code: "INVALID_ARGS", message: "callId is required", details: nil))
      return
    }
    reportIncomingCallUnconditionally(
      callId: callId,
      conversationId: (args["conversationId"] as? String) ?? "",
      callerUserId: (args["callerUserId"] as? String) ?? (args["caller_user_id"] as? String) ?? "",
      callerName: (args["callerName"] as? String) ?? "Incoming Call",
      hasVideo: (args["hasVideo"] as? Bool) ?? false,
      createdAtMs: (args["createdAtMs"] as? NSNumber)?.int64Value ?? currentTimeMs(),
      status: (args["status"] as? String) ?? "ringing",
      completion: { result(NSNumber(value: true)) }
    )
  }

  private func handleStartOutgoingCall(_ args: [String: Any], result: @escaping FlutterResult) {
    guard let callId = nonEmptyString(args["callId"]) else {
      result(FlutterError(code: "INVALID_ARGS", message: "callId is required", details: nil))
      return
    }
    startOutgoingCall(callId: callId, calleeName: (args["calleeName"] as? String) ?? "Call", hasVideo: (args["hasVideo"] as? Bool) ?? false, result: result)
  }

  private func handleMarkConnected(_ args: [String: Any], result: @escaping FlutterResult) {
    guard let callId = nonEmptyString(args["callId"]) else { result(NSNumber(value: false)); return }
    audioController.markCallConnected(callId: callId)
    if let uuid = callIdToUUID[callId] { provider.reportOutgoingCall(with: uuid, connectedAt: Date()) }
    result(NSNumber(value: true))
  }

  private func handleSetMuted(_ args: [String: Any], result: @escaping FlutterResult) {
    guard let callId = nonEmptyString(args["callId"]), let uuid = callIdToUUID[callId], let muted = args["muted"] as? Bool else {
      result(NSNumber(value: false)); return
    }
    callController.request(CXTransaction(action: CXSetMutedCallAction(call: uuid, muted: muted))) { err in
      result(NSNumber(value: err == nil))
    }
  }

  /// Unconditional Report-Then-End: ALWAYS calls CXProvider.reportNewIncomingCall synchronously
  /// in the same run-loop turn first. Stale (> 45s), canceled, or answeredElsewhere payloads
  /// immediately end the reported CallKit session inside the completion closure.
  private func reportIncomingCallUnconditionally(
    callId: String, conversationId: String, callerUserId: String = "", callerName: String,
    hasVideo: Bool, createdAtMs: Int64, status: String, completion: @escaping () -> Void
  ) {
    let uuid = callIdToUUID[callId] ?? UUID(uuidString: callId) ?? UUID()
    let update = CXCallUpdate()
    update.remoteHandle = CXHandle(type: .generic, value: callerName)
    update.localizedCallerName = callerName
    update.hasVideo = hasVideo
    update.supportsHolding = false; update.supportsGrouping = false
    update.supportsUngrouping = false; update.supportsDTMF = false

    let isStale = createdAtMs > 0 && (currentTimeMs() - createdAtMs) > PushKitCallBridge.stalePushThresholdMs
    let immediateEndReason = resolveImmediateEndReason(status: status, isStale: isStale, callId: callId)

    provider.reportNewIncomingCall(with: uuid, update: update) { [weak self] error in
      defer { completion() }
      guard let self else { return }
      if error != nil {
        os_log("CXProvider reportNewIncomingCall returned error", log: self.logger, type: .error)
        return
      }
      if let endReason = immediateEndReason {
        self.provider.reportCall(with: uuid, endedAt: Date(), reason: endReason)
        self.cleanupCallMapping(callId: callId, uuid: uuid)
        return
      }
      self.recordCallMapping(callId: callId, uuid: uuid, hasVideo: hasVideo)
      self.emitEvent([
        "type": "incoming_push", "callId": callId, "conversationId": conversationId,
        "callerUserId": callerUserId, "callerName": callerName, "hasVideo": hasVideo, "createdAtMs": createdAtMs,
      ])
    }
  }

  private func startOutgoingCall(callId: String, calleeName: String, hasVideo: Bool, result: @escaping FlutterResult) {
    let uuid = UUID(uuidString: callId) ?? UUID()
    recordCallMapping(callId: callId, uuid: uuid, hasVideo: hasVideo)
    audioController.configureAudioSession(hasVideo: hasVideo)
    let startAction = CXStartCallAction(call: uuid, handle: CXHandle(type: .generic, value: calleeName))
    startAction.isVideo = hasVideo; startAction.contactIdentifier = calleeName

    callController.request(CXTransaction(action: startAction)) { [weak self] error in
      if error != nil {
        self?.cleanupCallMapping(callId: callId, uuid: uuid)
        result(NSNumber(value: false)); return
      }
      self?.provider.reportOutgoingCall(with: uuid, startedConnectingAt: Date())
      result(NSNumber(value: true))
    }
  }

  private func endCall(callId: String, reason: CXCallEndedReason) {
    audioController.cancelWatchdog(callId: callId)
    audioController.deactivateAudioSession()
    guard let uuid = callIdToUUID[callId] else { return }
    provider.reportCall(with: uuid, endedAt: Date(), reason: reason)
    cleanupCallMapping(callId: callId, uuid: uuid)
  }

  private func recordCallMapping(callId: String, uuid: UUID, hasVideo: Bool) {
    callIdToUUID[callId] = uuid; uuidToCallId[uuid] = callId; uuidHasVideo[uuid] = hasVideo
  }

  private func cleanupCallMapping(callId: String, uuid: UUID) {
    callIdToUUID.removeValue(forKey: callId); uuidToCallId.removeValue(forKey: uuid); uuidHasVideo.removeValue(forKey: uuid)
  }

  private func resolveImmediateEndReason(status: String, isStale: Bool, callId: String) -> CXCallEndedReason? {
    if callId.isEmpty { return .failed }
    switch status.lowercased() {
    case "answeredelsewhere", "answered_elsewhere": return .answeredElsewhere
    case "canceled", "cancelled": return .remoteEnded
    case "declinedelsewhere", "declined_elsewhere": return .declinedElsewhere
    default: return isStale ? .unanswered : nil
    }
  }

  private func mapEndReason(_ raw: String?) -> CXCallEndedReason {
    switch (raw ?? "").lowercased() {
    case "failed", "network_lost": return .failed
    case "unanswered", "timeout": return .unanswered
    case "answeredelsewhere", "answered_elsewhere": return .answeredElsewhere
    case "declinedelsewhere", "declined_elsewhere": return .declinedElsewhere
    default: return .remoteEnded
    }
  }

  private func emitEvent(_ payload: [String: Any]) {
    DispatchQueue.main.async { [weak self] in
      guard let self else { return }
      if let sink = self.eventSink { sink(payload); return }
      if self.pendingEvents.count >= 32 { self.pendingEvents.removeFirst() }
      self.pendingEvents.append(payload)
    }
  }

  private func nonEmptyString(_ raw: Any?) -> String? {
    guard let val = raw as? String, !val.isEmpty else { return nil }
    return val
  }

  private func currentTimeMs() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000.0) }
}

extension PushKitCallBridge: PKPushRegistryDelegate {
  func pushRegistry(_ registry: PKPushRegistry, didUpdate pushCredentials: PKPushCredentials, for type: PKPushType) {
    guard type == .voIP else { return }
    let tokenHex = pushCredentials.token.map { String(format: "%02x", $0) }.joined()
    latestVoipTokenHex = tokenHex
    emitEvent(["type": "voip_token_updated", "token": tokenHex])
  }

  func pushRegistry(_ registry: PKPushRegistry, didInvalidatePushTokenFor type: PKPushType) {
    guard type == .voIP else { return }
    latestVoipTokenHex = nil
    emitEvent(["type": "voip_token_updated", "token": ""])
  }

  func pushRegistry(
    _ registry: PKPushRegistry, didReceiveIncomingPushWith payload: PKPushPayload,
    for type: PKPushType, completion: @escaping () -> Void
  ) {
    guard type == .voIP else { completion(); return }
    let dict = payload.dictionaryPayload
    let mediaKind = ((dict["media_kind"] as? String) ?? "audio").lowercased()
    let hasVideo = mediaKind == "video" || ((dict["has_video"] as? Bool) ?? false)
    // MANDATORY iOS 13+ invariant: synchronous CXProvider.reportNewIncomingCall in this run-loop.
    reportIncomingCallUnconditionally(
      callId: (dict["call_id"] as? String) ?? "",
      conversationId: (dict["conversation_id"] as? String) ?? "",
      callerUserId: (dict["caller_user_id"] as? String) ?? (dict["callerUserId"] as? String) ?? "",
      callerName: (dict["caller_display_name"] as? String) ?? (dict["caller_name"] as? String) ?? "Incoming Call",
      hasVideo: hasVideo,
      createdAtMs: (dict["created_at_ms"] as? NSNumber)?.int64Value ?? 0,
      status: (dict["status"] as? String) ?? (dict["event"] as? String) ?? "ringing",
      completion: completion
    )
  }
}

extension PushKitCallBridge: CXProviderDelegate {
  func providerDidReset(_ provider: CXProvider) {
    callIdToUUID.keys.forEach { audioController.cancelWatchdog(callId: $0) }
    callIdToUUID.removeAll(); uuidToCallId.removeAll(); uuidHasVideo.removeAll()
    audioController.deactivateAudioSession()
  }

  func provider(_ provider: CXProvider, perform action: CXAnswerCallAction) {
    let callId = uuidToCallId[action.callUUID] ?? action.callUUID.uuidString
    audioController.configureAudioSession(hasVideo: uuidHasVideo[action.callUUID] ?? false)
    // 10-second network-lost cleanup watchdog: ends CallKit cleanly if WebRTC never connects.
    audioController.startConnectWatchdog(callId: callId, callUUID: action.callUUID) { [weak self] timedOutCallId, uuid in
      guard let self else { return }
      self.provider.reportCall(with: uuid, endedAt: Date(), reason: .failed)
      self.cleanupCallMapping(callId: timedOutCallId, uuid: uuid)
      self.emitEvent(["type": "network_lost_timeout", "callId": timedOutCallId])
    }
    emitEvent(["type": "call_accepted", "callId": callId])
    action.fulfill()
  }

  func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
    let callId = uuidToCallId[action.callUUID] ?? action.callUUID.uuidString
    let wasConnected = audioController.isCallConnected(callId: callId)
    audioController.cancelWatchdog(callId: callId); audioController.deactivateAudioSession()
    cleanupCallMapping(callId: callId, uuid: action.callUUID)
    emitEvent(["type": wasConnected ? "call_ended" : "call_declined", "callId": callId, "reason": wasConnected ? "normal" : "declined"])
    action.fulfill()
  }

  func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
    emitEvent(["type": "call_muted", "callId": uuidToCallId[action.callUUID] ?? action.callUUID.uuidString, "muted": action.isMuted])
    action.fulfill()
  }

  func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) { emitEvent(["type": "audio_session_activated"]) }
  func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) { emitEvent(["type": "audio_session_deactivated"]) }
}

extension PushKitCallBridge: FlutterStreamHandler {
  func onListen(withArguments arguments: Any?, eventSink events: @escaping FlutterEventSink) -> FlutterError? {
    eventSink = events; pendingEvents.forEach { events($0) }; pendingEvents.removeAll(); return nil
  }
  func onCancel(withArguments arguments: Any?) -> FlutterError? { eventSink = nil; return nil }
}
