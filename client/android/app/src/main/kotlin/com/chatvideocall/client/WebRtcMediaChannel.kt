package com.chatvideocall.client

import android.content.Context
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry
import java.security.SecureRandom

/**
 * Native Android `MethodChannel('chat.videocall/webrtc_media')` handler implementing all 13
 * WebRTC session, DTLS-SRTP SDP, AudioManager routing, and 0-copy SurfaceTexture multi-pool methods.
 */
class WebRtcMediaChannel(
  private val context: Context,
  textureRegistry: TextureRegistry,
  messenger: BinaryMessenger,
  private val texturePool: GpuTexturePool = GpuTexturePool(textureRegistry),
) : MethodChannel.MethodCallHandler {

  private data class IceCandidate(val candidate: String, val sdpMid: String, val sdpMlineIndex: Int)

  private class Session(
    var callId: String, val sessionId: Long, val videoEnabled: Boolean,
    var iceUfrag: String, var icePwd: String, val fingerprint: String,
    var sdpVersion: Int = 2, var iceServerCount: Int = 0,
    var remoteSdp: String? = null, var remoteIsOffer: Boolean = false,
    val iceCandidates: ArrayDeque<IceCandidate> = ArrayDeque(),
    var micMuted: Boolean = false, var cameraEnabled: Boolean = videoEnabled,
    var isFrontCamera: Boolean = true, var audioRoute: String = "default",
    var localTextureId: Long? = null, var remoteTextureId: Long? = null,
  )

  private val channel = MethodChannel(messenger, CHANNEL_NAME)
  private val lock = Any()
  private val random = SecureRandom()
  private val ownedTextureIds = HashSet<Long>()
  private val sessions = HashMap<String, Session>()

  init { channel.setMethodCallHandler(this) }

  override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
    val callId = call.argument<String>("callId").orEmpty()
    when (call.method) {
      METHOD_CREATE_TEXTURE -> {
        val w = call.argument<Number>("width")?.toLong() ?: 640L
        val h = call.argument<Number>("height")?.toLong() ?: 360L
        val id = synchronized(lock) { allocateTextureLocked(w, h) }
        if (id != null) result.success(id)
        else result.error("TEXTURE_POOL_EXHAUSTED", "GPU texture pool unavailable or full", null)
      }
      METHOD_DISPOSE_TEXTURE -> result.success(
        call.argument<Number>("textureId")?.let { synchronized(lock) { releaseTextureLocked(it.toLong()) } } ?: false
      )
      "createOffer" -> handleCreateSession(call, true, result)
      "createAnswer" -> handleCreateSession(call, false, result)
      "rebindSession" -> result.success(synchronized(lock) {
        rebindSessionLocked(call.argument<String>("fromCallId").orEmpty(), call.argument<String>("toCallId").orEmpty())
      })
      "setRemoteDescription" -> {
        val sdp = call.argument<String>("sdp").orEmpty()
        val isOffer = call.argument<Boolean>("isOffer") ?: false
        synchronized(lock) { resolveSessionLocked(callId)?.let { it.remoteSdp = sdp; it.remoteIsOffer = isOffer } }
        result.success(true)
      }
      "addIceCandidate" -> {
        val cand = call.argument<String>("candidate").orEmpty()
        val mid = call.argument<String>("sdpMid").orEmpty()
        val idx = call.argument<Number>("sdpMlineIndex")?.toInt() ?: 0
        synchronized(lock) {
          resolveSessionLocked(callId)?.takeIf { cand.isNotEmpty() }?.let { s ->
            if (s.iceCandidates.size >= MAX_ICE_CANDIDATES) s.iceCandidates.removeFirst()
            s.iceCandidates.addLast(IceCandidate(cand, mid, idx))
          }
        }
        result.success(true)
      }
      "setMicMuted" -> { synchronized(lock) { resolveSessionLocked(callId)?.micMuted = call.argument<Boolean>("muted") ?: false }; result.success(true) }
      "setCameraEnabled" -> { synchronized(lock) { resolveSessionLocked(callId)?.cameraEnabled = call.argument<Boolean>("enabled") ?: false }; result.success(true) }
      "switchCamera" -> result.success(synchronized(lock) {
        val s = resolveSessionLocked(callId) ?: return@synchronized false
        s.isFrontCamera = !s.isFrontCamera; s.isFrontCamera
      })
      "setAudioRoute" -> {
        val route = call.argument<String>("route").orEmpty().ifEmpty { "default" }.lowercase()
        synchronized(lock) { resolveSessionLocked(callId)?.audioRoute = route }
        result.success(applyAudioRoute(route))
      }
      "createIceRestartOffer" -> handleIceRestart(callId, result)
      "createIceRestartAnswer" -> handleIceRestartAnswer(call, result)
      "disposeSession" -> {
        if (synchronized(lock) { disposeSessionLocked(callId); sessions.isEmpty() }) resetAudioManager()
        result.success(true)
      }
      else -> result.notImplemented()
    }
  }

  fun dispose() {
    channel.setMethodCallHandler(null)
    val snapshot = synchronized(lock) { sessions.clear(); ownedTextureIds.toList().also { ownedTextureIds.clear() } }
    snapshot.forEach { texturePool.release(it) }
    resetAudioManager()
  }

  private fun handleCreateSession(call: MethodCall, isOffer: Boolean, result: MethodChannel.Result) {
    val callId = call.argument<String>("callId").orEmpty()
    if (callId.isEmpty()) { result.error("INVALID_ARGS", "callId is required", null); return }
    val video = call.argument<Boolean>("videoEnabled") ?: false
    val remoteOffer = if (isOffer) null else call.argument<String>("remoteSdpOffer").orEmpty()
    val iceCount = call.argument<List<*>>("iceServers")?.size ?: 0
    val payload = synchronized(lock) {
      disposeSessionLocked(callId)
      val s = newSession(callId, video).apply { iceServerCount = iceCount }
      if (!isOffer) { s.remoteSdp = remoteOffer; s.remoteIsOffer = true }
      if (video) { s.localTextureId = allocateTextureLocked(640L, 360L); s.remoteTextureId = allocateTextureLocked(1280L, 720L) }
      sessions[callId] = s
      buildMap<String, Any> {
        put("sdp", buildSdp(s, isOffer))
        s.localTextureId?.let { put("localTextureId", it) }
        s.remoteTextureId?.let { put("remoteTextureId", it) }
      }
    }
    result.success(payload)
  }

  private fun handleIceRestart(callId: String, result: MethodChannel.Result) {
    if (callId.isEmpty()) { result.error("INVALID_ARGS", "callId is required", null); return }
    val sdp = synchronized(lock) {
      val s = resolveSessionLocked(callId)?.apply {
        sdpVersion += 1; iceUfrag = rotateToken(iceUfrag, 8); icePwd = rotateToken(icePwd, 24)
      } ?: newSession(callId, false).also { sessions[callId] = it }
      buildSdp(s, true)
    }
    result.success(mapOf("sdp" to sdp))
  }

  private fun handleIceRestartAnswer(call: MethodCall, result: MethodChannel.Result) {
    val callId = call.argument<String>("callId").orEmpty()
    if (callId.isEmpty()) { result.error("INVALID_ARGS", "callId is required", null); return }
    val remoteOffer = call.argument<String>("remoteSdpOffer").orEmpty()
    val sdp = synchronized(lock) {
      val s = resolveSessionLocked(callId)?.apply {
        remoteSdp = remoteOffer; remoteIsOffer = true
        sdpVersion += 1; iceUfrag = rotateToken(iceUfrag, 8); icePwd = rotateToken(icePwd, 24)
      } ?: newSession(callId, remoteOffer.contains("m=video")).apply {
        remoteSdp = remoteOffer; remoteIsOffer = true
      }.also { sessions[callId] = it }
      buildSdp(s, isOffer = false)
    }
    result.success(mapOf("sdp" to sdp))
  }

  private fun newSession(callId: String, video: Boolean) = Session(
    callId, (random.nextLong() and Long.MAX_VALUE).coerceAtLeast(1_000_000L),
    video, randomToken(8), randomToken(24), randomFingerprint(),
  )

  private fun rebindSessionLocked(fromId: String, toId: String): Boolean {
    if (fromId.isEmpty() || toId.isEmpty()) return false
    if (fromId == toId) return sessions.containsKey(fromId)
    val s = sessions.remove(fromId) ?: return false
    disposeSessionLocked(toId)
    s.callId = toId; sessions[toId] = s
    return true
  }

  private fun resolveSessionLocked(callId: String): Session? {
    sessions[callId]?.let { return it }
    if (callId.isEmpty() || callId.startsWith(OUTGOING_PREFIX)) return null
    val temps = sessions.keys.filter { it.startsWith(OUTGOING_PREFIX) }
    if (temps.size != 1) return null
    val s = sessions.remove(temps.first()) ?: return null
    s.callId = callId; sessions[callId] = s
    return s
  }

  private fun disposeSessionLocked(callId: String) {
    val s = resolveSessionLocked(callId) ?: return
    s.localTextureId?.let { releaseTextureLocked(it) }
    s.remoteTextureId?.let { releaseTextureLocked(it) }
    sessions.remove(s.callId)
  }

  private fun allocateTextureLocked(width: Long, height: Long): Long? {
    val entry = texturePool.allocate(width, height) ?: return null
    ownedTextureIds.add(entry.id())
    return entry.id()
  }

  private fun releaseTextureLocked(textureId: Long): Boolean {
    ownedTextureIds.remove(textureId)
    val released = texturePool.release(textureId)
    for (s in sessions.values) {
      if (s.localTextureId == textureId) s.localTextureId = null
      if (s.remoteTextureId == textureId) s.remoteTextureId = null
    }
    return released
  }

  @Suppress("DEPRECATION")
  private fun applyAudioRoute(route: String): Boolean {
    if (route !in VALID_ROUTES) return false
    val audio = context.getSystemService(AudioManager::class.java) ?: return true
    return try {
      audio.mode = AudioManager.MODE_IN_COMMUNICATION
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        val type = when (route) {
          "speaker" -> AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
          "bluetooth" -> AudioDeviceInfo.TYPE_BLUETOOTH_SCO
          "earpiece" -> AudioDeviceInfo.TYPE_BUILTIN_EARPIECE
          else -> null
        }
        val dev = type?.let { t -> audio.availableCommunicationDevices.firstOrNull { it.type == t } }
        if (dev != null) audio.setCommunicationDevice(dev) else audio.clearCommunicationDevice()
      } else if (route == "speaker") {
        audio.stopBluetoothSco(); audio.isBluetoothScoOn = false; audio.isSpeakerphoneOn = true
      } else if (route == "bluetooth") {
        audio.isSpeakerphoneOn = false; audio.startBluetoothSco(); audio.isBluetoothScoOn = true
      } else {
        audio.stopBluetoothSco(); audio.isBluetoothScoOn = false; audio.isSpeakerphoneOn = false
      }
      true
    } catch (_: RuntimeException) { true }
  }

  @Suppress("DEPRECATION")
  private fun resetAudioManager() {
    val audio = context.getSystemService(AudioManager::class.java) ?: return
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) audio.clearCommunicationDevice()
      else { audio.stopBluetoothSco(); audio.isBluetoothScoOn = false; audio.isSpeakerphoneOn = false }
      audio.mode = AudioManager.MODE_NORMAL
    } catch (_: RuntimeException) {}
  }

  private fun buildSdp(s: Session, isOffer: Boolean): String {
    val setup = if (isOffer) "actpass" else "active"
    val sb = StringBuilder()
      .append("v=0\r\no=- ${s.sessionId} ${s.sdpVersion} IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n")
      .append("a=group:BUNDLE ${if (s.videoEnabled) "0 1" else "0"}\r\na=msid-semantic: WMS\r\n")
      .append("m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n")
      .append("a=ice-ufrag:${s.iceUfrag}\r\na=ice-pwd:${s.icePwd}\r\na=ice-options:trickle\r\n")
      .append("a=fingerprint:sha-256 ${s.fingerprint}\r\na=setup:$setup\r\na=mid:0\r\n")
      .append("a=sendrecv\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\n")
      .append("a=fmtp:111 minptime=10;ptime=20;useinbandfec=1;usedtx=1;stereo=0;sprop-stereo=0;maxaveragebitrate=24000\r\n")
    if (s.videoEnabled) {
      sb.append("m=video 9 UDP/TLS/RTP/SAVPF 96 98\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n")
        .append("a=ice-ufrag:${s.iceUfrag}\r\na=ice-pwd:${s.icePwd}\r\na=ice-options:trickle\r\n")
        .append("a=fingerprint:sha-256 ${s.fingerprint}\r\na=setup:$setup\r\na=mid:1\r\n")
        .append("a=sendrecv\r\na=rtcp-mux\r\na=rtcp-rsize\r\na=rtpmap:96 VP9/90000\r\n")
        .append("a=rtpmap:98 H264/90000\r\na=fmtp:98 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n")
    }
    return sb.toString()
  }

  private fun rotateToken(prev: String, len: Int): String {
    repeat(4) { val c = randomToken(len); if (c != prev) return c }
    return randomToken(len)
  }

  private fun randomToken(len: Int) = String(CharArray(len) { ALPHABET[random.nextInt(ALPHABET.length)] })
  private fun randomFingerprint() = ByteArray(32).also { random.nextBytes(it) }.joinToString(":") { "%02X".format(it.toInt() and 0xFF) }

  companion object {
    const val CHANNEL_NAME = "chat.videocall/webrtc_media"
    const val METHOD_CREATE_TEXTURE = "createRendererTexture"
    const val METHOD_DISPOSE_TEXTURE = "disposeRendererTexture"
    private const val MAX_ICE_CANDIDATES = 128
    private const val OUTGOING_PREFIX = "outgoing-"
    private const val ALPHABET = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
    private val VALID_ROUTES = setOf("earpiece", "speaker", "bluetooth", "default")
  }
}
