#include "x11_source_capture.h"

#include <algorithm>

namespace {

void PushPixbufToPool(LinuxGpuTexturePool* pool, int64_t texture_id, GdkPixbuf* pb) {
  if (pool == nullptr || pb == nullptr) {
    return;
  }
  g_autoptr(GdkPixbuf) rgba_pb = nullptr;
  GdkPixbuf* src = pb;
  if (gdk_pixbuf_get_n_channels(pb) == 3) {
    rgba_pb = gdk_pixbuf_add_alpha(pb, FALSE, 0, 0, 0);
    src = rgba_pb;
  }
  if (src != nullptr && gdk_pixbuf_get_n_channels(src) == 4) {
    linux_gpu_texture_pool_update_rgba(
        pool, texture_id, gdk_pixbuf_read_pixels(src),
        static_cast<guint>(gdk_pixbuf_get_width(src)),
        static_cast<guint>(gdk_pixbuf_get_height(src)),
        static_cast<guint>(gdk_pixbuf_get_rowstride(src)));
  }
}

std::string ReadGdkWindowTitle(GdkWindow* win) {
  if (win == nullptr) {
    return "";
  }
  guchar* data = nullptr;
  gint actual_len = 0;
  GdkAtom utf8_atom = gdk_atom_intern_static_string("UTF8_STRING");
  GdkAtom net_wm_name = gdk_atom_intern_static_string("_NET_WM_NAME");
  if (gdk_property_get(win, net_wm_name, utf8_atom, 0, 256, FALSE,
                       nullptr, nullptr, &actual_len, &data) &&
      data != nullptr) {
    std::string out(reinterpret_cast<const char*>(data), static_cast<size_t>(actual_len));
    g_free(data);
    return out;
  }
  g_free(data);
  data = nullptr;
  GdkAtom wm_name = gdk_atom_intern_static_string("WM_NAME");
  GdkAtom str_atom = gdk_atom_intern_static_string("STRING");
  if (gdk_property_get(win, wm_name, str_atom, 0, 256, FALSE,
                       nullptr, nullptr, &actual_len, &data) &&
      data != nullptr) {
    std::string out(reinterpret_cast<const char*>(data), static_cast<size_t>(actual_len));
    g_free(data);
    return out;
  }
  g_free(data);
  return "";
}

}  // namespace

X11SourceCapture::~X11SourceCapture() {
  Stop();
}

std::vector<X11SourceInfo> X11SourceCapture::EnumerateSources(GtkWindow* host_window) {
  std::vector<X11SourceInfo> out;
  GdkDisplay* display = gdk_display_get_default();
  if (display == nullptr) {
    return out;
  }

  const int n_monitors = gdk_display_get_n_monitors(display);
  for (int i = 0; i < n_monitors; ++i) {
    GdkMonitor* mon = gdk_display_get_monitor(display, i);
    if (mon == nullptr) {
      continue;
    }
    GdkRectangle geom{};
    gdk_monitor_get_geometry(mon, &geom);
    const int scale = std::max(1, gdk_monitor_get_scale_factor(mon));
    const bool primary = gdk_monitor_is_primary(mon) == TRUE;
    const char* model = gdk_monitor_get_model(mon);
    std::string title = (model != nullptr && model[0] != '\0')
        ? std::string(model)
        : ("Display " + std::to_string(i + 1));
    if (primary) {
      title += " (Primary)";
    }

    X11SourceInfo src;
    src.id = "x11:display:" + std::to_string(i);
    src.title = std::move(title);
    src.is_window = false;
    src.is_primary = primary;
    src.width = std::max(1, geom.width * scale);
    src.height = std::max(1, geom.height * scale);
    src.dpi_scale_percent = scale * 100;
    src.mon_x = geom.x;
    src.mon_y = geom.y;
    out.push_back(std::move(src));
  }

  GdkWindow* self_gdk =
      host_window != nullptr ? gtk_widget_get_window(GTK_WIDGET(host_window)) : nullptr;
  GdkScreen* screen = gdk_display_get_default_screen(display);
  if (screen != nullptr) {
    GList* stack = gdk_screen_get_window_stack(screen);
    for (GList* item = stack; item != nullptr; item = item->next) {
      auto* win = static_cast<GdkWindow*>(item->data);
      if (win == nullptr || win == self_gdk || !gdk_window_is_visible(win)) {
        continue;
      }
      const int w = gdk_window_get_width(win);
      const int h = gdk_window_get_height(win);
      if (w < 32 || h < 32) {
        continue;
      }
      std::string title = ReadGdkWindowTitle(win);
      if (title.empty()) {
        continue;
      }
      const int scale = std::max(1, gdk_window_get_scale_factor(win));

      X11SourceInfo src;
      src.id = "x11:window:" + std::to_string(reinterpret_cast<uintptr_t>(win));
      src.title = std::move(title);
      src.is_window = true;
      src.width = w * scale;
      src.height = h * scale;
      src.dpi_scale_percent = scale * 100;
      src.gdk_window = win;
      out.push_back(std::move(src));
    }
    g_list_free_full(stack, g_object_unref);
  }
  return out;
}

void X11SourceCapture::Start(const X11SourceInfo& source,
                             int fps,
                             LinuxGpuTexturePool* pool,
                             int64_t texture_id,
                             std::function<void(const char* reason)> on_source_closed) {
  Stop();
  pool_ = pool;
  texture_id_ = texture_id;
  target_is_window_ = source.is_window;
  capture_x_ = source.mon_x;
  capture_y_ = source.mon_y;
  capture_w_ = source.width;
  capture_h_ = source.height;
  on_source_closed_ = std::move(on_source_closed);
  if (source.is_window && source.gdk_window != nullptr) {
    target_window_ = GDK_WINDOW(g_object_ref(source.gdk_window));
  }
  const int clamped_fps = std::clamp(fps, 5, 15);
  timer_id_ = g_timeout_add(static_cast<guint>(1000 / clamped_fps), OnTick, this);
}

void X11SourceCapture::Stop() {
  if (timer_id_ != 0) {
    g_source_remove(timer_id_);
    timer_id_ = 0;
  }
  if (target_window_ != nullptr) {
    g_object_unref(target_window_);
    target_window_ = nullptr;
  }
  target_is_window_ = false;
  pool_ = nullptr;
  texture_id_ = -1;
  on_source_closed_ = nullptr;
}

gboolean X11SourceCapture::OnTick(gpointer user_data) {
  auto* self = static_cast<X11SourceCapture*>(user_data);
  if (self == nullptr || self->pool_ == nullptr || self->texture_id_ < 0) {
    return G_SOURCE_REMOVE;
  }

  if (self->target_is_window_) {
    if (self->target_window_ == nullptr ||
        gdk_window_is_destroyed(self->target_window_) ||
        !gdk_window_is_visible(self->target_window_)) {
      auto cb = std::move(self->on_source_closed_);
      self->timer_id_ = 0;
      self->Stop();
      if (cb) {
        cb("source_closed");
      }
      return G_SOURCE_REMOVE;
    }
    const int w = gdk_window_get_width(self->target_window_);
    const int h = gdk_window_get_height(self->target_window_);
    if (w > 0 && h > 0) {
      g_autoptr(GdkPixbuf) pb = gdk_pixbuf_get_from_window(self->target_window_, 0, 0, w, h);
      PushPixbufToPool(self->pool_, self->texture_id_, pb);
    }
    return G_SOURCE_CONTINUE;
  }

  if (GdkWindow* root = gdk_get_default_root_window()) {
    g_autoptr(GdkPixbuf) pb = gdk_pixbuf_get_from_window(
        root, self->capture_x_, self->capture_y_,
        std::max(1, self->capture_w_), std::max(1, self->capture_h_));
    PushPixbufToPool(self->pool_, self->texture_id_, pb);
  }
  return G_SOURCE_CONTINUE;
}
