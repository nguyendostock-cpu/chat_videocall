#ifndef CLIENT_LINUX_X11_SOURCE_CAPTURE_H_
#define CLIENT_LINUX_X11_SOURCE_CAPTURE_H_

#include <gtk/gtk.h>

#include <cstdint>
#include <functional>
#include <string>
#include <vector>

#include "linux_gpu_texture_pool.h"

struct X11SourceInfo {
  std::string id;
  std::string title;
  bool is_window = false;
  bool is_primary = false;
  int width = 1280;
  int height = 720;
  int dpi_scale_percent = 100;
  GdkWindow* gdk_window = nullptr;
  int mon_x = 0;
  int mon_y = 0;
};

// Pure GDK3 X11 display/window enumerator and timer-driven capture session.
// Zero extra link dependencies (uses PkgConfig::GTK only).
class X11SourceCapture {
 public:
  X11SourceCapture() = default;
  ~X11SourceCapture();

  X11SourceCapture(const X11SourceCapture&) = delete;
  X11SourceCapture& operator=(const X11SourceCapture&) = delete;

  static std::vector<X11SourceInfo> EnumerateSources(GtkWindow* host_window);

  void Start(const X11SourceInfo& source,
             int fps,
             LinuxGpuTexturePool* pool,
             int64_t texture_id,
             std::function<void(const char* reason)> on_source_closed);
  void Stop();

 private:
  static gboolean OnTick(gpointer user_data);

  LinuxGpuTexturePool* pool_ = nullptr;
  int64_t texture_id_ = -1;
  guint timer_id_ = 0;
  GdkWindow* target_window_ = nullptr;
  bool target_is_window_ = false;
  int capture_x_ = 0;
  int capture_y_ = 0;
  int capture_w_ = 0;
  int capture_h_ = 0;
  std::function<void(const char* reason)> on_source_closed_;
};

#endif  // CLIENT_LINUX_X11_SOURCE_CAPTURE_H_
