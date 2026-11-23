#ifndef CLIENT_LINUX_WAYLAND_PORTAL_SCREENCAST_H_
#define CLIENT_LINUX_WAYLAND_PORTAL_SCREENCAST_H_

#include <gio/gio.h>
#include <gtk/gtk.h>

#include <atomic>
#include <cstdint>
#include <functional>
#include <memory>
#include <string>
#include <vector>

struct WaylandPortalAvailability {
  bool portal_available = false;
  bool pipewire_available = false;
  std::vector<std::string> missing_packages;
  std::string install_command;
  std::string detail;
};

struct WaylandStreamInfo {
  uint32_t pipewire_node_id = 0;
  int width = 1920;
  int height = 1080;
};

// Pure GIO GDBus async client for org.freedesktop.portal.ScreenCast on Wayland.
// Policy (HRK-02): NEVER links or bundles libpipewire, libspa, or xdg-desktop-portal.
class WaylandPortalScreenCast {
 public:
  WaylandPortalScreenCast() = default;
  ~WaylandPortalScreenCast();

  WaylandPortalScreenCast(const WaylandPortalScreenCast&) = delete;
  WaylandPortalScreenCast& operator=(const WaylandPortalScreenCast&) = delete;

  static bool IsWaylandSession(GtkWindow* window);
  static bool IsPipeWireRuntimePresent();
  static void CheckAvailabilityAsync(
      GDBusConnection* dbus,
      std::function<void(const WaylandPortalAvailability&)> callback);

  void StartAsync(
      GDBusConnection* dbus,
      std::function<void(const WaylandStreamInfo&)> on_started,
      std::function<void()> on_canceled,
      std::function<void(const WaylandPortalAvailability&)> on_unavailable,
      std::function<void(const std::string&)> on_session_closed);

  void Close();

 private:
  struct RequestFlow;

  static bool IsFlowActive(const std::shared_ptr<RequestFlow>& f);
  static void OnPortalCallReply(GObject* source, GAsyncResult* res, gpointer user_data);
  static void SubscribeRequestResponse(const std::shared_ptr<RequestFlow>& flow,
                                       const std::string& token,
                                       GDBusSignalCallback callback);
  static void OnCreateSessionResponse(GDBusConnection* conn, const gchar*, const gchar*,
                                      const gchar*, const gchar*, GVariant* parameters,
                                      gpointer user_data);
  static void OnSelectSourcesResponse(GDBusConnection* conn, const gchar*, const gchar*,
                                      const gchar*, const gchar*, GVariant* parameters,
                                      gpointer user_data);
  static void OnStartResponse(GDBusConnection* conn, const gchar*, const gchar*,
                              const gchar*, const gchar*, GVariant* parameters,
                              gpointer user_data);
  static void OnSessionClosedSignal(GDBusConnection*, const gchar*, const gchar*,
                                    const gchar*, const gchar*, GVariant*, gpointer user_data);

  void UnsubscribeRequestSignal();
  void CloseRemoteSession();

  std::shared_ptr<std::atomic<bool>> alive_ = std::make_shared<std::atomic<bool>>(true);
  GDBusConnection* dbus_ = nullptr;
  std::string session_handle_;
  guint request_sub_id_ = 0;
  guint session_closed_sub_id_ = 0;
  uint64_t active_generation_ = 0;
  std::function<void(const std::string&)> on_session_closed_;
};

#endif  // CLIENT_LINUX_WAYLAND_PORTAL_SCREENCAST_H_
