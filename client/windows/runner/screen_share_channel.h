#ifndef CLIENT_WINDOWS_RUNNER_SCREEN_SHARE_CHANNEL_H_
#define CLIENT_WINDOWS_RUNNER_SCREEN_SHARE_CHANNEL_H_

#include <windows.h>

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/event_channel.h>
#include <flutter/event_sink.h>
#include <flutter/method_channel.h>

#include <cstdint>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <vector>

#include "gpu_texture_pool.h"
#include "wgc_capture_session.h"

// Native Windows `MethodChannel('chat.videocall/screen_share')` and
// `EventChannel('chat.videocall/screen_share_events')` bridge using WGC + PerMonitorV2.
class WindowsScreenShareChannel {
 public:
  static constexpr UINT kEventMessage = WM_APP + 0x43;

  WindowsScreenShareChannel(flutter::BinaryMessenger* messenger,
                            std::shared_ptr<GpuTexturePool> texture_pool,
                            HWND host_window);
  ~WindowsScreenShareChannel();

  WindowsScreenShareChannel(const WindowsScreenShareChannel&) = delete;
  WindowsScreenShareChannel& operator=(const WindowsScreenShareChannel&) = delete;

  void FlushPendingEvents();

 private:
  void HandleMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleListSources(
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);
  void HandleStartScreenShare(
      const flutter::EncodableMap* args,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);
  void StopActiveCapture(const std::string& reason, bool emit_event);
  void EnqueueUiStopEvent(const std::string& reason, const std::string& source_id);
  void EmitEventOnUiThread(const flutter::EncodableMap& event);

  std::shared_ptr<GpuTexturePool> texture_pool_;
  HWND host_window_ = nullptr;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> method_channel_;
  std::unique_ptr<flutter::EventChannel<flutter::EncodableValue>> event_channel_;
  std::unique_ptr<flutter::EventSink<flutter::EncodableValue>> event_sink_;

  std::unique_ptr<WgcCaptureSession> capture_session_;
  std::optional<int64_t> active_texture_id_;
  std::string active_source_id_;
  std::string active_source_title_;

  std::mutex pending_mutex_;
  std::vector<flutter::EncodableMap> pending_events_;
  std::vector<int64_t> pending_frame_marks_;
  bool pending_source_close_stop_ = false;
  std::string pending_close_reason_;
};

#endif  // CLIENT_WINDOWS_RUNNER_SCREEN_SHARE_CHANNEL_H_
