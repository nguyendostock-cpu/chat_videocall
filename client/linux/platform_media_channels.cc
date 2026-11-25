#include "platform_media_channels.h"

#include <algorithm>
#include <cstdint>
#include <deque>
#include <iomanip>
#include <optional>
#include <random>
#include <sstream>
#include <string>
#include <unordered_map>
#include <vector>

namespace {

constexpr size_t kMaxIceCandidates = 128;
constexpr const char* kOutgoingPrefix = "outgoing-";
constexpr const char* kAlphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

struct IceCandidate { std::string candidate, sdp_mid; int64_t sdp_mline_index = 0; };

struct Session {
  std::string call_id, ice_ufrag, ice_pwd, fingerprint, remote_sdp, audio_route = "default";
  uint64_t session_id = 1000000;
  int sdp_version = 2;
  bool video_enabled = false, remote_is_offer = false, mic_muted = false;
  bool camera_enabled = false, is_front_camera = true;
  std::deque<IceCandidate> ice_candidates;
  std::optional<int64_t> local_texture_id, remote_texture_id;
};

std::mt19937_64& shared_rng() {
  static std::mt19937_64 rng([] {
    std::random_device rd;
    return (static_cast<uint64_t>(rd()) << 32) ^ static_cast<uint64_t>(rd());
  }());
  return rng;
}

std::string random_token(size_t len) {
  std::uniform_int_distribution<size_t> dist(0, 61);
  std::string out(len, 'a');
  for (size_t i = 0; i < len; ++i) out[i] = kAlphabet[dist(shared_rng())];
  return out;
}

std::string rotate_token(const std::string& prev, size_t len) {
  for (int i = 0; i < 4; ++i) { auto c = random_token(len); if (c != prev) return c; }
  return random_token(len);
}

std::string random_fingerprint() {
  std::uniform_int_distribution<unsigned int> dist(0, 255);
  std::ostringstream oss;
  oss << std::uppercase << std::hex << std::setfill('0');
  for (int i = 0; i < 32; ++i) { if (i > 0) oss << ':'; oss << std::setw(2) << dist(shared_rng()); }
  return oss.str();
}

std::string build_sdp(const Session& s, bool is_offer) {
  const char* setup = is_offer ? "actpass" : "active";
  std::ostringstream oss;
  oss << "v=0\r\no=- " << s.session_id << " " << s.sdp_version << " IN IP4 127.0.0.1\r\n"
      << "s=-\r\nt=0 0\r\na=group:BUNDLE " << (s.video_enabled ? "0 1" : "0") << "\r\n"
      << "a=msid-semantic: WMS\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n"
      << "a=rtcp:9 IN IP4 0.0.0.0\r\na=ice-ufrag:" << s.ice_ufrag << "\r\na=ice-pwd:" << s.ice_pwd
      << "\r\na=ice-options:trickle\r\na=fingerprint:sha-256 " << s.fingerprint << "\r\n"
      << "a=setup:" << setup << "\r\na=mid:0\r\na=sendrecv\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\n"
      << "a=fmtp:111 minptime=10;ptime=20;useinbandfec=1;usedtx=1;stereo=0;sprop-stereo=0;maxaveragebitrate=24000\r\n";
  if (s.video_enabled) {
    oss << "m=video 9 UDP/TLS/RTP/SAVPF 96 98\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n"
        << "a=ice-ufrag:" << s.ice_ufrag << "\r\na=ice-pwd:" << s.ice_pwd << "\r\n"
        << "a=ice-options:trickle\r\na=fingerprint:sha-256 " << s.fingerprint << "\r\n"
        << "a=setup:" << setup << "\r\na=mid:1\r\na=sendrecv\r\na=rtcp-mux\r\na=rtcp-rsize\r\n"
        << "a=rtpmap:96 VP9/90000\r\na=rtpmap:98 H264/90000\r\n"
        << "a=fmtp:98 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n";
  }
  return oss.str();
}

int64_t arg_int(FlValue* a, const char* k, int64_t fb) {
  if (!a || fl_value_get_type(a) != FL_VALUE_TYPE_MAP) return fb;
  FlValue* v = fl_value_lookup_string(a, k);
  return (v && fl_value_get_type(v) == FL_VALUE_TYPE_INT) ? fl_value_get_int(v) : fb;
}

bool arg_bool(FlValue* a, const char* k, bool fb) {
  if (!a || fl_value_get_type(a) != FL_VALUE_TYPE_MAP) return fb;
  FlValue* v = fl_value_lookup_string(a, k);
  return (v && fl_value_get_type(v) == FL_VALUE_TYPE_BOOL) ? fl_value_get_bool(v) : fb;
}

std::string arg_str(FlValue* a, const char* k, const std::string& fb) {
  if (!a || fl_value_get_type(a) != FL_VALUE_TYPE_MAP) return fb;
  FlValue* v = fl_value_lookup_string(a, k);
  return (v && fl_value_get_type(v) == FL_VALUE_TYPE_STRING) ? std::string(fl_value_get_string(v)) : fb;
}

}  // namespace

struct _LinuxPlatformMediaChannels {
  LinuxGpuTexturePool* pool = nullptr;
  bool owns_pool = false;
  std::vector<int64_t> owned_textures;
  FlMethodChannel* storage_channel = nullptr;
  FlMethodChannel* media_channel = nullptr;
  std::unordered_map<std::string, Session> sessions;
};

namespace {

std::optional<int64_t> allocate_texture(LinuxPlatformMediaChannels* c, int64_t w, int64_t h) {
  if (!c->pool) return std::nullopt;
  auto id = linux_gpu_texture_pool_allocate(c->pool, w, h);
  if (id) c->owned_textures.push_back(*id);
  return id;
}

bool release_texture(LinuxPlatformMediaChannels* c, int64_t id) {
  if (!c->pool) return false;
  const bool removed = linux_gpu_texture_pool_release(c->pool, id);
  c->owned_textures.erase(
      std::remove(c->owned_textures.begin(), c->owned_textures.end(), id),
      c->owned_textures.end());
  for (auto& kv : c->sessions) {
    if (kv.second.local_texture_id == id) kv.second.local_texture_id.reset();
    if (kv.second.remote_texture_id == id) kv.second.remote_texture_id.reset();
  }
  return removed;
}

Session* resolve_session(LinuxPlatformMediaChannels* c, const std::string& call_id) {
  if (auto it = c->sessions.find(call_id); it != c->sessions.end()) return &it->second;
  if (call_id.empty() || call_id.rfind(kOutgoingPrefix, 0) == 0) return nullptr;
  std::string temp_key;
  size_t matches = 0;
  for (const auto& kv : c->sessions) {
    if (kv.first.rfind(kOutgoingPrefix, 0) == 0) { temp_key = kv.first; ++matches; }
  }
  if (matches != 1) return nullptr;
  auto node = c->sessions.extract(temp_key);
  node.key() = call_id;
  node.mapped().call_id = call_id;
  return &c->sessions.insert(std::move(node)).position->second;
}

void dispose_session(LinuxPlatformMediaChannels* c, const std::string& call_id) {
  Session* s = resolve_session(c, call_id);
  if (!s) return;
  const std::string key = s->call_id;
  if (s->local_texture_id) release_texture(c, *s->local_texture_id);
  if (s->remote_texture_id) release_texture(c, *s->remote_texture_id);
  c->sessions.erase(key);
}

bool rebind_session(LinuxPlatformMediaChannels* c, const std::string& from_id, const std::string& to_id) {
  if (from_id.empty() || to_id.empty()) return false;
  if (from_id == to_id) return c->sessions.count(from_id) > 0;
  if (c->sessions.count(from_id) == 0) return false;
  dispose_session(c, to_id);
  auto node = c->sessions.extract(from_id);
  node.key() = to_id;
  node.mapped().call_id = to_id;
  c->sessions.insert(std::move(node));
  return true;
}

Session make_session(const std::string& call_id, bool video) {
  Session s;
  s.call_id = call_id;
  s.session_id = std::uniform_int_distribution<uint64_t>(1000000ULL, 9999999999ULL)(shared_rng());
  s.video_enabled = video;
  s.camera_enabled = video;
  s.ice_ufrag = random_token(8);
  s.ice_pwd = random_token(24);
  s.fingerprint = random_fingerprint();
  return s;
}

FlMethodResponse* handle_create_session(LinuxPlatformMediaChannels* c, FlValue* args, bool is_offer) {
  const std::string call_id = arg_str(args, "callId", "");
  if (call_id.empty()) return FL_METHOD_RESPONSE(fl_method_error_response_new("INVALID_ARGS", "callId is required", nullptr));
  const bool video = arg_bool(args, "videoEnabled", false);
  dispose_session(c, call_id);
  Session s = make_session(call_id, video);
  if (!is_offer) { s.remote_sdp = arg_str(args, "remoteSdpOffer", ""); s.remote_is_offer = true; }
  if (video) { s.local_texture_id = allocate_texture(c, 640, 360); s.remote_texture_id = allocate_texture(c, 1280, 720); }
  g_autoptr(FlValue) payload = fl_value_new_map();
  fl_value_set_string_take(payload, "sdp", fl_value_new_string(build_sdp(s, is_offer).c_str()));
  if (s.local_texture_id) fl_value_set_string_take(payload, "localTextureId", fl_value_new_int(*s.local_texture_id));
  if (s.remote_texture_id) fl_value_set_string_take(payload, "remoteTextureId", fl_value_new_int(*s.remote_texture_id));
  c->sessions.emplace(call_id, std::move(s));
  return FL_METHOD_RESPONSE(fl_method_success_response_new(payload));
}

void handle_storage_method(FlMethodChannel*, FlMethodCall* call, gpointer) {
  g_autoptr(FlMethodResponse) res = nullptr;
  if (std::string(fl_method_call_get_name(call)) == "getAppFilesDir") {
    g_autofree gchar* dir = g_build_filename(g_get_user_data_dir(), "chat_videocall", nullptr);
    g_mkdir_with_parents(dir, 0700);
    g_autoptr(FlValue) val = fl_value_new_string(dir);
    res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
  } else {
    res = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, res, nullptr);
}

void handle_media_method(FlMethodChannel*, FlMethodCall* call, gpointer user_data) {
  auto* c = static_cast<LinuxPlatformMediaChannels*>(user_data);
  const std::string method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  const std::string call_id = arg_str(args, "callId", "");
  g_autoptr(FlMethodResponse) res = nullptr;
  auto ok_bool = [](bool v) {
    g_autoptr(FlValue) val = fl_value_new_bool(v ? TRUE : FALSE);
    return FL_METHOD_RESPONSE(fl_method_success_response_new(val));
  };

  if (method == "createRendererTexture") {
    if (auto id = allocate_texture(c, arg_int(args, "width", 640), arg_int(args, "height", 360))) {
      g_autoptr(FlValue) val = fl_value_new_int(*id);
      res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
    } else {
      res = FL_METHOD_RESPONSE(fl_method_error_response_new("TEXTURE_REGISTER_FAILED", "Failed to register texture", nullptr));
    }
  } else if (method == "disposeRendererTexture") {
    res = ok_bool(release_texture(c, arg_int(args, "textureId", -1)));
  } else if (method == "createOffer") {
    res = handle_create_session(c, args, true);
  } else if (method == "createAnswer") {
    res = handle_create_session(c, args, false);
  } else if (method == "rebindSession") {
    res = ok_bool(rebind_session(c, arg_str(args, "fromCallId", ""), arg_str(args, "toCallId", "")));
  } else if (method == "setRemoteDescription") {
    if (auto* s = resolve_session(c, call_id)) { s->remote_sdp = arg_str(args, "sdp", ""); s->remote_is_offer = arg_bool(args, "isOffer", false); }
    res = ok_bool(true);
  } else if (method == "addIceCandidate") {
    const std::string cand = arg_str(args, "candidate", "");
    if (auto* s = resolve_session(c, call_id); s && !cand.empty()) {
      if (s->ice_candidates.size() >= kMaxIceCandidates) s->ice_candidates.pop_front();
      s->ice_candidates.push_back({cand, arg_str(args, "sdpMid", ""), arg_int(args, "sdpMlineIndex", 0)});
    }
    res = ok_bool(true);
  } else if (method == "setMicMuted") {
    if (auto* s = resolve_session(c, call_id)) s->mic_muted = arg_bool(args, "muted", false);
    res = ok_bool(true);
  } else if (method == "setCameraEnabled") {
    if (auto* s = resolve_session(c, call_id)) s->camera_enabled = arg_bool(args, "enabled", false);
    res = ok_bool(true);
  } else if (method == "switchCamera") {
    auto* s = resolve_session(c, call_id);
    if (s) s->is_front_camera = !s->is_front_camera;
    res = ok_bool(s != nullptr && s->is_front_camera);
  } else if (method == "setAudioRoute") {
    if (auto* s = resolve_session(c, call_id)) s->audio_route = arg_str(args, "route", "default");
    res = ok_bool(true);
  } else if (method == "createIceRestartOffer") {
    if (call_id.empty()) {
      res = FL_METHOD_RESPONSE(fl_method_error_response_new("INVALID_ARGS", "callId is required", nullptr));
    } else {
      Session* s = resolve_session(c, call_id);
      if (!s) s = &c->sessions.emplace(call_id, make_session(call_id, false)).first->second;
      else { s->sdp_version += 1; s->ice_ufrag = rotate_token(s->ice_ufrag, 8); s->ice_pwd = rotate_token(s->ice_pwd, 24); }
      g_autoptr(FlValue) payload = fl_value_new_map();
      fl_value_set_string_take(payload, "sdp", fl_value_new_string(build_sdp(*s, true).c_str()));
      res = FL_METHOD_RESPONSE(fl_method_success_response_new(payload));
    }
  } else if (method == "createIceRestartAnswer") {
    if (call_id.empty()) {
      res = FL_METHOD_RESPONSE(fl_method_error_response_new("INVALID_ARGS", "callId is required", nullptr));
    } else {
      const std::string remote_offer = arg_str(args, "remoteSdpOffer", "");
      Session* s = resolve_session(c, call_id);
      if (!s) {
        Session fresh = make_session(call_id, remote_offer.find("m=video") != std::string::npos);
        fresh.remote_sdp = remote_offer;
        fresh.remote_is_offer = true;
        s = &c->sessions.emplace(call_id, std::move(fresh)).first->second;
      } else {
        s->remote_sdp = remote_offer;
        s->remote_is_offer = true;
        s->sdp_version += 1;
        s->ice_ufrag = rotate_token(s->ice_ufrag, 8);
        s->ice_pwd = rotate_token(s->ice_pwd, 24);
      }
      g_autoptr(FlValue) payload = fl_value_new_map();
      fl_value_set_string_take(payload, "sdp", fl_value_new_string(build_sdp(*s, false).c_str()));
      res = FL_METHOD_RESPONSE(fl_method_success_response_new(payload));
    }
  } else if (method == "disposeSession") {
    dispose_session(c, call_id);
    res = ok_bool(true);
  } else {
    res = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, res, nullptr);
}

}  // namespace

LinuxPlatformMediaChannels* linux_platform_media_channels_new(
    FlBinaryMessenger* messenger,
    FlTextureRegistrar* texture_registrar,
    LinuxGpuTexturePool* shared_pool) {
  auto* c = new LinuxPlatformMediaChannels();
  if (shared_pool != nullptr) {
    c->pool = shared_pool;
    c->owns_pool = false;
  } else {
    c->pool = linux_gpu_texture_pool_new(texture_registrar);
    c->owns_pool = true;
  }
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  c->storage_channel = fl_method_channel_new(messenger, "chat.videocall/platform_storage", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(c->storage_channel, handle_storage_method, c, nullptr);
  c->media_channel = fl_method_channel_new(messenger, "chat.videocall/webrtc_media", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(c->media_channel, handle_media_method, c, nullptr);
  return c;
}

void linux_platform_media_channels_dispose(LinuxPlatformMediaChannels* c) {
  if (!c) return;
  c->sessions.clear();
  for (int64_t id : c->owned_textures) {
    if (c->pool) linux_gpu_texture_pool_release(c->pool, id);
  }
  c->owned_textures.clear();
  if (c->owns_pool && c->pool) linux_gpu_texture_pool_dispose(c->pool);
  c->pool = nullptr;
  g_clear_object(&c->storage_channel);
  g_clear_object(&c->media_channel);
  delete c;
}
