#include "flutter_window.h"

#include <flutter/plugin_registrar_windows.h>

#include "../flutter/generated_plugin_registrant.h"

namespace {
constexpr const wchar_t* kWindowClassName = L"CHAT_VIDEOCALL_FLUTTER_WINDOW";
}

FlutterWindow::FlutterWindow(const flutter::DartProject& project)
    : project_(project) {}

FlutterWindow::~FlutterWindow() {
  Destroy();
}

bool FlutterWindow::Create(const wchar_t* title, int width, int height) {
  WNDCLASSW wc{};
  wc.lpfnWndProc = FlutterWindow::WindowProc;
  wc.hInstance = GetModuleHandleW(nullptr);
  wc.lpszClassName = kWindowClassName;
  RegisterClassW(&wc);

  hwnd_ = CreateWindowExW(
      0, kWindowClassName, title, WS_OVERLAPPEDWINDOW,
      CW_USEDEFAULT, CW_USEDEFAULT, width, height,
      nullptr, nullptr, wc.hInstance, this);
  if (hwnd_ == nullptr) {
    return false;
  }

  RECT frame{};
  GetClientRect(hwnd_, &frame);
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    Destroy();
    return false;
  }

  RegisterPlugins(flutter_controller_->engine());
  auto* messenger = flutter_controller_->engine()->messenger();
  auto* registrar = flutter::PluginRegistrarManager::GetInstance()
      ->GetRegistrar<flutter::PluginRegistrarWindows>(
          flutter_controller_->engine()->GetRegistrarForPlugin("DesktopCallBridge"));
  desktop_call_bridge_ = std::make_unique<DesktopCallBridge>(
      messenger,
      registrar ? registrar->texture_registrar() : nullptr,
      hwnd_);
  platform_storage_channel_ = std::make_unique<PlatformStorageChannel>(messenger);
  media_picker_channel_ = std::make_unique<MediaPickerChannel>(
      messenger, hwnd_, flutter_controller_->view()->GetNativeWindow());

  SetParent(flutter_controller_->view()->GetNativeWindow(), hwnd_);
  ShowWindow(hwnd_, SW_SHOW);
  return true;
}

void FlutterWindow::Destroy() {
  media_picker_channel_.reset();
  platform_storage_channel_.reset();
  desktop_call_bridge_.reset();
  flutter_controller_.reset();
  if (hwnd_ != nullptr) {
    DestroyWindow(hwnd_);
    hwnd_ = nullptr;
  }
}

LRESULT CALLBACK FlutterWindow::WindowProc(
    HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  if (message == WM_NCCREATE) {
    auto* create_struct = reinterpret_cast<CREATESTRUCTW*>(lparam);
    SetWindowLongPtrW(
        hwnd, GWLP_USERDATA,
        reinterpret_cast<LONG_PTR>(create_struct->lpCreateParams));
  }
  auto* self = reinterpret_cast<FlutterWindow*>(
      GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  if (self != nullptr) {
    return self->MessageHandler(hwnd, message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT FlutterWindow::MessageHandler(
    HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  if (desktop_call_bridge_ &&
      desktop_call_bridge_->HandleWindowMessage(message, wparam, lparam)) {
    return 0;
  }
  if (media_picker_channel_ &&
      media_picker_channel_->HandleWindowMessage(message, wparam, lparam)) {
    return 0;
  }
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam, lparam);
    if (result) {
      return *result;
    }
  }
  if (message == WM_DESTROY) {
    PostQuitMessage(0);
    return 0;
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}
