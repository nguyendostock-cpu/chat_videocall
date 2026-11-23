#include "screen_share_channel.h"

#include <algorithm>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "wayland_portal_screencast.h"
#include "x11_source_capture.h"

namespace {

std::string ArgStr(FlValue* args, const char* key, const std::string& fb) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return fb;
  FlValue* val = fl_value_lookup_string(args, key);
  return (val && fl_value_get_type(val) == FL_VALUE_TYPE_STRING)
      ? std::string(fl_value_get_string(val)) : fb;
}

int64_t ArgInt(FlValue* args, const char* key, int64_t fb) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return fb;
  FlValue* val = fl_value_lookup_string(args, key);
  return (val && fl_value_get_type(val) == FL_VALUE_TYPE_INT) ? fl_value_get_int(val) : fb;
}

FlValue* MissingPackagesToFlList(const std::vector<std::string>& pkgs) {
  FlValue* list = fl_value_new_list();
  for (const auto& p : pkgs) {
    fl_value_append_take(list, fl_value_new_string(p.c_str()));
  }
  return list;
}

FlValue* BuildPortalUnavailableDetails(const WaylandPortalAvailability& avail) {
  FlValue* map = fl_value_new_map();
  fl_value_set_string_take(map, "errorCode", fl_value_new_string("LINUX_PORTAL_UNAVAILABLE"));
  fl_value_set_string_take(map, "sessionType", fl_value_new_string("wayland"));
  fl_value_set_string_take(map, "portalAvailable", fl_value_new_bool(avail.portal_available ? TRUE : FALSE));
  fl_value_set_string_take(map, "pipewireAvailable", fl_value_new_bool(avail.pipewire_available ? TRUE : FALSE));
  fl_value_set_string_take(map, "missingPackages", MissingPackagesToFlList(avail.missing_packages));
  fl_value_set_string_take(map, "installCommand", fl_value_new_string(avail.install_command.c_str()));
  fl_value_set_string_take(map, "detail", fl_value_new_string(avail.detail.c_str()));
  return map;
}

FlValue* BuildSourceMap(const X11SourceInfo& s) {
  FlValue* m = fl_value_new_map();
  fl_value_set_string_take(m, "id", fl_value_new_string(s.id.c_str()));
  fl_value_set_string_take(m, "sourceId", fl_value_new_string(s.id.c_str()));
  fl_value_set_string_take(m, "title", fl_value_new_string(s.title.c_str()));
  fl_value_set_string_take(m, "kind", fl_value_new_string(s.is_window ? "window" : "display"));
  fl_value_set_string_take(m, "isWindow", fl_value_new_bool(s.is_window ? TRUE : FALSE));
  fl_value_set_string_take(m, "isPrimary", fl_value_new_bool(s.is_primary ? TRUE : FALSE));
  fl_value_set_string_take(m, "width", fl_value_new_int(s.width));
  fl_value_set_string_take(m, "height", fl_value_new_int(s.height));
  fl_value_set_string_take(m, "dpiScalePercent", fl_value_new_int(s.dpi_scale_percent));
  return m;
}

}  // namespace

struct _LinuxScreenShareChannel {
  LinuxGpuTexturePool* texture_pool = nullptr;
  GDBusConnection* dbus = nullptr;
  GtkWindow* window = nullptr;
  FlMethodChannel* method_channel = nullptr;
  FlEventChannel* event_channel = nullptr;
  bool events_listening = false;
  bool disposed = false;

  WaylandPortalScreenCast wayland_portal;
  X11SourceCapture x11_capture;
  std::optional<int64_t> active_texture_id;
  std::string active_source_id;
};

namespace {

void EmitEvent(LinuxScreenShareChannel* c, FlValue* payload) {
  if (c == nullptr || c->disposed || !c->events_listening || c->event_channel == nullptr) {
    return;
  }
  g_autoptr(GError) error = nullptr;
  fl_event_channel_send(c->event_channel, payload, nullptr, &error);
}

void EmitPortalMissingEvent(LinuxScreenShareChannel* c, const WaylandPortalAvailability& avail) {
  g_autoptr(FlValue) ev = BuildPortalUnavailableDetails(avail);
  fl_value_set_string_take(ev, "type", fl_value_new_string("portal_missing"));
  EmitEvent(c, ev);
}

void EmitStartedEvent(LinuxScreenShareChannel* c, const std::string& sid,
                      const std::string& title, int64_t tid,
                      uint32_t w, uint32_t h, int dpi_pct) {
  g_autoptr(FlValue) ev = fl_value_new_map();
  fl_value_set_string_take(ev, "type", fl_value_new_string("screen_share_started"));
  fl_value_set_string_take(ev, "sourceId", fl_value_new_string(sid.c_str()));
  fl_value_set_string_take(ev, "title", fl_value_new_string(title.c_str()));
  fl_value_set_string_take(ev, "textureId", fl_value_new_int(tid));
  fl_value_set_string_take(ev, "width", fl_value_new_int(w));
  fl_value_set_string_take(ev, "height", fl_value_new_int(h));
  fl_value_set_string_take(ev, "dpiScalePercent", fl_value_new_int(dpi_pct));
  EmitEvent(c, ev);
}

FlValue* BuildStartSuccessMap(const std::string& sid, const std::string& title,
                              int64_t tid, uint32_t w, uint32_t h,
                              int dpi_pct, int fps, int64_t bitrate) {
  FlValue* map = fl_value_new_map();
  fl_value_set_string_take(map, "textureId", fl_value_new_int(tid));
  fl_value_set_string_take(map, "sourceId", fl_value_new_string(sid.c_str()));
  fl_value_set_string_take(map, "title", fl_value_new_string(title.c_str()));
  fl_value_set_string_take(map, "width", fl_value_new_int(w));
  fl_value_set_string_take(map, "height", fl_value_new_int(h));
  fl_value_set_string_take(map, "dpiScalePercent", fl_value_new_int(dpi_pct));
  fl_value_set_string_take(map, "fps", fl_value_new_int(fps));
  fl_value_set_string_take(map, "bitrateKbps", fl_value_new_int(bitrate));
  fl_value_set_string_take(map, "contentHint", fl_value_new_string("detail"));
  fl_value_set_string_take(map, "canceled", fl_value_new_bool(FALSE));
  return map;
}

void StopActiveCapture(LinuxScreenShareChannel* c, const char* reason, bool emit_event) {
  if (c == nullptr) return;
  c->x11_capture.Stop();
  c->wayland_portal.Close();

  const std::optional<int64_t> tid = c->active_texture_id;
  const std::string sid = c->active_source_id;
  if (c->active_texture_id && c->texture_pool != nullptr) {
    linux_gpu_texture_pool_release(c->texture_pool, *c->active_texture_id);
  }
  c->active_texture_id.reset();
  c->active_source_id.clear();

  if (emit_event && !c->disposed) {
    g_autoptr(FlValue) ev = fl_value_new_map();
    fl_value_set_string_take(ev, "type", fl_value_new_string("screen_share_stopped"));
    fl_value_set_string_take(ev, "reason", fl_value_new_string(reason));
    if (!sid.empty()) fl_value_set_string_take(ev, "sourceId", fl_value_new_string(sid.c_str()));
    if (tid) fl_value_set_string_take(ev, "textureId", fl_value_new_int(*tid));
    EmitEvent(c, ev);
  }
}

void HandleWaylandPreflight(LinuxScreenShareChannel* c, FlMethodCall* call, bool emit_missing) {
  FlMethodCall* held_call = FL_METHOD_CALL(g_object_ref(call));
  WaylandPortalScreenCast::CheckAvailabilityAsync(
      c->dbus, [c, held_call, emit_missing](const WaylandPortalAvailability& avail) {
        if (!c->disposed) {
          const bool ok = avail.portal_available && avail.pipewire_available;
          g_autoptr(FlValue) res_map = fl_value_new_map();
          fl_value_set_string_take(res_map, "granted", fl_value_new_bool(ok ? TRUE : FALSE));
          fl_value_set_string_take(res_map, "requiresRestart", fl_value_new_bool(FALSE));
          fl_value_set_string_take(res_map, "canOpenSettings", fl_value_new_bool(FALSE));
          fl_value_set_string_take(res_map, "platform", fl_value_new_string("linux"));
          fl_value_set_string_take(res_map, "sessionType", fl_value_new_string("wayland"));
          if (!ok) {
            fl_value_set_string_take(res_map, "errorCode", fl_value_new_string("LINUX_PORTAL_UNAVAILABLE"));
            fl_value_set_string_take(res_map, "missingPackages", MissingPackagesToFlList(avail.missing_packages));
            fl_value_set_string_take(res_map, "installCommand", fl_value_new_string(avail.install_command.c_str()));
            fl_value_set_string_take(res_map, "detail", fl_value_new_string(avail.detail.c_str()));
            if (emit_missing) EmitPortalMissingEvent(c, avail);
          }
          g_autoptr(FlMethodResponse) res = FL_METHOD_RESPONSE(fl_method_success_response_new(res_map));
          fl_method_call_respond(held_call, res, nullptr);
        }
        g_object_unref(held_call);
      });
}

void HandleStartWayland(LinuxScreenShareChannel* c, FlMethodCall* call, FlValue* args) {
  StopActiveCapture(c, "user_stopped", false);
  const int fps = static_cast<int>(std::clamp<int64_t>(ArgInt(args, "targetFps", ArgInt(args, "maxFps", 12)), 5, 15));
  const int64_t bitrate = std::clamp<int64_t>(ArgInt(args, "targetBitrateKbps", ArgInt(args, "maxBitrateKbps", 450)), 200, 800);
  FlMethodCall* held_call = FL_METHOD_CALL(g_object_ref(call));

  c->wayland_portal.StartAsync(
      c->dbus,
      [c, held_call, fps, bitrate](const WaylandStreamInfo& stream) {
        if (!c->disposed) {
          auto [tw, th] = linux_gpu_texture_pool_clamp_aspect(stream.width, stream.height);
          auto tid = linux_gpu_texture_pool_allocate(c->texture_pool, tw, th);
          if (!tid) {
            g_autoptr(FlMethodResponse) err = FL_METHOD_RESPONSE(
                fl_method_error_response_new("TEXTURE_POOL_EXHAUSTED", "GPU texture pool exhausted", nullptr));
            fl_method_call_respond(held_call, err, nullptr);
          } else {
            c->active_texture_id = *tid;
            c->active_source_id = "wayland:pipewire:" + std::to_string(stream.pipewire_node_id);
            EmitStartedEvent(c, c->active_source_id, "Wayland ScreenCast", *tid, tw, th, 100);
            g_autoptr(FlValue) map = BuildStartSuccessMap(
                c->active_source_id, "Wayland ScreenCast", *tid, tw, th, 100, fps, bitrate);
            fl_value_set_string_take(map, "pipewireNodeId", fl_value_new_int(stream.pipewire_node_id));
            g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(map));
            fl_method_call_respond(held_call, ok, nullptr);
          }
        }
        g_object_unref(held_call);
      },
      [c, held_call]() {
        if (!c->disposed) {
          g_autoptr(FlValue) ev = fl_value_new_map();
          fl_value_set_string_take(ev, "type", fl_value_new_string("portal_canceled"));
          fl_value_set_string_take(ev, "reason", fl_value_new_string("user_canceled"));
          EmitEvent(c, ev);
          g_autoptr(FlValue) map = fl_value_new_map();
          fl_value_set_string_take(map, "canceled", fl_value_new_bool(TRUE));
          fl_value_set_string_take(map, "reason", fl_value_new_string("portal_canceled"));
          g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(map));
          fl_method_call_respond(held_call, ok, nullptr);
        }
        g_object_unref(held_call);
      },
      [c, held_call](const WaylandPortalAvailability& avail) {
        if (!c->disposed) {
          EmitPortalMissingEvent(c, avail);
          g_autoptr(FlValue) details = BuildPortalUnavailableDetails(avail);
          g_autoptr(FlMethodResponse) err = FL_METHOD_RESPONSE(fl_method_error_response_new(
              "LINUX_PORTAL_UNAVAILABLE", "xdg-desktop-portal or PipeWire unavailable", details));
          fl_method_call_respond(held_call, err, nullptr);
        }
        g_object_unref(held_call);
      },
      [c](const std::string& reason) { StopActiveCapture(c, reason.c_str(), true); });
}

void HandleStartX11(LinuxScreenShareChannel* c, FlMethodCall* call, FlValue* args) {
  auto sources = X11SourceCapture::EnumerateSources(c->window);
  if (sources.empty()) {
    g_autoptr(FlMethodResponse) err = FL_METHOD_RESPONSE(
        fl_method_error_response_new("SOURCE_UNAVAILABLE", "No X11 display or window available", nullptr));
    fl_method_call_respond(call, err, nullptr);
    return;
  }
  const std::string req_id = ArgStr(args, "sourceId", ArgStr(args, "id", ""));
  const X11SourceInfo* chosen = &sources.front();
  for (const auto& s : sources) {
    if ((!req_id.empty() && s.id == req_id) || (req_id.empty() && s.is_primary)) { chosen = &s; break; }
  }
  StopActiveCapture(c, "user_stopped", false);
  const int fps = static_cast<int>(std::clamp<int64_t>(ArgInt(args, "targetFps", ArgInt(args, "maxFps", 12)), 5, 15));
  const int64_t bitrate = std::clamp<int64_t>(ArgInt(args, "targetBitrateKbps", ArgInt(args, "maxBitrateKbps", 450)), 200, 800);
  auto [tw, th] = linux_gpu_texture_pool_clamp_aspect(
      ArgInt(args, "width", chosen->width), ArgInt(args, "height", chosen->height));
  auto tid = linux_gpu_texture_pool_allocate(c->texture_pool, tw, th);
  if (!tid) {
    g_autoptr(FlMethodResponse) err = FL_METHOD_RESPONSE(
        fl_method_error_response_new("TEXTURE_POOL_EXHAUSTED", "GPU texture pool exhausted", nullptr));
    fl_method_call_respond(call, err, nullptr);
    return;
  }
  c->active_texture_id = *tid;
  c->active_source_id = chosen->id;
  c->x11_capture.Start(*chosen, fps, c->texture_pool, *tid,
                       [c](const char* reason) { StopActiveCapture(c, reason, true); });

  EmitStartedEvent(c, chosen->id, chosen->title, *tid, tw, th, chosen->dpi_scale_percent);
  g_autoptr(FlValue) map = BuildStartSuccessMap(
      chosen->id, chosen->title, *tid, tw, th, chosen->dpi_scale_percent, fps, bitrate);
  g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(map));
  fl_method_call_respond(call, ok, nullptr);
}

void HandleMethodCall(FlMethodChannel*, FlMethodCall* call, gpointer user_data) {
  auto* c = static_cast<LinuxScreenShareChannel*>(user_data);
  const std::string method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  const bool wayland = WaylandPortalScreenCast::IsWaylandSession(c->window);

  if (method == "preflightPermission" || method == "checkMacosScreenCaptureAccess" ||
      method == "requestPermission") {
    if (wayland) { HandleWaylandPreflight(c, call, method == "requestPermission"); return; }
    g_autoptr(FlValue) map = fl_value_new_map();
    fl_value_set_string_take(map, "granted", fl_value_new_bool(TRUE));
    fl_value_set_string_take(map, "requiresRestart", fl_value_new_bool(FALSE));
    fl_value_set_string_take(map, "platform", fl_value_new_string("linux"));
    fl_value_set_string_take(map, "sessionType", fl_value_new_string("x11"));
    g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(map));
    fl_method_call_respond(call, ok, nullptr);
  } else if (method == "openSystemSettings" || method == "openMacosScreenCaptureSettings" ||
             method == "restartApp") {
    g_autoptr(FlValue) val = fl_value_new_bool(FALSE);
    g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
    fl_method_call_respond(call, ok, nullptr);
  } else if (method == "listSources") {
    if (wayland) {
      FlMethodCall* held = FL_METHOD_CALL(g_object_ref(call));
      WaylandPortalScreenCast::CheckAvailabilityAsync(c->dbus, [c, held](const WaylandPortalAvailability& avail) {
        if (!c->disposed) {
          if (!avail.portal_available || !avail.pipewire_available) {
            EmitPortalMissingEvent(c, avail);
            g_autoptr(FlValue) details = BuildPortalUnavailableDetails(avail);
            g_autoptr(FlMethodResponse) err = FL_METHOD_RESPONSE(fl_method_error_response_new(
                "LINUX_PORTAL_UNAVAILABLE", "xdg-desktop-portal or PipeWire unavailable", details));
            fl_method_call_respond(held, err, nullptr);
          } else {
            g_autoptr(FlValue) empty = fl_value_new_list();
            g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(empty));
            fl_method_call_respond(held, ok, nullptr);
          }
        }
        g_object_unref(held);
      });
      return;
    }
    g_autoptr(FlValue) list = fl_value_new_list();
    for (const auto& s : X11SourceCapture::EnumerateSources(c->window)) {
      fl_value_append_take(list, BuildSourceMap(s));
    }
    g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(list));
    fl_method_call_respond(call, ok, nullptr);
  } else if (method == "startScreenShare") {
    if (wayland) HandleStartWayland(c, call, args);
    else HandleStartX11(c, call, args);
  } else if (method == "stopScreenShare") {
    const bool had_active = c->active_texture_id.has_value() || !c->active_source_id.empty();
    StopActiveCapture(c, "user_stopped", had_active);
    g_autoptr(FlValue) val = fl_value_new_bool(TRUE);
    g_autoptr(FlMethodResponse) ok = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
    fl_method_call_respond(call, ok, nullptr);
  } else {
    g_autoptr(FlMethodResponse) not_impl = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
    fl_method_call_respond(call, not_impl, nullptr);
  }
}

FlMethodErrorResponse* OnEventsListen(FlEventChannel*, FlValue*, gpointer user_data) {
  static_cast<LinuxScreenShareChannel*>(user_data)->events_listening = true;
  return nullptr;
}

FlMethodErrorResponse* OnEventsCancel(FlEventChannel*, FlValue*, gpointer user_data) {
  static_cast<LinuxScreenShareChannel*>(user_data)->events_listening = false;
  return nullptr;
}

}  // namespace

LinuxScreenShareChannel* linux_screen_share_channel_new(
    FlBinaryMessenger* messenger,
    LinuxGpuTexturePool* texture_pool,
    GDBusConnection* dbus,
    GtkWindow* window) {
  auto* c = new LinuxScreenShareChannel();
  c->texture_pool = texture_pool;
  c->dbus = dbus != nullptr ? G_DBUS_CONNECTION(g_object_ref(dbus)) : nullptr;
  c->window = window;

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  c->method_channel = fl_method_channel_new(messenger, "chat.videocall/screen_share", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(c->method_channel, HandleMethodCall, c, nullptr);

  c->event_channel = fl_event_channel_new(messenger, "chat.videocall/screen_share_events", FL_METHOD_CODEC(codec));
  fl_event_channel_set_stream_handlers(c->event_channel, OnEventsListen, OnEventsCancel, c, nullptr);
  return c;
}

void linux_screen_share_channel_dispose(LinuxScreenShareChannel* c) {
  if (c == nullptr) return;
  c->disposed = true;
  StopActiveCapture(c, "user_stopped", false);
  g_clear_object(&c->dbus);
  g_clear_object(&c->method_channel);
  g_clear_object(&c->event_channel);
  delete c;
}
