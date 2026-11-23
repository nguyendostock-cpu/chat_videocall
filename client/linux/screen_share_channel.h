#ifndef CLIENT_LINUX_SCREEN_SHARE_CHANNEL_H_
#define CLIENT_LINUX_SCREEN_SHARE_CHANNEL_H_

#include <flutter_linux/flutter_linux.h>
#include <gio/gio.h>
#include <gtk/gtk.h>

#include "linux_gpu_texture_pool.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxScreenShareChannel LinuxScreenShareChannel;

// Attaches Linux screen share channels:
// - MethodChannel('chat.videocall/screen_share')
// - EventChannel('chat.videocall/screen_share_events')
// Uses GIO GDBus async ScreenCast Portal on Wayland and GDK fallback on X11.
LinuxScreenShareChannel* linux_screen_share_channel_new(
    FlBinaryMessenger* messenger,
    LinuxGpuTexturePool* texture_pool,
    GDBusConnection* dbus,
    GtkWindow* window);

void linux_screen_share_channel_dispose(LinuxScreenShareChannel* channel);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_SCREEN_SHARE_CHANNEL_H_
