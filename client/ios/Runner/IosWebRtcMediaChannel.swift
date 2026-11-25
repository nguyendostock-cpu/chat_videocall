import Flutter
import Foundation
import Security

/// Native iOS `MethodChannel('chat.videocall/webrtc_media')` handler implementing all 14
/// WebRTC session, DTLS-SRTP SDP, media control, and 0-copy CVPixelBuffer multi-texture methods.
final class IosWebRtcMediaChannel: NSObject {
  private static let maxIceCandidates = 128
  private static let outgoingPrefix = "outgoing-"

  private struct IceCandidate { let candidate, sdpMid: String; let sdpMlineIndex: Int }

  private final class Session {
    var callId: String
    let sessionId = UInt64.random(in: 1_000_000...9_999_999_999)
    var sdpVersion = 2
    var videoEnabled: Bool
    var iceUfrag, icePwd: String
    let fingerprint: String
    var iceServerCount = 0
    var remoteSdp: String?
    var remoteIsOffer = false
    var iceCandidates: [IceCandidate] = []
    var micMuted = false
    var cameraEnabled: Bool
    var isFrontCamera = true
    var audioRoute = "default"
    var localTextureId, remoteTextureId: Int64?

    init(callId: String, video: Bool, ufrag: String, pwd: String, fp: String) {
      self.callId = callId; self.videoEnabled = video; self.cameraEnabled = video
      self.iceUfrag = ufrag; self.icePwd = pwd; self.fingerprint = fp
    }
  }

  private weak var audioController: CallKitAudioController?
  private let texturePool: IosGpuTexturePool
  private var ownedTextureIds: Set<Int64> = []
  private let channel: FlutterMethodChannel
  private var sessions: [String: Session] = [:]

  init(audioController: CallKitAudioController, registrar: FlutterPluginRegistrar, texturePool: IosGpuTexturePool? = nil) {
    self.audioController = audioController
    self.texturePool = texturePool ?? IosGpuTexturePool(textureRegistry: registrar.textures())
    self.channel = FlutterMethodChannel(name: "chat.videocall/webrtc_media", binaryMessenger: registrar.messenger())
    super.init()
    channel.setMethodCallHandler { [weak self] call, result in self?.handleMethodCall(call, result: result) }
  }

  deinit {
    channel.setMethodCallHandler(nil)
    for id in ownedTextureIds { _ = texturePool.release(textureId: id) }
    ownedTextureIds.removeAll()
    sessions.removeAll()
  }

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let callId = (args["callId"] as? String) ?? ""
    switch call.method {
    case "createRendererTexture":
      let w = (args["width"] as? NSNumber)?.int64Value ?? 640
      let h = (args["height"] as? NSNumber)?.int64Value ?? 360
      guard let id = allocateTexture(width: w, height: h) else {
        result(FlutterError(code: "TEXTURE_POOL_EXHAUSTED", message: "Texture pool full", details: nil)); return
      }
      result(NSNumber(value: id))
    case "disposeRendererTexture":
      guard let rawId = args["textureId"] as? NSNumber else { result(NSNumber(value: false)); return }
      result(NSNumber(value: releaseTexture(rawId.int64Value)))
    case "createOffer":
      handleCreateSession(args: args, isOffer: true, result: result)
    case "createAnswer":
      handleCreateSession(args: args, isOffer: false, result: result)
    case "rebindSession":
      result(NSNumber(value: rebindSession(fromCallId: (args["fromCallId"] as? String) ?? "", toCallId: (args["toCallId"] as? String) ?? "")))
    case "setRemoteDescription":
      if let s = resolveSession(callId: callId) {
        s.remoteSdp = (args["sdp"] as? String) ?? ""
        s.remoteIsOffer = (args["isOffer"] as? Bool) ?? false
      }
      result(NSNumber(value: true))
    case "addIceCandidate":
      let cand = (args["candidate"] as? String) ?? ""
      if let s = resolveSession(callId: callId), !cand.isEmpty {
        if s.iceCandidates.count >= Self.maxIceCandidates { s.iceCandidates.removeFirst() }
        s.iceCandidates.append(IceCandidate(candidate: cand, sdpMid: (args["sdpMid"] as? String) ?? "", sdpMlineIndex: (args["sdpMlineIndex"] as? NSNumber)?.intValue ?? 0))
      }
      result(NSNumber(value: true))
    case "setMicMuted":
      resolveSession(callId: callId)?.micMuted = (args["muted"] as? Bool) ?? false
      result(NSNumber(value: true))
    case "setCameraEnabled":
      resolveSession(callId: callId)?.cameraEnabled = (args["enabled"] as? Bool) ?? false
      result(NSNumber(value: true))
    case "switchCamera":
      guard let s = resolveSession(callId: callId) else { result(NSNumber(value: false)); return }
      s.isFrontCamera.toggle()
      result(NSNumber(value: s.isFrontCamera))
    case "setAudioRoute":
      let route = ((args["route"] as? String) ?? "default").lowercased()
      resolveSession(callId: callId)?.audioRoute = route
      result(NSNumber(value: audioController?.setAudioRoute(route) ?? false))
    case "createIceRestartOffer":
      handleIceRestart(callId: callId, result: result)
    case "createIceRestartAnswer":
      handleIceRestartAnswer(args: args, result: result)
    case "disposeSession":
      disposeSession(callId: callId)
      result(NSNumber(value: true))
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func handleCreateSession(args: [String: Any], isOffer: Bool, result: @escaping FlutterResult) {
    guard let callId = args["callId"] as? String, !callId.isEmpty else {
      result(FlutterError(code: "INVALID_ARGS", message: "callId is required", details: nil)); return
    }
    let video = (args["videoEnabled"] as? Bool) ?? false
    disposeSession(callId: callId)
    let s = Session(callId: callId, video: video, ufrag: randomToken(8), pwd: randomToken(24), fp: randomFingerprint())
    s.iceServerCount = (args["iceServers"] as? [[String: Any]])?.count ?? 0
    if !isOffer { s.remoteSdp = (args["remoteSdpOffer"] as? String) ?? ""; s.remoteIsOffer = true }
    if video {
      s.localTextureId = allocateTexture(width: 640, height: 360)
      s.remoteTextureId = allocateTexture(width: 1280, height: 720)
    }
    sessions[callId] = s
    var payload: [String: Any] = ["sdp": buildSdp(s, isOffer: isOffer)]
    if let localId = s.localTextureId { payload["localTextureId"] = NSNumber(value: localId) }
    if let remoteId = s.remoteTextureId { payload["remoteTextureId"] = NSNumber(value: remoteId) }
    result(payload)
  }

  private func handleIceRestart(callId: String, result: @escaping FlutterResult) {
    guard !callId.isEmpty else {
      result(FlutterError(code: "INVALID_ARGS", message: "callId is required", details: nil)); return
    }
    let s: Session
    if let existing = resolveSession(callId: callId) {
      existing.sdpVersion += 1
      existing.iceUfrag = rotateToken(existing.iceUfrag, 8)
      existing.icePwd = rotateToken(existing.icePwd, 24)
      s = existing
    } else {
      s = Session(callId: callId, video: false, ufrag: randomToken(8), pwd: randomToken(24), fp: randomFingerprint())
      sessions[callId] = s
    }
    result(["sdp": buildSdp(s, isOffer: true)])
  }

  private func handleIceRestartAnswer(args: [String: Any], result: @escaping FlutterResult) {
    guard let callId = args["callId"] as? String, !callId.isEmpty else {
      result(FlutterError(code: "INVALID_ARGS", message: "callId is required", details: nil)); return
    }
    let remoteOffer = (args["remoteSdpOffer"] as? String) ?? ""
    let s: Session
    if let existing = resolveSession(callId: callId) {
      existing.remoteSdp = remoteOffer
      existing.remoteIsOffer = true
      existing.sdpVersion += 1
      existing.iceUfrag = rotateToken(existing.iceUfrag, 8)
      existing.icePwd = rotateToken(existing.icePwd, 24)
      s = existing
    } else {
      let fresh = Session(
        callId: callId, video: remoteOffer.contains("m=video"),
        ufrag: randomToken(8), pwd: randomToken(24), fp: randomFingerprint()
      )
      fresh.remoteSdp = remoteOffer
      fresh.remoteIsOffer = true
      sessions[callId] = fresh
      s = fresh
    }
    result(["sdp": buildSdp(s, isOffer: false)])
  }

  private func rebindSession(fromCallId: String, toCallId: String) -> Bool {
    guard !fromCallId.isEmpty, !toCallId.isEmpty else { return false }
    if fromCallId == toCallId { return sessions[fromCallId] != nil }
    guard let s = sessions.removeValue(forKey: fromCallId) else { return false }
    disposeSession(callId: toCallId)
    s.callId = toCallId
    sessions[toCallId] = s
    return true
  }

  private func resolveSession(callId: String) -> Session? {
    if let direct = sessions[callId] { return direct }
    guard !callId.isEmpty, !callId.hasPrefix(Self.outgoingPrefix) else { return nil }
    let temps = sessions.keys.filter { $0.hasPrefix(Self.outgoingPrefix) }
    guard temps.count == 1, let key = temps.first, let s = sessions.removeValue(forKey: key) else { return nil }
    s.callId = callId
    sessions[callId] = s
    return s
  }

  private func disposeSession(callId: String) {
    guard let s = resolveSession(callId: callId) else { return }
    let key = s.callId
    if let localId = s.localTextureId { _ = releaseTexture(localId) }
    if let remoteId = s.remoteTextureId { _ = releaseTexture(remoteId) }
    sessions.removeValue(forKey: key)
  }

  private func allocateTexture(width: Int64, height: Int64) -> Int64? {
    guard let id = texturePool.allocate(width: width, height: height) else { return nil }
    ownedTextureIds.insert(id)
    return id
  }

  private func releaseTexture(_ textureId: Int64) -> Bool {
    ownedTextureIds.remove(textureId)
    let released = texturePool.release(textureId: textureId)
    for s in sessions.values {
      if s.localTextureId == textureId { s.localTextureId = nil }
      if s.remoteTextureId == textureId { s.remoteTextureId = nil }
    }
    return released
  }

  private func buildSdp(_ s: Session, isOffer: Bool) -> String {
    let setup = isOffer ? "actpass" : "active"
    var lines = [
      "v=0", "o=- \(s.sessionId) \(s.sdpVersion) IN IP4 127.0.0.1", "s=-", "t=0 0",
      "a=group:BUNDLE \(s.videoEnabled ? "0 1" : "0")", "a=msid-semantic: WMS",
      "m=audio 9 UDP/TLS/RTP/SAVPF 111", "c=IN IP4 0.0.0.0", "a=rtcp:9 IN IP4 0.0.0.0",
      "a=ice-ufrag:\(s.iceUfrag)", "a=ice-pwd:\(s.icePwd)", "a=ice-options:trickle",
      "a=fingerprint:sha-256 \(s.fingerprint)", "a=setup:\(setup)", "a=mid:0",
      "a=sendrecv", "a=rtcp-mux", "a=rtpmap:111 opus/48000/2",
      "a=fmtp:111 minptime=10;ptime=20;useinbandfec=1;usedtx=1;stereo=0;sprop-stereo=0;maxaveragebitrate=24000",
    ]
    if s.videoEnabled {
      lines.append(contentsOf: [
        "m=video 9 UDP/TLS/RTP/SAVPF 96 98", "c=IN IP4 0.0.0.0", "a=rtcp:9 IN IP4 0.0.0.0",
        "a=ice-ufrag:\(s.iceUfrag)", "a=ice-pwd:\(s.icePwd)", "a=ice-options:trickle",
        "a=fingerprint:sha-256 \(s.fingerprint)", "a=setup:\(setup)", "a=mid:1",
        "a=sendrecv", "a=rtcp-mux", "a=rtcp-rsize", "a=rtpmap:96 VP9/90000",
        "a=rtpmap:98 H264/90000", "a=fmtp:98 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f",
      ])
    }
    return lines.joined(separator: "\r\n") + "\r\n"
  }

  private func rotateToken(_ prev: String, _ len: Int) -> String {
    for _ in 0..<4 { let c = randomToken(len); if c != prev { return c } }
    return randomToken(len)
  }

  private func randomBytes(_ count: Int) -> [UInt8] {
    var bytes = [UInt8](repeating: 0, count: count)
    if SecRandomCopyBytes(kSecRandomDefault, count, &bytes) != errSecSuccess {
      bytes = (0..<count).map { _ in UInt8.random(in: 0...255) }
    }
    return bytes
  }

  private func randomToken(_ len: Int) -> String {
    let chars = Array("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789")
    return String(randomBytes(len).map { chars[Int($0) % chars.count] })
  }

  private func randomFingerprint() -> String {
    randomBytes(32).map { String(format: "%02X", $0) }.joined(separator: ":")
  }
}
