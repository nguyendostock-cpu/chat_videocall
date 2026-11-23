#include "wayland_portal_screencast.h"

#include <cstring>
#include <memory>

#if defined(GDK_WINDOWING_WAYLAND) && defined(__has_include)
#if __has_include(<gdk/gdkwayland.h>)
#include <gdk/gdkwayland.h>
#define CHAT_HAS_GDK_WAYLAND 1
#endif
#endif

namespace {

constexpr const char* kPortalBusName = "org.freedesktop.portal.Desktop";
constexpr const char* kPortalObjectPath = "/org/freedesktop/portal/desktop";
constexpr const char* kScreenCastIface = "org.freedesktop.portal.ScreenCast";
constexpr const char* kRequestIface = "org.freedesktop.portal.Request";
constexpr const char* kSessionIface = "org.freedesktop.portal.Session";
constexpr const char* kInstallCommand =
    "sudo apt install pipewire xdg-desktop-portal xdg-desktop-portal-gtk";

std::string MakeToken(const char* prefix, uint64_t seq) {
  return std::string(prefix) + "_" + std::to_string(seq);
}

std::string SanitizeSenderForPortalPath(const char* unique_name) {
  if (unique_name == nullptr) return "client";
  std::string out(unique_name);
  if (!out.empty() && out[0] == ':') out.erase(0, 1);
  for (char& ch : out) {
    if (ch == '.') ch = '_';
  }
  return out;
}

std::string BuildExpectedRequestPath(GDBusConnection* dbus, const std::string& token) {
  const char* unique = g_dbus_connection_get_unique_name(dbus);
  return "/org/freedesktop/portal/desktop/request/" +
         SanitizeSenderForPortalPath(unique) + "/" + token;
}

WaylandPortalAvailability BuildUnavailableInfo(bool portal_ok, bool pipewire_ok, const std::string& detail) {
  WaylandPortalAvailability info;
  info.portal_available = portal_ok;
  info.pipewire_available = pipewire_ok;
  info.missing_packages = {"pipewire", "xdg-desktop-portal", "xdg-desktop-portal-gtk"};
  info.install_command = kInstallCommand;
  info.detail = detail;
  return info;
}

}  // namespace

struct WaylandPortalScreenCast::RequestFlow {
  std::shared_ptr<std::atomic<bool>> alive;
  WaylandPortalScreenCast* owner = nullptr;
  GDBusConnection* dbus = nullptr;
  uint64_t generation = 0;
  std::function<void(const WaylandStreamInfo&)> on_started;
  std::function<void()> on_canceled;
  std::function<void(const WaylandPortalAvailability&)> on_unavailable;
  std::function<void(const std::string&)> on_session_closed;
  std::string current_request_path;
};

bool WaylandPortalScreenCast::IsFlowActive(const std::shared_ptr<RequestFlow>& f) {
  return f != nullptr && f->alive != nullptr &&
         f->alive->load(std::memory_order_acquire) &&
         f->owner != nullptr &&
         f->owner->active_generation_ == f->generation;
}

void WaylandPortalScreenCast::OnPortalCallReply(
    GObject* source, GAsyncResult* res, gpointer user_data) {
  std::unique_ptr<std::shared_ptr<WaylandPortalScreenCast::RequestFlow>> holder(
      static_cast<std::shared_ptr<WaylandPortalScreenCast::RequestFlow>*>(user_data));
  auto f = *holder;
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) reply = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &error);
  if (error == nullptr || !IsFlowActive(f)) {
    return;
  }
  f->owner->Close();
  f->on_unavailable(BuildUnavailableInfo(false, WaylandPortalScreenCast::IsPipeWireRuntimePresent(),
                                         error->message != nullptr ? error->message : "Portal call failed"));
}

WaylandPortalScreenCast::~WaylandPortalScreenCast() {
  if (alive_ != nullptr) {
    alive_->store(false, std::memory_order_release);
  }
  Close();
}

bool WaylandPortalScreenCast::IsWaylandSession(GtkWindow* window) {
  GdkDisplay* display = window != nullptr
      ? gtk_widget_get_display(GTK_WIDGET(window))
      : gdk_display_get_default();
#if defined(CHAT_HAS_GDK_WAYLAND)
  if (display != nullptr && GDK_IS_WAYLAND_DISPLAY(display)) return true;
#endif
  const char* xdg_session = g_getenv("XDG_SESSION_TYPE");
  if (xdg_session != nullptr && g_ascii_strcasecmp(xdg_session, "wayland") == 0) return true;
  const char* wayland_disp = g_getenv("WAYLAND_DISPLAY");
  return wayland_disp != nullptr && wayland_disp[0] != '\0';
}

bool WaylandPortalScreenCast::IsPipeWireRuntimePresent() {
  const char* runtime_dir = g_get_user_runtime_dir();
  if (runtime_dir != nullptr) {
    g_autofree gchar* pw_sock = g_build_filename(runtime_dir, "pipewire-0", nullptr);
    if (g_file_test(pw_sock, G_FILE_TEST_EXISTS)) return true;
  }
  g_autofree gchar* pw_bin = g_find_program_in_path("pipewire");
  return pw_bin != nullptr;
}

void WaylandPortalScreenCast::CheckAvailabilityAsync(
    GDBusConnection* dbus,
    std::function<void(const WaylandPortalAvailability&)> callback) {
  const bool pipewire_ok = IsPipeWireRuntimePresent();
  if (dbus == nullptr) {
    callback(BuildUnavailableInfo(false, pipewire_ok, "D-Bus session bus unavailable"));
    return;
  }

  auto* cb_ptr = new std::function<void(const WaylandPortalAvailability&)>(std::move(callback));
  g_dbus_connection_call(
      dbus, kPortalBusName, kPortalObjectPath,
      "org.freedesktop.DBus.Properties", "Get",
      g_variant_new("(ss)", kScreenCastIface, "version"),
      G_VARIANT_TYPE("(v)"), G_DBUS_CALL_FLAGS_NONE, 3000, nullptr,
      [](GObject* source, GAsyncResult* res, gpointer user_data) {
        std::unique_ptr<std::function<void(const WaylandPortalAvailability&)>> cb(
            static_cast<std::function<void(const WaylandPortalAvailability&)>*>(user_data));
        g_autoptr(GError) error = nullptr;
        g_autoptr(GVariant) reply =
            g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &error);
        const bool portal_ok = (error == nullptr && reply != nullptr);
        const bool pw_ok = IsPipeWireRuntimePresent();
        if (portal_ok && pw_ok) {
          WaylandPortalAvailability ok;
          ok.portal_available = true;
          ok.pipewire_available = true;
          (*cb)(ok);
          return;
        }
        const std::string detail = !portal_ok
            ? (error != nullptr ? error->message : "org.freedesktop.portal.ScreenCast unavailable")
            : "PipeWire socket/service unavailable";
        (*cb)(BuildUnavailableInfo(portal_ok, pw_ok, detail));
      },
      cb_ptr);
}

void WaylandPortalScreenCast::StartAsync(
    GDBusConnection* dbus,
    std::function<void(const WaylandStreamInfo&)> on_started,
    std::function<void()> on_canceled,
    std::function<void(const WaylandPortalAvailability&)> on_unavailable,
    std::function<void(const std::string&)> on_session_closed) {
  Close();
  active_generation_ += 1;
  dbus_ = dbus;
  on_session_closed_ = std::move(on_session_closed);
  const uint64_t gen = active_generation_;

  auto flow = std::make_shared<RequestFlow>();
  flow->alive = alive_;
  flow->owner = this;
  flow->dbus = dbus;
  flow->generation = gen;
  flow->on_started = std::move(on_started);
  flow->on_canceled = std::move(on_canceled);
  flow->on_unavailable = std::move(on_unavailable);
  flow->on_session_closed = on_session_closed_;

  CheckAvailabilityAsync(dbus, [this, flow](const WaylandPortalAvailability& avail) {
    if (!IsFlowActive(flow)) return;
    if (!avail.portal_available || !avail.pipewire_available) {
      flow->on_unavailable(avail);
      return;
    }

    const std::string req_token = MakeToken("chat_req_create", flow->generation);
    const std::string sess_token = MakeToken("chat_sess", flow->generation);
    flow->current_request_path = BuildExpectedRequestPath(flow->dbus, req_token);

    auto* step1_ctx = new std::shared_ptr<RequestFlow>(flow);
    request_sub_id_ = g_dbus_connection_signal_subscribe(
        flow->dbus, kPortalBusName, kRequestIface, "Response",
        flow->current_request_path.c_str(), nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
        [](GDBusConnection* conn, const gchar*, const gchar*, const gchar*, const gchar*,
           GVariant* parameters, gpointer user_data) {
          auto* fp = static_cast<std::shared_ptr<RequestFlow>*>(user_data);
          auto f = *fp;
          if (!IsFlowActive(f)) return;
          f->owner->UnsubscribeRequestSignal();

          guint32 code = 2;
          g_autoptr(GVariant) results = nullptr;
          g_variant_get(parameters, "(u@a{sv})", &code, &results);
          const gchar* sess_handle = nullptr;
          if (code != 0 || results == nullptr ||
              !g_variant_lookup(results, "session_handle", "&s", &sess_handle) || sess_handle == nullptr) {
            f->owner->Close();
            f->on_canceled();
            return;
          }
          f->owner->session_handle_ = sess_handle;

          const std::string sel_token = MakeToken("chat_req_sel", f->generation);
          f->current_request_path = BuildExpectedRequestPath(conn, sel_token);
          auto* step2_ctx = new std::shared_ptr<RequestFlow>(f);
          f->owner->request_sub_id_ = g_dbus_connection_signal_subscribe(
              conn, kPortalBusName, kRequestIface, "Response",
              f->current_request_path.c_str(), nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
              [](GDBusConnection* conn2, const gchar*, const gchar*, const gchar*, const gchar*,
                 GVariant* params2, gpointer ud2) {
                auto* fp2 = static_cast<std::shared_ptr<RequestFlow>*>(ud2);
                auto f2 = *fp2;
                if (!IsFlowActive(f2)) return;
                f2->owner->UnsubscribeRequestSignal();

                guint32 code2 = 2;
                g_autoptr(GVariant) res2 = nullptr;
                g_variant_get(params2, "(u@a{sv})", &code2, &res2);
                if (code2 != 0) {
                  f2->owner->Close();
                  f2->on_canceled();
                  return;
                }

                const std::string start_token = MakeToken("chat_req_start", f2->generation);
                f2->current_request_path = BuildExpectedRequestPath(conn2, start_token);
                auto* step3_ctx = new std::shared_ptr<RequestFlow>(f2);
                f2->owner->request_sub_id_ = g_dbus_connection_signal_subscribe(
                    conn2, kPortalBusName, kRequestIface, "Response",
                    f2->current_request_path.c_str(), nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
                    [](GDBusConnection* conn3, const gchar*, const gchar*, const gchar*, const gchar*,
                       GVariant* params3, gpointer ud3) {
                      auto* fp3 = static_cast<std::shared_ptr<RequestFlow>*>(ud3);
                      auto f3 = *fp3;
                      if (!IsFlowActive(f3)) return;
                      f3->owner->UnsubscribeRequestSignal();

                      guint32 code3 = 2;
                      g_autoptr(GVariant) res3 = nullptr;
                      g_variant_get(params3, "(u@a{sv})", &code3, &res3);
                      if (code3 != 0 || res3 == nullptr) {
                        f3->owner->Close();
                        f3->on_canceled();
                        return;
                      }
                      WaylandStreamInfo stream_info;
                      g_autoptr(GVariantIter) streams_iter = nullptr;
                      if (g_variant_lookup(res3, "streams", "a(ua{sv})", &streams_iter) &&
                          streams_iter != nullptr) {
                        guint32 node_id = 0;
                        GVariant* props = nullptr;
                        if (g_variant_iter_next(streams_iter, "(u@a{sv})", &node_id, &props)) {
                          stream_info.pipewire_node_id = node_id;
                          if (props != nullptr) {
                            g_variant_lookup(props, "size", "(ii)",
                                             &stream_info.width, &stream_info.height);
                            g_variant_unref(props);
                          }
                        }
                      }
                      auto* closed_ctx = new std::shared_ptr<RequestFlow>(f3);
                      f3->owner->session_closed_sub_id_ = g_dbus_connection_signal_subscribe(
                          conn3, kPortalBusName, kSessionIface, "Closed",
                          f3->owner->session_handle_.c_str(), nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
                          [](GDBusConnection*, const gchar*, const gchar*, const gchar*, const gchar*,
                             GVariant*, gpointer udc) {
                            auto* fpc = static_cast<std::shared_ptr<RequestFlow>*>(udc);
                            auto fc = *fpc;
                            if (!IsFlowActive(fc)) return;
                            if (fc->on_session_closed) fc->on_session_closed("source_closed");
                          },
                          closed_ctx,
                          [](gpointer d) { delete static_cast<std::shared_ptr<RequestFlow>*>(d); });

                      f3->on_started(stream_info);
                    },
                    step3_ctx,
                    [](gpointer d) { delete static_cast<std::shared_ptr<RequestFlow>*>(d); });

                GVariantBuilder start_opts;
                g_variant_builder_init(&start_opts, G_VARIANT_TYPE("a{sv}"));
                g_variant_builder_add(&start_opts, "{sv}", "handle_token",
                                      g_variant_new_string(start_token.c_str()));
                g_dbus_connection_call(
                    conn2, kPortalBusName, kPortalObjectPath, kScreenCastIface, "Start",
                    g_variant_new("(osa{sv})", f2->owner->session_handle_.c_str(), "", &start_opts),
                    G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, 120000, nullptr,
                    OnPortalCallReply, new std::shared_ptr<RequestFlow>(f2));
              },
              step2_ctx,
              [](gpointer d) { delete static_cast<std::shared_ptr<RequestFlow>*>(d); });

          GVariantBuilder sel_opts;
          g_variant_builder_init(&sel_opts, G_VARIANT_TYPE("a{sv}"));
          g_variant_builder_add(&sel_opts, "{sv}", "handle_token",
                                g_variant_new_string(sel_token.c_str()));
          g_variant_builder_add(&sel_opts, "{sv}", "types", g_variant_new_uint32(3));
          g_variant_builder_add(&sel_opts, "{sv}", "multiple", g_variant_new_boolean(FALSE));
          g_variant_builder_add(&sel_opts, "{sv}", "cursor_mode", g_variant_new_uint32(2));
          g_dbus_connection_call(
              conn, kPortalBusName, kPortalObjectPath, kScreenCastIface, "SelectSources",
              g_variant_new("(oa{sv})", f->owner->session_handle_.c_str(), &sel_opts),
              G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, 10000, nullptr,
              OnPortalCallReply, new std::shared_ptr<RequestFlow>(f));
        },
        step1_ctx,
        [](gpointer d) { delete static_cast<std::shared_ptr<RequestFlow>*>(d); });

    GVariantBuilder opts;
    g_variant_builder_init(&opts, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&opts, "{sv}", "handle_token", g_variant_new_string(req_token.c_str()));
    g_variant_builder_add(&opts, "{sv}", "session_handle_token", g_variant_new_string(sess_token.c_str()));
    g_dbus_connection_call(
        flow->dbus, kPortalBusName, kPortalObjectPath, kScreenCastIface, "CreateSession",
        g_variant_new("(a{sv})", &opts), G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE,
        10000, nullptr, OnPortalCallReply, new std::shared_ptr<RequestFlow>(flow));
  });
}

void WaylandPortalScreenCast::UnsubscribeRequestSignal() {
  if (dbus_ != nullptr && request_sub_id_ != 0) {
    g_dbus_connection_signal_unsubscribe(dbus_, request_sub_id_);
    request_sub_id_ = 0;
  }
}

void WaylandPortalScreenCast::CloseRemoteSession() {
  if (dbus_ != nullptr && session_closed_sub_id_ != 0) {
    g_dbus_connection_signal_unsubscribe(dbus_, session_closed_sub_id_);
    session_closed_sub_id_ = 0;
  }
  if (dbus_ != nullptr && !session_handle_.empty()) {
    g_dbus_connection_call(
        dbus_, kPortalBusName, session_handle_.c_str(), kSessionIface, "Close",
        nullptr, nullptr, G_DBUS_CALL_FLAGS_NONE, 3000, nullptr, nullptr, nullptr);
  }
  session_handle_.clear();
}

void WaylandPortalScreenCast::Close() {
  active_generation_ += 1;
  UnsubscribeRequestSignal();
  CloseRemoteSession();
  on_session_closed_ = nullptr;
}
