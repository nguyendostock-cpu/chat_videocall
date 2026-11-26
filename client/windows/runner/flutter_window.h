#ifndef CLIENT_WINDOWS_RUNNER_FLUTTER_WINDOW_H_
#define CLIENT_WINDOWS_RUNNER_FLUTTER_WINDOW_H_

#include <windows.h>

#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>

#include <memory>

#include "desktop_call_bridge.h"
#include "media_picker_channel.h"
#include "platform_storage_channel.h"

class FlutterWindow {
 public:
  explicit FlutterWindow(const flutter::DartProject& project);
  ~FlutterWindow();

  bool Create(const wchar_t* title, int width, int height);
  void Destroy();
  HWND GetHandle() const { return hwnd_; }

 private:
  static LRESULT CALLBACK WindowProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);
  LRESULT MessageHandler(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

  flutter::DartProject project_;
  HWND hwnd_ = nullptr;
  std::unique_ptr<flutter::FlutterViewController> flutter_controller_;
  std::unique_ptr<DesktopCallBridge> desktop_call_bridge_;
  std::unique_ptr<PlatformStorageChannel> platform_storage_channel_;
  std::unique_ptr<MediaPickerChannel> media_picker_channel_;
};

#endif  // CLIENT_WINDOWS_RUNNER_FLUTTER_WINDOW_H_
