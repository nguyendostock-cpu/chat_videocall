#ifndef CLIENT_WINDOWS_RUNNER_WGC_CAPTURE_SESSION_H_
#define CLIENT_WINDOWS_RUNNER_WGC_CAPTURE_SESSION_H_

#include <windows.h>

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "win32_source_enumerator.h"

using WgcFrameCallback = std::function<void(const uint8_t* rgba, uint32_t width, uint32_t height)>;
using WgcClosedCallback = std::function<void(const std::string& reason)>;

// Drives Windows Graphics Capture (WGC) for displays and windows with PerMonitorV2 coordinates
// and automatic source-closed detection.
class WgcCaptureSession {
 public:
  WgcCaptureSession();
  ~WgcCaptureSession();

  WgcCaptureSession(const WgcCaptureSession&) = delete;
  WgcCaptureSession& operator=(const WgcCaptureSession&) = delete;

  static std::vector<WindowsCaptureSource> EnumerateSources(HWND exclude_window);
  static bool IsWgcSupported();

  bool Start(const WindowsCaptureSource& source,
             int target_fps,
             WgcFrameCallback on_frame,
             WgcClosedCallback on_closed);
  void Stop();
  bool IsActive() const { return active_.load(); }

 private:
  struct Impl;

  void StartWatchdogThread(const WindowsCaptureSource& source);
  void StopWatchdogThread();
  void NotifyClosedOnce(const std::string& reason);

  std::unique_ptr<Impl> impl_;
  std::atomic<bool> active_{false};
  std::atomic<bool> closed_notified_{false};
  std::atomic<bool> stop_requested_{false};
  std::mutex watchdog_mutex_;
  std::condition_variable watchdog_cv_;
  std::thread watchdog_thread_;
  WgcClosedCallback on_closed_;
};

#endif  // CLIENT_WINDOWS_RUNNER_WGC_CAPTURE_SESSION_H_
