#ifndef CLIENT_WINDOWS_RUNNER_DESKTOP_CALL_BRIDGE_H_
#define CLIENT_WINDOWS_RUNNER_DESKTOP_CALL_BRIDGE_H_

#include <windows.h>

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/event_channel.h>
#include <flutter/event_sink.h>
#include <flutter/method_channel.h>
#include <flutter/texture_registrar.h>

#include <cstdint>
#include <memory>
#include <string>
#include <unordered_map>
#include <vector>

class DesktopCallBridge {
 public:
  DesktopCallBridge(flutter::BinaryMessenger* messenger,
                    flutter::TextureRegistrar* texture_registrar,
                    HWND window_handle);
  ~DesktopCallBridge();

  DesktopCallBridge(const DesktopCallBridge&) = delete;
  DesktopCallBridge& operator=(const DesktopCallBridge&) = delete;

  void NotifyCallAction(const std::string& call_id, bool accepted);

 private:
  struct PixelTextureHolder {
    uint32_t width = 1;
    uint32_t height = 1;
    std::vector<uint8_t> pixels;
    FlutterDesktopPixelBuffer descriptor{};
    std::unique_ptr<flutter::TextureVariant> variant;
  };

  void HandleNotifyMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleStorageMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleMediaMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void FlashTaskbar(bool active);
  bool ShowTrayBalloon(const std::wstring& title, const std::wstring& body, bool urgent);
  void RemoveTrayIcon();
  void ActivateWindow();
  void EmitEvent(const flutter::EncodableMap& event);
  std::string ResolveAppFilesDir();

  HWND hwnd_ = nullptr;
  flutter::TextureRegistrar* texture_registrar_ = nullptr;
  bool tray_icon_added_ = false;

  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> notify_channel_;
  std::unique_ptr<flutter::EventChannel<flutter::EncodableValue>> notify_event_channel_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> storage_channel_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> media_channel_;
  std::unique_ptr<flutter::EventSink<flutter::EncodableValue>> event_sink_;
  std::unordered_map<int64_t, std::unique_ptr<PixelTextureHolder>> textures_;
};

#endif  // CLIENT_WINDOWS_RUNNER_DESKTOP_CALL_BRIDGE_H_
