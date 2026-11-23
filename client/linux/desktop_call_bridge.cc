#include "desktop_call_bridge.h"

#include <gio/gio.h>
#include <cstdint>
#include <memory>
#include <string>
#include <unordered_map>

#include "platform_media_channels.h"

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

const char* lookup_string_arg(FlValue* args, const char* key, const char* fallback) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return fallback;
  }
  FlValue* val = fl_value_lookup_string(args, key);
  if (val == nullptr || fl_value_get_type(val) != FL_VALUE_TYPE_STRING) {
    return fallback;
  }
  return fl_value_get_string(val);
}

bool lookup_bool_arg(FlValue* args, const char* key, bool fallback) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return fallback;
  }
  FlValue* val = fl_value_lookup_string(args, key);
  if (val == nullptr || fl_value_get_type(val) != FL_VALUE_TYPE_BOOL) {
    return fallback;
  }
  return fl_value_get_bool(val);
}

}  // namespace

struct _DesktopCallBridge {
  GtkWindow* window = nullptr;
  FlMethodChannel* notify_channel = nullptr;
  FlEventChannel* notify_event_channel = nullptr;
  LinuxPlatformMediaChannels* platform_media_channels = nullptr;
  GDBusConnection* dbus = nullptr;
  guint action_sub_id = 0;
  guint token_sub_id = 0;
  guint closed_sub_id = 0;
  bool events_listening = false;
  std::unordered_map<uint32_t, NotificationRecord> active_notifications;
  std::unordered_map<std::string, uint32_t> id_to_dbus_id;
};

namespace {

void trigger_urgency_fallback(DesktopCallBridge* bridge) {
  if (bridge == nullptr || bridge->window == nullptr) {
    return;
  }
  gtk_window_set_urgency_hint(bridge->window, TRUE);
  GdkDisplay* display = gdk_display_get_default();
  if (display != nullptr) {
    gdk_display_beep(display);
  }
}

void activate_window_with_token(DesktopCallBridge* bridge, const char* token) {
  if (bridge == nullptr || bridge->window == nullptr) {
    return;
  }
  const char* effective_token =
      (token != nullptr && token[0] != '\0') ? token : g_getenv("XDG_ACTIVATION_TOKEN");

#if defined(CHAT_HAS_GDK_WAYLAND)
  GdkDisplay* display = gtk_widget_get_display(GTK_WIDGET(bridge->window));
  if (display != nullptr && GDK_IS_WAYLAND_DISPLAY(display) &&
      effective_token != nullptr && effective_token[0] != '\0') {
    g_setenv("XDG_ACTIVATION_TOKEN", effective_token, TRUE);
  }
#else
  (void)effective_token;
#endif

  gtk_window_set_urgency_hint(bridge->window, FALSE);
  gtk_window_deiconify(bridge->window);
  gtk_window_present_with_time(bridge->window, GDK_CURRENT_TIME);
}

void emit_notify_event(DesktopCallBridge* bridge, FlValue* payload) {
  if (bridge == nullptr || !bridge->events_listening ||
      bridge->notify_event_channel == nullptr) {
    return;
  }
  g_autoptr(GError) error = nullptr;
  fl_event_channel_send(bridge->notify_event_channel, payload, nullptr, &error);
}

void on_dbus_activation_token(GDBusConnection*, const gchar*, const gchar*,
                              const gchar*, const gchar*, GVariant* parameters,
                              gpointer user_data) {
  auto* bridge = static_cast<DesktopCallBridge*>(user_data);
  guint32 notif_id = 0;
  const gchar* token = nullptr;
  g_variant_get(parameters, "(u&s)", &notif_id, &token);
  auto it = bridge->active_notifications.find(notif_id);
  if (it != bridge->active_notifications.end() && token != nullptr) {
    it->second.activation_token = token;
  }
}

void on_dbus_action_invoked(GDBusConnection*, const gchar*, const gchar*,
                            const gchar*, const gchar*, GVariant* parameters,
                            gpointer user_data) {
  auto* bridge = static_cast<DesktopCallBridge*>(user_data);
  guint32 notif_id = 0;
  const gchar* action_key = nullptr;
  g_variant_get(parameters, "(u&s)", &notif_id, &action_key);

  auto it = bridge->active_notifications.find(notif_id);
  if (it == bridge->active_notifications.end()) return;
  const NotificationRecord rec = it->second;
  const std::string action = action_key != nullptr ? action_key : "";

  g_autoptr(FlValue) event = fl_value_new_map();
  if (rec.is_call && action == "accept") {
    activate_window_with_token(bridge, rec.activation_token.c_str());
    fl_value_set_string_take(event, "type", fl_value_new_string("call_accepted"));
    fl_value_set_string_take(event, "callId", fl_value_new_string(rec.id.c_str()));
  } else if (rec.is_call && action == "decline") {
    gtk_window_set_urgency_hint(bridge->window, FALSE);
    fl_value_set_string_take(event, "type", fl_value_new_string("call_declined"));
    fl_value_set_string_take(event, "callId", fl_value_new_string(rec.id.c_str()));
  } else {
    activate_window_with_token(bridge, rec.activation_token.c_str());
    fl_value_set_string_take(event, "type", fl_value_new_string("notification_clicked"));
    fl_value_set_string_take(event, "notificationId", fl_value_new_string(rec.id.c_str()));
  }
  if (!rec.conversation_id.empty()) {
    fl_value_set_string_take(event, "conversationId", fl_value_new_string(rec.conversation_id.c_str()));
  }
  if (!rec.activation_token.empty()) {
    fl_value_set_string_take(event, "activationToken", fl_value_new_string(rec.activation_token.c_str()));
  }
  emit_notify_event(bridge, event);
}

void on_dbus_notification_closed(GDBusConnection*, const gchar*, const gchar*,
                                 const gchar*, const gchar*, GVariant* parameters,
                                 gpointer user_data) {
  auto* bridge = static_cast<DesktopCallBridge*>(user_data);
  guint32 notif_id = 0;
  guint32 reason = 0;
  g_variant_get(parameters, "(uu)", &notif_id, &reason);

  auto it = bridge->active_notifications.find(notif_id);
  if (it == bridge->active_notifications.end()) return;
  const std::string logical_id = it->second.id;
  bridge->id_to_dbus_id.erase(logical_id);
  bridge->active_notifications.erase(it);

  g_autoptr(FlValue) event = fl_value_new_map();
  fl_value_set_string_take(event, "type", fl_value_new_string("notification_closed"));
  fl_value_set_string_take(event, "notificationId", fl_value_new_string(logical_id.c_str()));
  emit_notify_event(bridge, event);
}

struct PendingNotifyContext {
  DesktopCallBridge* bridge;
  NotificationRecord record;
};

void on_dbus_notify_finished(GObject* source, GAsyncResult* res, gpointer user_data) {
  std::unique_ptr<PendingNotifyContext> ctx(static_cast<PendingNotifyContext*>(user_data));
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) reply =
      g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &error);
  if (error != nullptr || reply == nullptr) {
    // Missing org.freedesktop.Notifications daemon: safe visual + audible fallback.
    trigger_urgency_fallback(ctx->bridge);
    return;
  }
  guint32 notif_id = 0;
  g_variant_get(reply, "(u)", &notif_id);
  if (notif_id > 0) {
    ctx->bridge->id_to_dbus_id[ctx->record.id] = notif_id;
    ctx->bridge->active_notifications[notif_id] = std::move(ctx->record);
  }
}

bool send_dbus_notification(DesktopCallBridge* bridge,
                            const NotificationRecord& record,
                            const char* title,
                            const char* body) {
  if (bridge->dbus == nullptr) {
    trigger_urgency_fallback(bridge);
    return false;
  }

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
  g_variant_builder_add(&hints_builder, "{sv}", "urgency",
                        g_variant_new_byte(record.is_call ? 2 : 1));
  g_variant_builder_add(&hints_builder, "{sv}", "desktop-entry",
                        g_variant_new_string(kDesktopEntry));
  g_variant_builder_add(&hints_builder, "{sv}", "category",
                        g_variant_new_string(record.is_call ? "call.incoming" : "im.received"));

  auto* ctx = new PendingNotifyContext{bridge, record};
  const int32_t expire_ms = record.is_call ? 45000 : 7000;

  g_dbus_connection_call(
      bridge->dbus, kNotifyBusName, kNotifyObjectPath, kNotifyInterface, "Notify",
      g_variant_new("(susssasa{sv}i)", "Chat & Video Call", static_cast<guint32>(0),
                    record.is_call ? "call-start" : "mail-message-new", title, body,
                    &actions_builder, &hints_builder, expire_ms),
      G_VARIANT_TYPE("(u)"), G_DBUS_CALL_FLAGS_NONE, static_cast<gint>(kDbusTimeoutMs),
      nullptr, on_dbus_notify_finished, ctx);
  return true;
}

void close_dbus_notification(DesktopCallBridge* bridge, const std::string& logical_id) {
  auto it = bridge->id_to_dbus_id.find(logical_id);
  if (it == bridge->id_to_dbus_id.end()) {
    return;
  }
  const guint32 dbus_id = it->second;
  bridge->id_to_dbus_id.erase(it);
  bridge->active_notifications.erase(dbus_id);
  if (bridge->dbus != nullptr) {
    g_dbus_connection_call(
        bridge->dbus, kNotifyBusName, kNotifyObjectPath, kNotifyInterface,
        "CloseNotification", g_variant_new("(u)", dbus_id), nullptr,
        G_DBUS_CALL_FLAGS_NONE, static_cast<gint>(kDbusTimeoutMs),
        nullptr, nullptr, nullptr);
  }
}

void handle_notify_method(FlMethodChannel* /*channel*/,
                          FlMethodCall* method_call,
                          gpointer user_data) {
  auto* bridge = static_cast<DesktopCallBridge*>(user_data);
  const std::string method = fl_method_call_get_name(method_call);
  FlValue* args = fl_method_call_get_args(method_call);
  g_autoptr(FlMethodResponse) response = nullptr;

  if (method == "showIncomingCallNotification") {
    NotificationRecord rec;
    rec.id = lookup_string_arg(args, "callId", "incoming-call");
    rec.conversation_id = lookup_string_arg(args, "conversationId", "");
    rec.is_call = true;
    const char* caller = lookup_string_arg(args, "callerName", "Incoming Call");
    const char* title = lookup_string_arg(args, "title", caller);
    const bool has_video = lookup_bool_arg(args, "hasVideo", false);
    const char* body = lookup_string_arg(
        args, "body", has_video ? "Incoming video call" : "Incoming voice call");
    const bool ok = send_dbus_notification(bridge, rec, title, body);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(ok)));
  } else if (method == "showMessageNotification") {
    NotificationRecord rec;
    rec.id = lookup_string_arg(args, "notificationId", "message");
    rec.conversation_id = lookup_string_arg(args, "conversationId", "");
    rec.is_call = false;
    const char* title = lookup_string_arg(args, "title", "New Message");
    const char* body = lookup_string_arg(args, "body", "");
    const bool ok = send_dbus_notification(bridge, rec, title, body);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(ok)));
  } else if (method == "dismissNotification") {
    const char* id = lookup_string_arg(args, "callId",
                                       lookup_string_arg(args, "notificationId", ""));
    if (id[0] != '\0') {
      close_dbus_notification(bridge, id);
    }
    gtk_window_set_urgency_hint(bridge->window, FALSE);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "requestAttention") {
    trigger_urgency_fallback(bridge);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "clearAttention") {
    gtk_window_set_urgency_hint(bridge->window, FALSE);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "activateWindow") {
    activate_window_with_token(bridge, lookup_string_arg(args, "activationToken", ""));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else if (method == "requestNotificationPermission") {
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }

  fl_method_call_respond(method_call, response, nullptr);
}

FlMethodErrorResponse* on_notify_events_listen(FlEventChannel* /*channel*/,
                                               FlValue* /*args*/,
                                               gpointer user_data) {
  static_cast<DesktopCallBridge*>(user_data)->events_listening = true;
  return nullptr;
}

FlMethodErrorResponse* on_notify_events_cancel(FlEventChannel* /*channel*/,
                                               FlValue* /*args*/,
                                               gpointer user_data) {
  static_cast<DesktopCallBridge*>(user_data)->events_listening = false;
  return nullptr;
}

}  // namespace

DesktopCallBridge* desktop_call_bridge_new(FlBinaryMessenger* messenger,
                                           FlTextureRegistrar* texture_registrar,
                                           GtkWindow* window) {
  auto* bridge = new DesktopCallBridge();
  bridge->window = window;
  bridge->platform_media_channels =
      linux_platform_media_channels_new(messenger, texture_registrar);

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  bridge->notify_channel = fl_method_channel_new(
      messenger, "chat.videocall/desktop_notify", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      bridge->notify_channel, handle_notify_method, bridge, nullptr);

  bridge->notify_event_channel = fl_event_channel_new(
      messenger, "chat.videocall/desktop_notify_events", FL_METHOD_CODEC(codec));
  fl_event_channel_set_stream_handlers(
      bridge->notify_event_channel, on_notify_events_listen,
      on_notify_events_cancel, bridge, nullptr);

  g_autoptr(GError) error = nullptr;
  bridge->dbus = g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, &error);
  if (bridge->dbus != nullptr) {
    bridge->action_sub_id = g_dbus_connection_signal_subscribe(
        bridge->dbus, kNotifyBusName, kNotifyInterface, "ActionInvoked",
        kNotifyObjectPath, nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
        on_dbus_action_invoked, bridge, nullptr);
    bridge->token_sub_id = g_dbus_connection_signal_subscribe(
        bridge->dbus, kNotifyBusName, kNotifyInterface, "ActivationToken",
        kNotifyObjectPath, nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
        on_dbus_activation_token, bridge, nullptr);
    bridge->closed_sub_id = g_dbus_connection_signal_subscribe(
        bridge->dbus, kNotifyBusName, kNotifyInterface, "NotificationClosed",
        kNotifyObjectPath, nullptr, G_DBUS_SIGNAL_FLAGS_NONE,
        on_dbus_notification_closed, bridge, nullptr);
  }
  return bridge;
}

void desktop_call_bridge_dispose(DesktopCallBridge* bridge) {
  if (bridge == nullptr) {
    return;
  }
  if (bridge->dbus != nullptr) {
    if (bridge->action_sub_id != 0) {
      g_dbus_connection_signal_unsubscribe(bridge->dbus, bridge->action_sub_id);
    }
    if (bridge->token_sub_id != 0) {
      g_dbus_connection_signal_unsubscribe(bridge->dbus, bridge->token_sub_id);
    }
    if (bridge->closed_sub_id != 0) {
      g_dbus_connection_signal_unsubscribe(bridge->dbus, bridge->closed_sub_id);
    }
    g_clear_object(&bridge->dbus);
  }
  linux_platform_media_channels_dispose(bridge->platform_media_channels);
  bridge->platform_media_channels = nullptr;
  g_clear_object(&bridge->notify_channel);
  g_clear_object(&bridge->notify_event_channel);
  delete bridge;
}
