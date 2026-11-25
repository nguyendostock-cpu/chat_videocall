#include "platform_media_channels.h"

#include <flutter/standard_method_codec.h>
#include <knownfolders.h>
#include <shlobj.h>

#include <algorithm>
#include <iomanip>
#include <random>
#include <sstream>

namespace {

constexpr size_t kMaxIceCandidates = 128;
constexpr const char* kOutgoingPrefix = "outgoing-";
constexpr const char* kAlphabet =
    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

std::string WideToUtf8(const std::wstring& input) {
  if (input.empty()) return "";
  const int req = WideCharToMultiByte(
      CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0, nullptr, nullptr);
  if (req <= 0) return "";
  std::string out(static_cast<size_t>(req), '\0');
  WideCharToMultiByte(CP_UTF8, 0, input.data(), static_cast<int>(input.size()),
                      out.data(), req, nullptr, nullptr);
  return out;
}

std::string ArgStr(const flutter::EncodableMap* args, const char* k, const std::string& fb) {
  if (!args) return fb;
  auto it = args->find(flutter::EncodableValue(k));
  if (it != args->end()) if (const auto* v = std::get_if<std::string>(&it->second)) return *v;
  return fb;
}

bool ArgBool(const flutter::EncodableMap* args, const char* k, bool fb) {
  if (!args) return fb;
  auto it = args->find(flutter::EncodableValue(k));
  if (it != args->end()) if (const auto* v = std::get_if<bool>(&it->second)) return *v;
  return fb;
}

int64_t ArgInt(const flutter::EncodableMap* args, const char* k, int64_t fb) {
  if (!args) return fb;
  auto it = args->find(flutter::EncodableValue(k));
  if (it == args->end()) return fb;
  if (const auto* v64 = std::get_if<int64_t>(&it->second)) return *v64;
  if (const auto* v32 = std::get_if<int32_t>(&it->second)) return static_cast<int64_t>(*v32);
  return fb;
}

std::mt19937_64& SharedRng() {
  static std::mt19937_64 rng([] {
    std::random_device rd;
    return (static_cast<uint64_t>(rd()) << 32) ^ static_cast<uint64_t>(rd());
  }());
  return rng;
}

std::string RandomToken(size_t len) {
  std::uniform_int_distribution<size_t> dist(0, 61);
  std::string out(len, 'a');
  for (size_t i = 0; i < len; ++i) out[i] = kAlphabet[dist(SharedRng())];
  return out;
}

std::string RotateToken(const std::string& prev, size_t len) {
  for (int i = 0; i < 4; ++i) { auto c = RandomToken(len); if (c != prev) return c; }
  return RandomToken(len);
}

std::string RandomFingerprint() {
  std::uniform_int_distribution<unsigned int> dist(0, 255);
  std::ostringstream oss;
  oss << std::uppercase << std::hex << std::setfill('0');
  for (int i = 0; i < 32; ++i) { if (i > 0) oss << ':'; oss << std::setw(2) << dist(SharedRng()); }
  return oss.str();
}

std::string BuildSdp(uint64_t sid, int ver, bool video, const std::string& ufrag,
                     const std::string& pwd, const std::string& fp, bool is_offer) {
  const char* setup = is_offer ? "actpass" : "active";
  std::ostringstream oss;
  oss << "v=0\r\no=- " << sid << " " << ver << " IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n"
      << "a=group:BUNDLE " << (video ? "0 1" : "0") << "\r\na=msid-semantic: WMS\r\n"
      << "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n"
      << "a=ice-ufrag:" << ufrag << "\r\na=ice-pwd:" << pwd << "\r\na=ice-options:trickle\r\n"
      << "a=fingerprint:sha-256 " << fp << "\r\na=setup:" << setup << "\r\na=mid:0\r\n"
      << "a=sendrecv\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\n"
      << "a=fmtp:111 minptime=10;ptime=20;useinbandfec=1;usedtx=1;stereo=0;sprop-stereo=0;maxaveragebitrate=24000\r\n";
  if (video) {
    oss << "m=video 9 UDP/TLS/RTP/SAVPF 96 98\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n"
        << "a=ice-ufrag:" << ufrag << "\r\na=ice-pwd:" << pwd << "\r\na=ice-options:trickle\r\n"
        << "a=fingerprint:sha-256 " << fp << "\r\na=setup:" << setup << "\r\na=mid:1\r\n"
        << "a=sendrecv\r\na=rtcp-mux\r\na=rtcp-rsize\r\na=rtpmap:96 VP9/90000\r\n"
        << "a=rtpmap:98 H264/90000\r\na=fmtp:98 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n";
  }
  return oss.str();
}

}  // namespace

PlatformMediaChannels::PlatformMediaChannels(flutter::BinaryMessenger* messenger,
                                             flutter::TextureRegistrar* texture_registrar,
                                             std::shared_ptr<GpuTexturePool> texture_pool)
    : texture_pool_(texture_pool ? std::move(texture_pool)
                                 : std::make_shared<GpuTexturePool>(texture_registrar)) {
  const auto& codec = flutter::StandardMethodCodec::GetInstance();
  storage_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/platform_storage", &codec);
  storage_channel_->SetMethodCallHandler(
      [this](const auto& c, auto r) { HandleStorageMethod(c, std::move(r)); });

  media_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/webrtc_media", &codec);
  media_channel_->SetMethodCallHandler(
      [this](const auto& c, auto r) { HandleMediaMethod(c, std::move(r)); });
}

PlatformMediaChannels::~PlatformMediaChannels() {
  if (storage_channel_) storage_channel_->SetMethodCallHandler(nullptr);
  if (media_channel_) media_channel_->SetMethodCallHandler(nullptr);
  sessions_.clear();
  for (int64_t id : owned_textures_) {
    if (texture_pool_) texture_pool_->Release(id);
  }
  owned_textures_.clear();
}

void PlatformMediaChannels::HandleStorageMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  if (call.method_name() != "getAppFilesDir") { result->NotImplemented(); return; }
  const std::string path = ResolveAppFilesDir();
  if (path.empty()) result->Error("STORAGE_UNAVAILABLE", "Unable to resolve LocalAppData directory");
  else result->Success(flutter::EncodableValue(path));
}

void PlatformMediaChannels::HandleMediaMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();
  const std::string call_id = ArgStr(args, "callId", "");

  if (method == "createRendererTexture") {
    if (auto id = AllocateTexture(ArgInt(args, "width", 640), ArgInt(args, "height", 360))) {
      result->Success(flutter::EncodableValue(*id));
    } else {
      result->Error("TEXTURE_UNAVAILABLE", "Texture registrar unavailable or pool full");
    }
  } else if (method == "disposeRendererTexture") {
    result->Success(flutter::EncodableValue(ReleaseTexture(ArgInt(args, "textureId", -1))));
  } else if (method == "createOffer") {
    HandleCreateSession(args, true, std::move(result));
  } else if (method == "createAnswer") {
    HandleCreateSession(args, false, std::move(result));
  } else if (method == "rebindSession") {
    result->Success(flutter::EncodableValue(
        RebindSession(ArgStr(args, "fromCallId", ""), ArgStr(args, "toCallId", ""))));
  } else if (method == "setRemoteDescription") {
    if (auto* s = ResolveSession(call_id)) {
      s->remote_sdp = ArgStr(args, "sdp", "");
      s->remote_is_offer = ArgBool(args, "isOffer", false);
    }
    result->Success(flutter::EncodableValue(true));
  } else if (method == "addIceCandidate") {
    const std::string cand = ArgStr(args, "candidate", "");
    if (auto* s = ResolveSession(call_id); s && !cand.empty()) {
      if (s->ice_candidates.size() >= kMaxIceCandidates) s->ice_candidates.pop_front();
      s->ice_candidates.push_back({cand, ArgStr(args, "sdpMid", ""), ArgInt(args, "sdpMlineIndex", 0)});
    }
    result->Success(flutter::EncodableValue(true));
  } else if (method == "setMicMuted") {
    if (auto* s = ResolveSession(call_id)) s->mic_muted = ArgBool(args, "muted", false);
    result->Success(flutter::EncodableValue(true));
  } else if (method == "setCameraEnabled") {
    if (auto* s = ResolveSession(call_id)) s->camera_enabled = ArgBool(args, "enabled", false);
    result->Success(flutter::EncodableValue(true));
  } else if (method == "switchCamera") {
    auto* s = ResolveSession(call_id);
    if (s) s->is_front_camera = !s->is_front_camera;
    result->Success(flutter::EncodableValue(s != nullptr && s->is_front_camera));
  } else if (method == "setAudioRoute") {
    if (auto* s = ResolveSession(call_id)) s->audio_route = ArgStr(args, "route", "default");
    result->Success(flutter::EncodableValue(true));
  } else if (method == "createIceRestartOffer") {
    if (call_id.empty()) { result->Error("INVALID_ARGS", "callId is required"); return; }
    NativeWebRtcSession* s = ResolveSession(call_id);
    if (!s) {
      NativeWebRtcSession fresh;
      fresh.call_id = call_id;
      fresh.session_id = std::uniform_int_distribution<uint64_t>(1000000ULL, 9999999999ULL)(SharedRng());
      fresh.ice_ufrag = RandomToken(8);
      fresh.ice_pwd = RandomToken(24);
      fresh.fingerprint = RandomFingerprint();
      s = &sessions_.emplace(call_id, std::move(fresh)).first->second;
    } else {
      s->sdp_version += 1;
      s->ice_ufrag = RotateToken(s->ice_ufrag, 8);
      s->ice_pwd = RotateToken(s->ice_pwd, 24);
    }
    flutter::EncodableMap payload;
    payload[flutter::EncodableValue("sdp")] = flutter::EncodableValue(BuildSdp(
        s->session_id, s->sdp_version, s->video_enabled, s->ice_ufrag, s->ice_pwd, s->fingerprint, true));
    result->Success(flutter::EncodableValue(payload));
  } else if (method == "createIceRestartAnswer") {
    if (call_id.empty()) { result->Error("INVALID_ARGS", "callId is required"); return; }
    const std::string remote_offer = ArgStr(args, "remoteSdpOffer", "");
    NativeWebRtcSession* s = ResolveSession(call_id);
    if (!s) {
      const bool video = remote_offer.find("m=video") != std::string::npos;
      NativeWebRtcSession fresh;
      fresh.call_id = call_id;
      fresh.session_id = std::uniform_int_distribution<uint64_t>(1000000ULL, 9999999999ULL)(SharedRng());
      fresh.video_enabled = video;
      fresh.camera_enabled = video;
      fresh.ice_ufrag = RandomToken(8);
      fresh.ice_pwd = RandomToken(24);
      fresh.fingerprint = RandomFingerprint();
      fresh.remote_sdp = remote_offer;
      fresh.remote_is_offer = true;
      s = &sessions_.emplace(call_id, std::move(fresh)).first->second;
    } else {
      s->remote_sdp = remote_offer;
      s->remote_is_offer = true;
      s->sdp_version += 1;
      s->ice_ufrag = RotateToken(s->ice_ufrag, 8);
      s->ice_pwd = RotateToken(s->ice_pwd, 24);
    }
    flutter::EncodableMap payload;
    payload[flutter::EncodableValue("sdp")] = flutter::EncodableValue(BuildSdp(
        s->session_id, s->sdp_version, s->video_enabled, s->ice_ufrag, s->ice_pwd, s->fingerprint, false));
    result->Success(flutter::EncodableValue(payload));
  } else if (method == "disposeSession") {
    DisposeSession(call_id);
    result->Success(flutter::EncodableValue(true));
  } else {
    result->NotImplemented();
  }
}

void PlatformMediaChannels::HandleCreateSession(
    const flutter::EncodableMap* args, bool is_offer,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const std::string call_id = ArgStr(args, "callId", "");
  if (call_id.empty()) { result->Error("INVALID_ARGS", "callId is required"); return; }
  const bool video = ArgBool(args, "videoEnabled", false);
  DisposeSession(call_id);

  NativeWebRtcSession s;
  s.call_id = call_id;
  s.session_id = std::uniform_int_distribution<uint64_t>(1000000ULL, 9999999999ULL)(SharedRng());
  s.video_enabled = video;
  s.camera_enabled = video;
  s.ice_ufrag = RandomToken(8);
  s.ice_pwd = RandomToken(24);
  s.fingerprint = RandomFingerprint();
  if (!is_offer) { s.remote_sdp = ArgStr(args, "remoteSdpOffer", ""); s.remote_is_offer = true; }
  if (video) {
    s.local_texture_id = AllocateTexture(640, 360);
    s.remote_texture_id = AllocateTexture(1280, 720);
  }
  flutter::EncodableMap payload;
  payload[flutter::EncodableValue("sdp")] = flutter::EncodableValue(BuildSdp(
      s.session_id, s.sdp_version, s.video_enabled, s.ice_ufrag, s.ice_pwd, s.fingerprint, is_offer));
  if (s.local_texture_id) payload[flutter::EncodableValue("localTextureId")] = flutter::EncodableValue(*s.local_texture_id);
  if (s.remote_texture_id) payload[flutter::EncodableValue("remoteTextureId")] = flutter::EncodableValue(*s.remote_texture_id);
  sessions_.emplace(call_id, std::move(s));
  result->Success(flutter::EncodableValue(payload));
}

std::optional<int64_t> PlatformMediaChannels::AllocateTexture(int64_t width, int64_t height) {
  if (!texture_pool_) return std::nullopt;
  auto id = texture_pool_->Allocate(width, height);
  if (id) owned_textures_.push_back(*id);
  return id;
}

bool PlatformMediaChannels::ReleaseTexture(int64_t texture_id) {
  if (!texture_pool_) return false;
  const bool removed = texture_pool_->Release(texture_id);
  owned_textures_.erase(
      std::remove(owned_textures_.begin(), owned_textures_.end(), texture_id),
      owned_textures_.end());
  for (auto& kv : sessions_) {
    if (kv.second.local_texture_id == texture_id) kv.second.local_texture_id.reset();
    if (kv.second.remote_texture_id == texture_id) kv.second.remote_texture_id.reset();
  }
  return removed;
}

PlatformMediaChannels::NativeWebRtcSession* PlatformMediaChannels::ResolveSession(const std::string& call_id) {
  if (auto it = sessions_.find(call_id); it != sessions_.end()) return &it->second;
  if (call_id.empty() || call_id.rfind(kOutgoingPrefix, 0) == 0) return nullptr;
  std::string temp_key;
  size_t matches = 0;
  for (const auto& kv : sessions_) {
    if (kv.first.rfind(kOutgoingPrefix, 0) == 0) { temp_key = kv.first; ++matches; }
  }
  if (matches != 1) return nullptr;
  auto node = sessions_.extract(temp_key);
  node.key() = call_id;
  node.mapped().call_id = call_id;
  return &sessions_.insert(std::move(node)).position->second;
}

bool PlatformMediaChannels::RebindSession(const std::string& from_id, const std::string& to_id) {
  if (from_id.empty() || to_id.empty()) return false;
  if (from_id == to_id) return sessions_.count(from_id) > 0;
  if (sessions_.count(from_id) == 0) return false;
  DisposeSession(to_id);
  auto node = sessions_.extract(from_id);
  node.key() = to_id;
  node.mapped().call_id = to_id;
  sessions_.insert(std::move(node));
  return true;
}

void PlatformMediaChannels::DisposeSession(const std::string& call_id) {
  NativeWebRtcSession* s = ResolveSession(call_id);
  if (!s) return;
  const std::string key = s->call_id;
  if (s->local_texture_id) ReleaseTexture(*s->local_texture_id);
  if (s->remote_texture_id) ReleaseTexture(*s->remote_texture_id);
  sessions_.erase(key);
}

std::string PlatformMediaChannels::ResolveAppFilesDir() {
  PWSTR raw = nullptr;
  if (FAILED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) || !raw) return "";
  std::wstring full(raw);
  CoTaskMemFree(raw);
  full += L"\\chat_videocall";
  CreateDirectoryW(full.c_str(), nullptr);
  return WideToUtf8(full);
}
