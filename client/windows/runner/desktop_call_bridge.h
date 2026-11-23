#ifndef CLIENT_WINDOWS_RUNNER_DESKTOP_CALL_BRIDGE_H_
#define CLIENT_WINDOWS_RUNNER_DESKTOP_CALL_BRIDGE_H_

#include <windows.h>

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/event_channel.h>
#include <flutter/event_sink.h>
#include <flutter/method_channel.h>
#include <flutter/texture_registrar.h>

#include <memory>
#include <string>

#include "gpu_texture_pool.h"
#include "platform_media_channels.h"
#include "screen_share_channel.h"

class DesktopCallBridge {
 public:
  static constexpr UINT kTrayCallbackMessage = WM_APP + 0x42;

  DesktopCallBridge(flutter::BinaryMessenger* messenger,
                    flutter::TextureRegistrar* texture_registrar,
                    HWND window_handle);
  ~DesktopCallBridge();

  DesktopCallBridge(const DesktopCallBridge&) = delete;
  DesktopCallBridge& operator=(const DesktopCallBridge&) = delete;

  void NotifyCallAction(const std::string& call_id, bool accepted);
  bool HandleWindowMessage(UINT message, WPARAM wparam, LPARAM lparam);

 private:
  void HandleNotifyMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void FlashTaskbar(bool active);
  bool ShowTrayBalloon(const std::wstring& title, const std::wstring& body, bool urgent);
  void RemoveTrayIcon();
  void ActivateWindow();
  void EmitNotificationEvent(const char* event_type);
  void EmitEvent(const flutter::EncodableMap& event);

  HWND hwnd_ = nullptr;
  bool tray_icon_added_ = false;
  bool last_notification_is_call_ = false;
  std::string last_call_id_;
  std::string last_conversation_id_;
  std::string last_notification_id_;

  std::shared_ptr<GpuTexturePool> texture_pool_;
  std::unique_ptr<PlatformMediaChannels> media_channels_;
  std::unique_ptr<WindowsScreenShareChannel> screen_share_channel_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> notify_channel_;
  std::unique_ptr<flutter::EventChannel<flutter::EncodableValue>> notify_event_channel_;
  std::unique_ptr<flutter::EventSink<flutter::EncodableValue>> event_sink_;
};

#endif  // CLIENT_WINDOWS_RUNNER_DESKTOP_CALL_BRIDGE_H_
