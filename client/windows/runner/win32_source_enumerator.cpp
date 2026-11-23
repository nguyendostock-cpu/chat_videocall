#include "win32_source_enumerator.h"

#include <dwmapi.h>
#include <shellscalingapi.h>

#include <algorithm>

namespace {

std::string WideToUtf8(const std::wstring& input) {
  if (input.empty()) {
    return "";
  }
  const int req = WideCharToMultiByte(
      CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0, nullptr, nullptr);
  if (req <= 0) {
    return "";
  }
  std::string out(static_cast<size_t>(req), '\0');
  WideCharToMultiByte(CP_UTF8, 0, input.data(), static_cast<int>(input.size()),
                      out.data(), req, nullptr, nullptr);
  return out;
}

int64_t QueryMonitorDpiPercent(HMONITOR monitor) {
  UINT dpi_x = 96;
  UINT dpi_y = 96;
  if (monitor != nullptr &&
      SUCCEEDED(GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &dpi_x, &dpi_y))) {
    return std::max<int64_t>(50, MulDiv(static_cast<int>(dpi_x), 100, 96));
  }
  return 100;
}

int64_t QueryWindowDpiPercent(HWND hwnd) {
  if (hwnd != nullptr) {
    const UINT dpi = GetDpiForWindow(hwnd);
    if (dpi > 0) {
      return std::max<int64_t>(50, MulDiv(static_cast<int>(dpi), 100, 96));
    }
    HMONITOR mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    return QueryMonitorDpiPercent(mon);
  }
  return 100;
}

struct MonitorEnumContext {
  std::vector<WindowsCaptureSource>* out = nullptr;
  int index = 0;
};

BOOL CALLBACK EnumMonitorCallback(HMONITOR monitor, HDC, LPRECT, LPARAM lparam) {
  auto* ctx = reinterpret_cast<MonitorEnumContext*>(lparam);
  MONITORINFOEXW mi{};
  mi.cbSize = sizeof(mi);
  if (!GetMonitorInfoW(monitor, &mi)) {
    return TRUE;
  }
  ctx->index += 1;
  const bool primary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
  const int64_t width = std::max<int64_t>(1, mi.rcMonitor.right - mi.rcMonitor.left);
  const int64_t height = std::max<int64_t>(1, mi.rcMonitor.bottom - mi.rcMonitor.top);

  std::wstring label = L"Display " + std::to_wstring(ctx->index);
  DISPLAY_DEVICEW dd{};
  dd.cb = sizeof(dd);
  if (EnumDisplayDevicesW(mi.szDevice, 0, &dd, 0) && dd.DeviceString[0] != L'\0') {
    label = std::wstring(dd.DeviceString);
  }
  if (primary) {
    label += L" (Primary)";
  }

  WindowsCaptureSource src;
  src.id = "display:" + std::to_string(reinterpret_cast<uintptr_t>(monitor));
  src.title = WideToUtf8(label);
  src.is_window = false;
  src.is_primary = primary;
  src.width = width;
  src.height = height;
  src.dpi_scale_percent = QueryMonitorDpiPercent(monitor);
  src.monitor_handle = monitor;
  ctx->out->push_back(std::move(src));
  return TRUE;
}

struct WindowEnumContext {
  std::vector<WindowsCaptureSource>* out = nullptr;
  HWND exclude_hwnd = nullptr;
};

BOOL CALLBACK EnumWindowCallback(HWND hwnd, LPARAM lparam) {
  auto* ctx = reinterpret_cast<WindowEnumContext*>(lparam);
  if (hwnd == nullptr || hwnd == ctx->exclude_hwnd || !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
    return TRUE;
  }
  const LONG ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
  if ((ex_style & WS_EX_TOOLWINDOW) != 0) {
    return TRUE;
  }
  DWORD cloaked = 0;
  if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) &&
      cloaked != 0) {
    return TRUE;
  }
  const int title_len = GetWindowTextLengthW(hwnd);
  if (title_len <= 0) {
    return TRUE;
  }
  std::wstring title(static_cast<size_t>(title_len) + 1, L'\0');
  const int copied = GetWindowTextW(hwnd, title.data(), title_len + 1);
  if (copied <= 0) {
    return TRUE;
  }
  title.resize(static_cast<size_t>(copied));

  RECT bounds{};
  if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &bounds, sizeof(bounds)))) {
    if (!GetWindowRect(hwnd, &bounds)) {
      return TRUE;
    }
  }
  const int64_t width = bounds.right - bounds.left;
  const int64_t height = bounds.bottom - bounds.top;
  if (width < 32 || height < 32) {
    return TRUE;
  }

  WindowsCaptureSource src;
  src.id = "window:" + std::to_string(reinterpret_cast<uintptr_t>(hwnd));
  src.title = WideToUtf8(title);
  src.is_window = true;
  src.width = width;
  src.height = height;
  src.dpi_scale_percent = QueryWindowDpiPercent(hwnd);
  src.window_handle = hwnd;
  ctx->out->push_back(std::move(src));
  return TRUE;
}

}  // namespace

std::vector<WindowsCaptureSource> Win32SourceEnumerator::EnumerateAll(HWND exclude_window) {
  std::vector<WindowsCaptureSource> sources;
  MonitorEnumContext mon_ctx{&sources, 0};
  EnumDisplayMonitors(nullptr, nullptr, EnumMonitorCallback, reinterpret_cast<LPARAM>(&mon_ctx));
  WindowEnumContext win_ctx{&sources, exclude_window};
  EnumWindows(EnumWindowCallback, reinterpret_cast<LPARAM>(&win_ctx));
  return sources;
}
