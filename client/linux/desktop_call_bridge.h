#ifndef CLIENT_LINUX_DESKTOP_CALL_BRIDGE_H_
#define CLIENT_LINUX_DESKTOP_CALL_BRIDGE_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _DesktopCallBridge DesktopCallBridge;

// Creates and attaches Linux native Method/Event channels:
// - chat.videocall/desktop_notify & chat.videocall/desktop_notify_events
// - chat.videocall/platform_storage
// - chat.videocall/webrtc_media
DesktopCallBridge* desktop_call_bridge_new(
    FlBinaryMessenger* messenger,
    FlTextureRegistrar* texture_registrar,
    GtkWindow* window);

// Unregisters all channels, D-Bus subscriptions, and textures cleanly.
void desktop_call_bridge_dispose(DesktopCallBridge* bridge);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_DESKTOP_CALL_BRIDGE_H_
