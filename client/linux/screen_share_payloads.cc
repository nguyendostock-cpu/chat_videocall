#include "screen_share_payloads.h"

namespace linux_screen_share {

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
  for (const auto& p : pkgs) fl_value_append_take(list, fl_value_new_string(p.c_str()));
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

FlValue* BuildWaylandPreflightMap(const WaylandPortalAvailability& avail, bool ok) {
  FlValue* map = fl_value_new_map();
  fl_value_set_string_take(map, "granted", fl_value_new_bool(ok ? TRUE : FALSE));
  fl_value_set_string_take(map, "requiresRestart", fl_value_new_bool(FALSE));
  fl_value_set_string_take(map, "canOpenSettings", fl_value_new_bool(FALSE));
  fl_value_set_string_take(map, "platform", fl_value_new_string("linux"));
  fl_value_set_string_take(map, "sessionType", fl_value_new_string("wayland"));
  if (!ok) {
    fl_value_set_string_take(map, "errorCode", fl_value_new_string("LINUX_PORTAL_UNAVAILABLE"));
    fl_value_set_string_take(map, "missingPackages", MissingPackagesToFlList(avail.missing_packages));
    fl_value_set_string_take(map, "installCommand", fl_value_new_string(avail.install_command.c_str()));
    fl_value_set_string_take(map, "detail", fl_value_new_string(avail.detail.c_str()));
  }
  return map;
}

FlValue* BuildX11PreflightMap() {
  FlValue* map = fl_value_new_map();
  fl_value_set_string_take(map, "granted", fl_value_new_bool(TRUE));
  fl_value_set_string_take(map, "requiresRestart", fl_value_new_bool(FALSE));
  fl_value_set_string_take(map, "platform", fl_value_new_string("linux"));
  fl_value_set_string_take(map, "sessionType", fl_value_new_string("x11"));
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

FlValue* BuildStartedEventMap(const std::string& sid, const std::string& title,
                              int64_t tid, uint32_t w, uint32_t h, int dpi_pct) {
  FlValue* ev = fl_value_new_map();
  fl_value_set_string_take(ev, "type", fl_value_new_string("screen_share_started"));
  fl_value_set_string_take(ev, "sourceId", fl_value_new_string(sid.c_str()));
  fl_value_set_string_take(ev, "title", fl_value_new_string(title.c_str()));
  fl_value_set_string_take(ev, "textureId", fl_value_new_int(tid));
  fl_value_set_string_take(ev, "width", fl_value_new_int(w));
  fl_value_set_string_take(ev, "height", fl_value_new_int(h));
  fl_value_set_string_take(ev, "dpiScalePercent", fl_value_new_int(dpi_pct));
  return ev;
}

FlValue* BuildStoppedEventMap(const char* reason, const std::string& sid,
                              std::optional<int64_t> tid) {
  FlValue* ev = fl_value_new_map();
  fl_value_set_string_take(ev, "type", fl_value_new_string("screen_share_stopped"));
  fl_value_set_string_take(ev, "reason", fl_value_new_string(reason));
  if (!sid.empty()) fl_value_set_string_take(ev, "sourceId", fl_value_new_string(sid.c_str()));
  if (tid) fl_value_set_string_take(ev, "textureId", fl_value_new_int(*tid));
  return ev;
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

}  // namespace linux_screen_share
