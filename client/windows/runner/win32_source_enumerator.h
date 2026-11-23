#ifndef CLIENT_WINDOWS_RUNNER_WIN32_SOURCE_ENUMERATOR_H_
#define CLIENT_WINDOWS_RUNNER_WIN32_SOURCE_ENUMERATOR_H_

#include <windows.h>

#include <cstdint>
#include <string>
#include <vector>

struct WindowsCaptureSource {
  std::string id;
  std::string title;
  bool is_window = false;
  bool is_primary = false;
  int64_t width = 0;
  int64_t height = 0;
  int64_t dpi_scale_percent = 100;
  HMONITOR monitor_handle = nullptr;
  HWND window_handle = nullptr;
};

// Enumerates active displays and visible top-level windows under PerMonitorV2 DPI awareness,
// reporting true physical bounds and per-monitor/per-window DPI scaling percentages.
class Win32SourceEnumerator {
 public:
  static std::vector<WindowsCaptureSource> EnumerateAll(HWND exclude_window);
};

#endif  // CLIENT_WINDOWS_RUNNER_WIN32_SOURCE_ENUMERATOR_H_
