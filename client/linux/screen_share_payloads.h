#ifndef CLIENT_LINUX_SCREEN_SHARE_PAYLOADS_H_
#define CLIENT_LINUX_SCREEN_SHARE_PAYLOADS_H_

#include <flutter_linux/flutter_linux.h>

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "wayland_portal_screencast.h"
#include "x11_source_capture.h"

namespace linux_screen_share {

std::string ArgStr(FlValue* args, const char* key, const std::string& fb);
int64_t ArgInt(FlValue* args, const char* key, int64_t fb);

FlValue* MissingPackagesToFlList(const std::vector<std::string>& pkgs);
FlValue* BuildPortalUnavailableDetails(const WaylandPortalAvailability& avail);
FlValue* BuildWaylandPreflightMap(const WaylandPortalAvailability& avail, bool ok);
FlValue* BuildX11PreflightMap();
FlValue* BuildSourceMap(const X11SourceInfo& s);

FlValue* BuildStartedEventMap(const std::string& sid, const std::string& title,
                              int64_t tid, uint32_t w, uint32_t h, int dpi_pct);
FlValue* BuildStoppedEventMap(const char* reason, const std::string& sid,
                              std::optional<int64_t> tid);
FlValue* BuildStartSuccessMap(const std::string& sid, const std::string& title,
                              int64_t tid, uint32_t w, uint32_t h,
                              int dpi_pct, int fps, int64_t bitrate);

}  // namespace linux_screen_share

#endif  // CLIENT_LINUX_SCREEN_SHARE_PAYLOADS_H_
