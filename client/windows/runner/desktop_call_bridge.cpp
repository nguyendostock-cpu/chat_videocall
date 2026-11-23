#include "desktop_call_bridge.h"

#include <flutter/event_stream_handler_functions.h>
#include <flutter/standard_method_codec.h>
#include <knownfolders.h>
#include <shellapi.h>
#include <shlobj.h>

#include <algorithm>
#include <cstring>

namespace {

constexpr UINT kTrayIconUid = 0x4356;

std::wstring Utf8ToWide(const std::string& input) {
  if (input.empty()) {
    return L"";
  }
  const int required = MultiByteToWideChar(
      CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0);
  if (required <= 0) {
    return L"";
  }
  std::wstring output(static_cast<size_t>(required), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, input.data(), static_cast<int>(input.size()),
                      output.data(), required);
  return output;
}

std::string WideToUtf8(const std::wstring& input) {
  if (input.empty()) {
    return "";
  }
  const int required = WideCharToMultiByte(
      CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0,
      nullptr, nullptr);
  if (required <= 0) {
    return "";
  }
  std::string output(static_cast<size_t>(required), '\0');
  WideCharToMultiByte(CP_UTF8, 0, input.data(), static_cast<int>(input.size()),
                      output.data(), required, nullptr, nullptr);
  return output;
}

std::string GetStringArg(const flutter::EncodableMap* args,
                         const char* key,
                         const std::string& fallback) {
  if (args == nullptr) {
    return fallback;
  }
  auto it = args->find(flutter::EncodableValue(key));
  if (it == args->end()) {
    return fallback;
  }
  if (const auto* val = std::get_if<std::string>(&it->second)) {
    return *val;
  }
  return fallback;
}

bool GetBoolArg(const flutter::EncodableMap* args, const char* key, bool fallback) {
  if (args == nullptr) {
    return fallback;
  }
  auto it = args->find(flutter::EncodableValue(key));
  if (it == args->end()) {
    return fallback;
  }
  if (const auto* val = std::get_if<bool>(&it->second)) {
    return *val;
  }
  return fallback;
}

int64_t GetIntArg(const flutter::EncodableMap* args, const char* key, int64_t fallback) {
  if (args == nullptr) {
    return fallback;
  }
  auto it = args->find(flutter::EncodableValue(key));
  if (it == args->end()) {
    return fallback;
  }
  if (const auto* val64 = std::get_if<int64_t>(&it->second)) {
    return *val64;
  }
  if (const auto* val32 = std::get_if<int32_t>(&it->second)) {
    return static_cast<int64_t>(*val32);
  }
  return fallback;
}

void CopyTruncatedWide(wchar_t* dest, size_t dest_count, const std::wstring& src) {
  if (dest_count == 0) {
    return;
  }
  const size_t copy_len = std::min(dest_count - 1, src.size());
  wmemcpy(dest, src.data(), copy_len);
  dest[copy_len] = L'\0';
}

}  // namespace

DesktopCallBridge::DesktopCallBridge(flutter::BinaryMessenger* messenger,
                                     flutter::TextureRegistrar* texture_registrar,
                                     HWND window_handle)
    : hwnd_(window_handle), texture_registrar_(texture_registrar) {
  const auto& codec = flutter::StandardMethodCodec::GetInstance();

  notify_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/desktop_notify", &codec);
  notify_channel_->SetMethodCallHandler(
      [this](const auto& call, auto result) {
        HandleNotifyMethod(call, std::move(result));
      });

  notify_event_channel_ =
      std::make_unique<flutter::EventChannel<flutter::EncodableValue>>(
          messenger, "chat.videocall/desktop_notify_events", &codec);
  auto stream_handler = std::make_unique<flutter::StreamHandlerFunctions<flutter::EncodableValue>>(
      [this](const flutter::EncodableValue* /*args*/,
             std::unique_ptr<flutter::EventSink<flutter::EncodableValue>>&& sink)
          -> std::unique_ptr<flutter::StreamHandlerError<flutter::EncodableValue>> {
        event_sink_ = std::move(sink);
        return nullptr;
      },
      [this](const flutter::EncodableValue* /*args*/)
          -> std::unique_ptr<flutter::StreamHandlerError<flutter::EncodableValue>> {
        event_sink_.reset();
        return nullptr;
      });
  notify_event_channel_->SetStreamHandler(std::move(stream_handler));

  storage_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/platform_storage", &codec);
  storage_channel_->SetMethodCallHandler(
      [this](const auto& call, auto result) {
        HandleStorageMethod(call, std::move(result));
      });

  media_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/webrtc_media", &codec);
  media_channel_->SetMethodCallHandler(
      [this](const auto& call, auto result) {
        HandleMediaMethod(call, std::move(result));
      });
}

DesktopCallBridge::~DesktopCallBridge() {
  if (notify_channel_) {
    notify_channel_->SetMethodCallHandler(nullptr);
  }
  if (notify_event_channel_) {
    notify_event_channel_->SetStreamHandler(nullptr);
  }
  if (storage_channel_) {
    storage_channel_->SetMethodCallHandler(nullptr);
  }
  if (media_channel_) {
    media_channel_->SetMethodCallHandler(nullptr);
  }
  for (const auto& kv : textures_) {
    if (texture_registrar_ != nullptr) {
      texture_registrar_->UnregisterTexture(kv.first);
    }
  }
  textures_.clear();
  FlashTaskbar(false);
  RemoveTrayIcon();
}

void DesktopCallBridge::NotifyCallAction(const std::string& call_id, bool accepted) {
  if (accepted) {
    ActivateWindow();
  } else {
    FlashTaskbar(false);
  }
  flutter::EncodableMap event;
  event[flutter::EncodableValue("type")] =
      flutter::EncodableValue(accepted ? "call_accepted" : "call_declined");
  event[flutter::EncodableValue("callId")] = flutter::EncodableValue(call_id);
  EmitEvent(event);
}

void DesktopCallBridge::HandleNotifyMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();

  if (method == "showIncomingCallNotification") {
    const std::string caller = GetStringArg(args, "callerName", "Incoming Call");
    const std::string title = GetStringArg(args, "title", caller);
    const bool has_video = GetBoolArg(args, "hasVideo", false);
    const std::string body = GetStringArg(
        args, "body", has_video ? "Incoming video call" : "Incoming voice call");
    FlashTaskbar(true);
    const bool shown = ShowTrayBalloon(Utf8ToWide(title), Utf8ToWide(body), true);
    MessageBeep(MB_ICONASTERISK);
    result->Success(flutter::EncodableValue(shown));
  } else if (method == "showMessageNotification") {
    const std::string title = GetStringArg(args, "title", "New Message");
    const std::string body = GetStringArg(args, "body", "");
    const bool shown = ShowTrayBalloon(Utf8ToWide(title), Utf8ToWide(body), false);
    result->Success(flutter::EncodableValue(shown));
  } else if (method == "dismissNotification" || method == "clearAttention") {
    FlashTaskbar(false);
    result->Success(flutter::EncodableValue(true));
  } else if (method == "requestAttention") {
    FlashTaskbar(true);
    MessageBeep(MB_ICONASTERISK);
    result->Success(flutter::EncodableValue(true));
  } else if (method == "activateWindow") {
    ActivateWindow();
    result->Success(flutter::EncodableValue(true));
  } else if (method == "requestNotificationPermission") {
    result->Success(flutter::EncodableValue(true));
  } else {
    result->NotImplemented();
  }
}

void DesktopCallBridge::HandleStorageMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  if (call.method_name() != "getAppFilesDir") {
    result->NotImplemented();
    return;
  }
  const std::string path = ResolveAppFilesDir();
  if (path.empty()) {
    result->Error("STORAGE_UNAVAILABLE", "Unable to resolve LocalAppData directory");
    return;
  }
  result->Success(flutter::EncodableValue(path));
}

void DesktopCallBridge::HandleMediaMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();

  if (method == "createRendererTexture" && texture_registrar_ != nullptr) {
    const uint32_t width = static_cast<uint32_t>(std::max<int64_t>(1, GetIntArg(args, "width", 640)));
    const uint32_t height = static_cast<uint32_t>(std::max<int64_t>(1, GetIntArg(args, "height", 360)));

    auto holder = std::make_unique<PixelTextureHolder>();
    holder->width = width;
    holder->height = height;
    holder->pixels.assign(static_cast<size_t>(width) * static_cast<size_t>(height) * 4u, 0);
    holder->descriptor.buffer = holder->pixels.data();
    holder->descriptor.width = width;
    holder->descriptor.height = height;

    PixelTextureHolder* raw_holder = holder.get();
    holder->variant = std::make_unique<flutter::TextureVariant>(
        flutter::PixelBufferTexture(
            [raw_holder](size_t /*w*/, size_t /*h*/) -> const FlutterDesktopPixelBuffer* {
              return &raw_holder->descriptor;
            }));

    const int64_t texture_id = texture_registrar_->RegisterTexture(holder->variant.get());
    textures_[texture_id] = std::move(holder);
    result->Success(flutter::EncodableValue(texture_id));
  } else if (method == "disposeRendererTexture" && texture_registrar_ != nullptr) {
    const int64_t texture_id = GetIntArg(args, "textureId", -1);
    auto it = textures_.find(texture_id);
    if (it != textures_.end()) {
      texture_registrar_->UnregisterTexture(texture_id);
      textures_.erase(it);
      result->Success(flutter::EncodableValue(true));
    } else {
      result->Success(flutter::EncodableValue(false));
    }
  } else {
    result->NotImplemented();
  }
}

void DesktopCallBridge::FlashTaskbar(bool active) {
  if (hwnd_ == nullptr) {
    return;
  }
  FLASHWINFO info{};
  info.cbSize = sizeof(FLASHWINFO);
  info.hwnd = hwnd_;
  info.dwFlags = active ? (FLASHW_ALL | FLASHW_TIMERNOFG) : FLASHW_STOP;
  info.uCount = active ? 8 : 0;
  info.dwTimeout = 0;
  FlashWindowEx(&info);
}

bool DesktopCallBridge::ShowTrayBalloon(const std::wstring& title,
                                        const std::wstring& body,
                                        bool urgent) {
  if (hwnd_ == nullptr) {
    return false;
  }
  NOTIFYICONDATAW nid{};
  nid.cbSize = sizeof(NOTIFYICONDATAW);
  nid.hWnd = hwnd_;
  nid.uID = kTrayIconUid;
  nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
  nid.hIcon = LoadIconW(nullptr, IDI_APPLICATION);
  nid.dwInfoFlags = urgent ? (NIIF_INFO | NIIF_LARGE_ICON) : NIIF_INFO;
  CopyTruncatedWide(nid.szTip, ARRAYSIZE(nid.szTip), L"Chat & Video Call");
  CopyTruncatedWide(nid.szInfoTitle, ARRAYSIZE(nid.szInfoTitle), title);
  CopyTruncatedWide(nid.szInfo, ARRAYSIZE(nid.szInfo), body);

  if (!tray_icon_added_) {
    tray_icon_added_ = Shell_NotifyIconW(NIM_ADD, &nid) == TRUE;
    return tray_icon_added_;
  }
  return Shell_NotifyIconW(NIM_MODIFY, &nid) == TRUE;
}

void DesktopCallBridge::RemoveTrayIcon() {
  if (!tray_icon_added_ || hwnd_ == nullptr) {
    return;
  }
  NOTIFYICONDATAW nid{};
  nid.cbSize = sizeof(NOTIFYICONDATAW);
  nid.hWnd = hwnd_;
  nid.uID = kTrayIconUid;
  Shell_NotifyIconW(NIM_DELETE, &nid);
  tray_icon_added_ = false;
}

void DesktopCallBridge::ActivateWindow() {
  if (hwnd_ == nullptr) {
    return;
  }
  FlashTaskbar(false);
  if (IsIconic(hwnd_)) {
    ShowWindow(hwnd_, SW_RESTORE);
  }
  SetForegroundWindow(hwnd_);
}

void DesktopCallBridge::EmitEvent(const flutter::EncodableMap& event) {
  if (event_sink_) {
    event_sink_->Success(flutter::EncodableValue(event));
  }
}

std::string DesktopCallBridge::ResolveAppFilesDir() {
  PWSTR raw_path = nullptr;
  const HRESULT hr = SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw_path);
  if (FAILED(hr) || raw_path == nullptr) {
    return "";
  }
  std::wstring full_path(raw_path);
  CoTaskMemFree(raw_path);
  full_path += L"\\chat_videocall";
  CreateDirectoryW(full_path.c_str(), nullptr);
  return WideToUtf8(full_path);
}
