#include "desktop_call_bridge.h"

#include <gio/gio.h>

#include "desktop_notifications.h"
#include "linux_gpu_texture_pool.h"
#include "platform_media_channels.h"
#include "screen_share_channel.h"

struct _DesktopCallBridge {
  GDBusConnection* dbus = nullptr;
  LinuxGpuTexturePool* texture_pool = nullptr;
  LinuxPlatformMediaChannels* platform_media_channels = nullptr;
  LinuxScreenShareChannel* screen_share_channel = nullptr;
  LinuxDesktopNotifications* desktop_notifications = nullptr;
};

DesktopCallBridge* desktop_call_bridge_new(FlBinaryMessenger* messenger,
                                           FlTextureRegistrar* texture_registrar,
                                           GtkWindow* window) {
  auto* bridge = new DesktopCallBridge();
  g_autoptr(GError) error = nullptr;
  bridge->dbus = g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, &error);

  bridge->texture_pool = linux_gpu_texture_pool_new(texture_registrar);
  bridge->platform_media_channels =
      linux_platform_media_channels_new(messenger, texture_registrar, bridge->texture_pool);
  bridge->screen_share_channel =
      linux_screen_share_channel_new(messenger, bridge->texture_pool, bridge->dbus, window);
  bridge->desktop_notifications =
      linux_desktop_notifications_new(messenger, bridge->dbus, window);
  return bridge;
}

void desktop_call_bridge_dispose(DesktopCallBridge* bridge) {
  if (!bridge) return;
  linux_desktop_notifications_dispose(bridge->desktop_notifications);
  bridge->desktop_notifications = nullptr;
  linux_screen_share_channel_dispose(bridge->screen_share_channel);
  bridge->screen_share_channel = nullptr;
  linux_platform_media_channels_dispose(bridge->platform_media_channels);
  bridge->platform_media_channels = nullptr;
  linux_gpu_texture_pool_dispose(bridge->texture_pool);
  bridge->texture_pool = nullptr;
  g_clear_object(&bridge->dbus);
  delete bridge;
}
