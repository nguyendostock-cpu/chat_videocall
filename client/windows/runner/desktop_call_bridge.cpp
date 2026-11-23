#include "desktop_call_bridge.h"

#include <flutter/event_stream_handler_functions.h>
#include <flutter/standard_method_codec.h>
#include <shellapi.h>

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
    : hwnd_(window_handle) {
  texture_pool_ = std::make_shared<GpuTexturePool>(texture_registrar);
  media_channels_ = std::make_unique<PlatformMediaChannels>(
      messenger, texture_registrar, texture_pool_);
  screen_share_channel_ = std::make_unique<WindowsScreenShareChannel>(
      messenger, texture_pool_, window_handle);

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
}

DesktopCallBridge::~DesktopCallBridge() {
  if (notify_channel_) {
    notify_channel_->SetMethodCallHandler(nullptr);
  }
  if (notify_event_channel_) {
    notify_event_channel_->SetStreamHandler(nullptr);
  }
  screen_share_channel_.reset();
  media_channels_.reset();
  texture_pool_.reset();
  FlashTaskbar(false);
  RemoveTrayIcon();
}

void DesktopCallBridge::NotifyCallAction(const std::string& call_id, bool accepted) {
  if (accepted) {
    ActivateWindow();
  } else {
    FlashTaskbar(false);
  }
  const std::string effective_call_id = call_id.empty() ? last_call_id_ : call_id;
  flutter::EncodableMap event;
  event[flutter::EncodableValue("type")] =
      flutter::EncodableValue(accepted ? "call_accepted" : "call_declined");
  event[flutter::EncodableValue("callId")] = flutter::EncodableValue(effective_call_id);
  if (!last_conversation_id_.empty()) {
    event[flutter::EncodableValue("conversationId")] =
        flutter::EncodableValue(last_conversation_id_);
  }
  EmitEvent(event);
}

bool DesktopCallBridge::HandleWindowMessage(UINT message,
                                            WPARAM /*wparam*/,
                                            LPARAM lparam) {
  if (message == WindowsScreenShareChannel::kEventMessage) {
    if (screen_share_channel_) {
      screen_share_channel_->FlushPendingEvents();
    }
    return true;
  }
  if (message != kTrayCallbackMessage) {
    return false;
  }
  const UINT low = static_cast<UINT>(LOWORD(lparam));
  const UINT tray_event = low != 0 ? low : static_cast<UINT>(lparam);
  switch (tray_event) {
    case NIN_BALLOONUSERCLICK:
    case WM_LBUTTONUP:
      if (last_notification_is_call_ && !last_call_id_.empty()) {
        NotifyCallAction(last_call_id_, true);
      } else {
        ActivateWindow();
        if (!last_conversation_id_.empty() || !last_notification_id_.empty()) {
          EmitNotificationEvent("notification_clicked");
        }
      }
      return true;
    case WM_RBUTTONUP:
      if (last_notification_is_call_ && !last_call_id_.empty()) {
        NotifyCallAction(last_call_id_, false);
        return true;
      }
      return false;
    case NIN_BALLOONTIMEOUT:
      if (!last_notification_is_call_) {
        EmitNotificationEvent("notification_closed");
      }
      return true;
    default:
      return false;
  }
}

void DesktopCallBridge::HandleNotifyMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();

  if (method == "showIncomingCallNotification") {
    last_call_id_ = GetStringArg(args, "callId", "");
    last_conversation_id_ = GetStringArg(args, "conversationId", "");
    last_notification_id_ = GetStringArg(args, "notificationId", "");
    last_notification_is_call_ = true;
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
    last_conversation_id_ = GetStringArg(args, "conversationId", "");
    last_notification_id_ = GetStringArg(args, "notificationId", "");
    last_notification_is_call_ = false;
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
  nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO | NIF_MESSAGE;
  nid.uCallbackMessage = kTrayCallbackMessage;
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

void DesktopCallBridge::EmitNotificationEvent(const char* event_type) {
  flutter::EncodableMap event;
  event[flutter::EncodableValue("type")] = flutter::EncodableValue(event_type);
  if (!last_notification_id_.empty()) {
    event[flutter::EncodableValue("notificationId")] =
        flutter::EncodableValue(last_notification_id_);
  }
  if (!last_conversation_id_.empty()) {
    event[flutter::EncodableValue("conversationId")] =
        flutter::EncodableValue(last_conversation_id_);
  }
  EmitEvent(event);
}

void DesktopCallBridge::EmitEvent(const flutter::EncodableMap& event) {
  if (event_sink_) {
    event_sink_->Success(flutter::EncodableValue(event));
  }
}
