#ifndef CLIENT_WINDOWS_RUNNER_PLATFORM_MEDIA_CHANNELS_H_
#define CLIENT_WINDOWS_RUNNER_PLATFORM_MEDIA_CHANNELS_H_

#include <windows.h>

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <flutter/texture_registrar.h>

#include <cstdint>
#include <deque>
#include <memory>
#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

class PlatformMediaChannels {
 public:
  PlatformMediaChannels(flutter::BinaryMessenger* messenger,
                        flutter::TextureRegistrar* texture_registrar);
  ~PlatformMediaChannels();

  PlatformMediaChannels(const PlatformMediaChannels&) = delete;
  PlatformMediaChannels& operator=(const PlatformMediaChannels&) = delete;

 private:
  struct PixelTextureHolder {
    uint32_t width = 1;
    uint32_t height = 1;
    std::vector<uint8_t> pixels;
    FlutterDesktopPixelBuffer descriptor{};
    std::unique_ptr<flutter::TextureVariant> variant;
  };

  struct IceCandidateRecord {
    std::string candidate;
    std::string sdp_mid;
    int64_t sdp_mline_index = 0;
  };

  struct NativeWebRtcSession {
    std::string call_id;
    uint64_t session_id = 1000000;
    int sdp_version = 2;
    bool video_enabled = false;
    std::string ice_ufrag;
    std::string ice_pwd;
    std::string fingerprint;
    std::string remote_sdp;
    bool remote_is_offer = false;
    std::deque<IceCandidateRecord> ice_candidates;
    bool mic_muted = false;
    bool camera_enabled = false;
    bool is_front_camera = true;
    std::string audio_route = "default";
    std::optional<int64_t> local_texture_id;
    std::optional<int64_t> remote_texture_id;
  };

  void HandleStorageMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleMediaMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleCreateSession(
      const flutter::EncodableMap* args,
      bool is_offer,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  std::optional<int64_t> AllocateTexture(int64_t width, int64_t height);
  bool ReleaseTexture(int64_t texture_id);
  NativeWebRtcSession* ResolveSession(const std::string& call_id);
  bool RebindSession(const std::string& from_call_id, const std::string& to_call_id);
  void DisposeSession(const std::string& call_id);
  std::string ResolveAppFilesDir();

  flutter::TextureRegistrar* texture_registrar_ = nullptr;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> storage_channel_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> media_channel_;
  std::unordered_map<int64_t, std::unique_ptr<PixelTextureHolder>> textures_;
  std::unordered_map<std::string, NativeWebRtcSession> sessions_;
};

#endif  // CLIENT_WINDOWS_RUNNER_PLATFORM_MEDIA_CHANNELS_H_
