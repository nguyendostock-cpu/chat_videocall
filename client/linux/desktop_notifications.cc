#include "desktop_notifications.h"

#include <atomic>
#include <cstdint>
#include <memory>
#include <string>
#include <unordered_map>

#if defined(GDK_WINDOWING_WAYLAND) && defined(__has_include)
#if __has_include(<gdk/gdkwayland.h>)
#include <gdk/gdkwayland.h>
#define CHAT_HAS_GDK_WAYLAND 1
#endif
#endif

namespace {

constexpr const char* kNotifyBusName = "org.freedesktop.Notifications";
constexpr const char* kNotifyObjectPath = "/org/freedesktop/Notifications";
constexpr const char* kNotifyInterface = "org.freedesktop.Notifications";
constexpr const char* kDesktopEntry = "com.chatvideocall.client";
constexpr guint kDbusTimeoutMs = 5000;

struct NotificationRecord {
  std::string id;
  std::string conversation_id;
  bool is_call = false;
  std::string activation_token;
};

const char* LookupStringArg(FlValue* args, const char* key, const char* fallback) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return fallback;
  FlValue* val = fl_value_lookup_string(args, key);
  return (val && fl_value_get_type(val) == FL_VALUE_TYPE_STRING) ? fl_value_get_string(val) : fallback;
}

bool LookupBoolArg(FlValue* args, const char* key, bool fallback) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return fallback;
  FlValue* val = fl_value_lookup_string(args, key);
  return (val && fl_value_get_type(val) == FL_VALUE_TYPE_BOOL) ? fl_value_get_bool(val) : fallback;
}

}  // namespace

struct _LinuxDesktopNotifications {
  std::shared_ptr<std::atomic<bool>> alive = std::make_shared<std::atomic<bool>>(true);
  GtkWindow* window = nullptr;
  GDBusConnection* dbus = nullptr;
  FlMethodChannel* notify_channel = nullptr;
  FlEventChannel* notify_event_channel = nullptr;
  guint action_sub_id = 0, token_sub_id = 0, closed_sub_id = 0;
  bool events_listening = false;
  std::unordered_map<uint32_t, NotificationRecord> active_notifications;
  std::unordered_map<std::string, uint32_t> id_to_dbus_id;
};

namespace {

void TriggerUrgencyFallback(LinuxDesktopNotifications* n) {
  if (!n || !n->window) return;
  gtk_window_set_urgency_hint(n->window, TRUE);
  if (GdkDisplay* display = gdk_display_get_default()) gdk_display_beep(display);
}

void ActivateWindowWithToken(LinuxDesktopNotifications* n, const char* token) {
  if (!n || !n->window) return;
  const char* effective_token =
      (token != nullptr && token[0] != '\0') ? token : g_getenv("XDG_ACTIVATION_TOKEN");
#if defined(CHAT_HAS_GDK_WAYLAND)
  GdkDisplay* display = gtk_widget_get_display(GTK_WIDGET(n->window));
  if (display && GDK_IS_WAYLAND_DISPLAY(display) && effective_token && effective_token[0] != '\0') {
    g_setenv("XDG_ACTIVATION_TOKEN", effective_token, TRUE);
  }
#else
  (void)effective_token;
#endif
  gtk_window_set_urgency_hint(n->window, FALSE);
  gtk_window_deiconify(n->window);
  gtk_window_present_with_time(n->window, GDK_CURRENT_TIME);
}

void EmitNotifyEvent(LinuxDesktopNotifications* n, FlValue* payload) {
  if (!n || !n->events_listening || !n->notify_event_channel) return;
  g_autoptr(GError) error = nullptr;
  fl_event_channel_send(n->notify_event_channel, payload, nullptr, &error);
}

void OnDbusActivationToken(GDBusConnection*, const gchar*, const gchar*,
                           const gchar*, const gchar*, GVariant* parameters, gpointer user_data) {
  auto* n = static_cast<LinuxDesktopNotifications*>(user_data);
  guint32 notif_id = 0;
  const gchar* token = nullptr;
  g_variant_get(parameters, "(u&s)", &notif_id, &token);
  auto it = n->active_notifications.find(notif_id);
  if (it != n->active_notifications.end() && token != nullptr) it->second.activation_token = token;
}

void OnDbusActionInvoked(GDBusConnection*, const gchar*, const gchar*,
                         const gchar*, const gchar*, GVariant* parameters, gpointer user_data) {
  auto* n = static_cast<LinuxDesktopNotifications*>(user_data);
  guint32 notif_id = 0;
  const gchar* action_key = nullptr;
  g_variant_get(parameters, "(u&s)", &notif_id, &action_key);
  auto it = n->active_notifications.find(notif_id);
  if (it == n->active_notifications.end()) return;
  const NotificationRecord rec = it->second;
  const std::string action = action_key != nullptr ? action_key : "";

  g_autoptr(FlValue) event = fl_value_new_map();
  if (rec.is_call && action == "accept") {
    ActivateWindowWithToken(n, rec.activation_token.c_str());
    fl_value_set_string_take(event, "type", fl_value_new_string("call_accepted"));
    fl_value_set_string_take(event, "callId", fl_value_new_string(rec.id.c_str()));
  } else if (rec.is_call && action == "decline") {
    if (n->window) gtk_window_set_urgency_hint(n->window, FALSE);
    fl_value_set_string_take(event, "type", fl_value_new_string("call_declined"));
    fl_value_set_string_take(event, "callId", fl_value_new_string(rec.id.c_str()));
  } else {
    ActivateWindowWithToken(n, rec.activation_token.c_str());
    fl_value_set_string_take(event, "type", fl_value_new_string("notification_clicked"));
    fl_value_set_string_take(event, "notificationId", fl_value_new_string(rec.id.c_str()));
  }
  if (!rec.conversation_id.empty()) fl_value_set_string_take(event, "conversationId", fl_value_new_string(rec.conversation_id.c_str()));
  if (!rec.activation_token.empty()) fl_value_set_string_take(event, "activationToken", fl_value_new_string(rec.activation_token.c_str()));
  EmitNotifyEvent(n, event);
}

void OnDbusNotificationClosed(GDBusConnection*, const gchar*, const gchar*,
                              const gchar*, const gchar*, GVariant* parameters, gpointer user_data) {
  auto* n = static_cast<LinuxDesktopNotifications*>(user_data);
  guint32 notif_id = 0, reason = 0;
  g_variant_get(parameters, "(uu)", &notif_id, &reason);
  auto it = n->active_notifications.find(notif_id);
  if (it == n->active_notifications.end()) return;
  const std::string logical_id = it->second.id;
  n->id_to_dbus_id.erase(logical_id);
  n->active_notifications.erase(it);

  g_autoptr(FlValue) event = fl_value_new_map();
  fl_value_set_string_take(event, "type", fl_value_new_string("notification_closed"));
  fl_value_set_string_take(event, "notificationId", fl_value_new_string(logical_id.c_str()));
  EmitNotifyEvent(n, event);
}

struct PendingNotifyContext {
  std::shared_ptr<std::atomic<bool>> alive;
  LinuxDesktopNotifications* owner;
  NotificationRecord record;
};

void OnDbusNotifyFinished(GObject* source, GAsyncResult* res, gpointer user_data) {
  std::unique_ptr<PendingNotifyContext> ctx(static_cast<PendingNotifyContext*>(user_data));
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) reply = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &error);
  if (!ctx->alive || !ctx->alive->load(std::memory_order_acquire)) return;
  if (error != nullptr || reply == nullptr) { TriggerUrgencyFallback(ctx->owner); return; }
  guint32 notif_id = 0;
  g_variant_get(reply, "(u)", &notif_id);
  if (notif_id > 0) {
    ctx->owner->id_to_dbus_id[ctx->record.id] = notif_id;
    ctx->owner->active_notifications[notif_id] = std::move(ctx->record);
  }
}

bool SendDbusNotification(LinuxDesktopNotifications* n, const NotificationRecord& record,
                          const char* title, const char* body) {
  if (!n->dbus) { TriggerUrgencyFallback(n); return false; }

  GVariantBuilder actions_builder;
  g_variant_builder_init(&actions_builder, G_VARIANT_TYPE("as"));
  if (record.is_call) {
    g_variant_builder_add(&actions_builder, "s", "accept");
    g_variant_builder_add(&actions_builder, "s", "Accept");
    g_variant_builder_add(&actions_builder, "s", "decline");
    g_variant_builder_add(&actions_builder, "s", "Decline");
  } else {
    g_variant_builder_add(&actions_builder, "s", "default");
    g_variant_builder_add(&actions_builder, "s", "Open");
  }

  GVariantBuilder hints_builder;
  g_variant_builder_init(&hints_builder, G_VARIANT_TYPE("a{sv}"));
  g_variant_builder_add(&hints_builder, "{sv}", "urgency", g_variant_new_byte(record.is_call ? 2 : 1));
  g_variant_builder_add(&hints_builder, "{sv}", "desktop-entry", g_variant_new_string(kDesktopEntry));
  g_variant_builder_add(&hints_builder, "{sv}", "category",
                        g_variant_new_string(record.is_call ? "call.incoming" : "im.received"));

  auto* ctx = new PendingNotifyContext{n->alive, n, record};
  const int32_t expire_ms = record.is_call ? 45000 : 7000;
  g_dbus_connection_call(
      n->dbus, kNotifyBusName, kNotifyObjectPath, kNotifyInterface, "Notify",
      g_variant_new("(susssasa{sv}i)", "Chat & Video Call", static_cast<guint32>(0),
                    record.is_call ? "call-start" : "mail-message-new", title, body,
                    &actions_builder, &hints_builder, expire_ms),
      G_VARIANT_TYPE("(u)"), G_DBUS_CALL_FLAGS_NONE, static_cast<gint>(kDbusTimeoutMs),
      nullptr, OnDbusNotifyFinished, ctx);
  return true;
}

void CloseDbusNotification(LinuxDesktopNotifications* n, const std::string& logical_id) {
  auto it = n->id_to_dbus_id.find(logical_id);
  if (it == n->id_to_dbus_id.end()) return;
  const guint32 dbus_id = it->second;
  n->id_to_dbus_id.erase(it);
  n->active_notifications.erase(dbus_id);
  if (n->dbus != nullptr) {
    g_dbus_connection_call(
        n->dbus, kNotifyBusName, kNotifyObjectPath, kNotifyInterface,
        "CloseNotification", g_variant_new("(u)", dbus_id), nullptr,
        G_DBUS_CALL_FLAGS_NONE, static_cast<gint>(kDbusTimeoutMs), nullptr, nullptr, nullptr);
  }
}

void HandleNotifyMethod(FlMethodChannel*, FlMethodCall* method_call, gpointer user_data) {
  auto* n = static_cast<LinuxDesktopNotifications*>(user_data);
  const std::string method = fl_method_call_get_name(method_call);
  FlValue* args = fl_method_call_get_args(method_call);
  g_autoptr(FlMethodResponse) response = nullptr;

  if (method == "showIncomingCallNotification") {
    NotificationRecord rec{LookupStringArg(args, "callId", "incoming-call"), LookupStringArg(args, "conversationId", ""), true, ""};
    const char* caller = LookupStringArg(args, "callerName", "Incoming Call");
    const char* body = LookupStringArg(args, "body", LookupBoolArg(args, "hasVideo", false) ? "Incoming video call" : "Incoming voice call");
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(SendDbusNotification(n, rec, LookupStringArg(args, "title", caller), body))));
  } else if (method == "showMessageNotification") {
    NotificationRecord rec{LookupStringArg(args, "notificationId", "message"), LookupStringArg(args, "conversationId", ""), false, ""};
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(SendDbusNotification(n, rec, LookupStringArg(args, "title", "New Message"), LookupStringArg(args, "body", "")))));
  } else if (method == "dismissNotification") {
    const char* id = LookupStringArg(args, "callId", LookupStringArg(args, "notificationId", ""));
    if (id[0] != '\0') CloseDbusNotification(n, id);
    if (n->window) gtk_window_set_urgency_hint(n->window, FALSE);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "requestAttention") {
    TriggerUrgencyFallback(n);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "clearAttention") {
    if (n->window) gtk_window_set_urgency_hint(n->window, FALSE);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "activateWindow") {
    ActivateWindowWithToken(n, LookupStringArg(args, "activationToken", ""));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "requestNotificationPermission") {
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(method_call, response, nullptr);
}

FlMethodErrorResponse* OnNotifyEventsListen(FlEventChannel*, FlValue*, gpointer user_data) {
  static_cast<LinuxDesktopNotifications*>(user_data)->events_listening = true;
  return nullptr;
}

FlMethodErrorResponse* OnNotifyEventsCancel(FlEventChannel*, FlValue*, gpointer user_data) {
  static_cast<LinuxDesktopNotifications*>(user_data)->events_listening = false;
  return nullptr;
}

}  // namespace

LinuxDesktopNotifications* linux_desktop_notifications_new(
    FlBinaryMessenger* messenger, GDBusConnection* dbus, GtkWindow* window) {
  auto* n = new LinuxDesktopNotifications();
  n->window = window;
  n->dbus = dbus != nullptr ? G_DBUS_CONNECTION(g_object_ref(dbus)) : nullptr;

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  n->notify_channel = fl_method_channel_new(messenger, "chat.videocall/desktop_notify", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(n->notify_channel, HandleNotifyMethod, n, nullptr);
  n->notify_event_channel = fl_event_channel_new(messenger, "chat.videocall/desktop_notify_events", FL_METHOD_CODEC(codec));
  fl_event_channel_set_stream_handlers(n->notify_event_channel, OnNotifyEventsListen, OnNotifyEventsCancel, n, nullptr);

  if (n->dbus != nullptr) {
    n->action_sub_id = g_dbus_connection_signal_subscribe(
        n->dbus, kNotifyBusName, kNotifyInterface, "ActionInvoked",
        kNotifyObjectPath, nullptr, G_DBUS_SIGNAL_FLAGS_NONE, OnDbusActionInvoked, n, nullptr);
    n->token_sub_id = g_dbus_connection_signal_subscribe(
        n->dbus, kNotifyBusName, kNotifyInterface, "ActivationToken",
        kNotifyObjectPath, nullptr, G_DBUS_SIGNAL_FLAGS_NONE, OnDbusActivationToken, n, nullptr);
    n->closed_sub_id = g_dbus_connection_signal_subscribe(
        n->dbus, kNotifyBusName, kNotifyInterface, "NotificationClosed",
        kNotifyObjectPath, nullptr, G_DBUS_SIGNAL_FLAGS_NONE, OnDbusNotificationClosed, n, nullptr);
  }
  return n;
}

void linux_desktop_notifications_dispose(LinuxDesktopNotifications* n) {
  if (!n) return;
  n->alive->store(false, std::memory_order_release);
  if (n->dbus != nullptr) {
    if (n->action_sub_id != 0) g_dbus_connection_signal_unsubscribe(n->dbus, n->action_sub_id);
    if (n->token_sub_id != 0) g_dbus_connection_signal_unsubscribe(n->dbus, n->token_sub_id);
    if (n->closed_sub_id != 0) g_dbus_connection_signal_unsubscribe(n->dbus, n->closed_sub_id);
    g_clear_object(&n->dbus);
  }
  g_clear_object(&n->notify_channel);
  g_clear_object(&n->notify_event_channel);
  delete n;
}
