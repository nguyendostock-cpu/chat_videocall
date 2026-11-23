#ifndef CLIENT_LINUX_DESKTOP_NOTIFICATIONS_H_
#define CLIENT_LINUX_DESKTOP_NOTIFICATIONS_H_

#include <flutter_linux/flutter_linux.h>
#include <gio/gio.h>
#include <gtk/gtk.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxDesktopNotifications LinuxDesktopNotifications;

// Attaches desktop notification Method/Event channels and D-Bus org.freedesktop.Notifications
// signal handlers with Wayland xdg-activation token propagation.
LinuxDesktopNotifications* linux_desktop_notifications_new(
    FlBinaryMessenger* messenger,
    GDBusConnection* dbus,
    GtkWindow* window);

void linux_desktop_notifications_dispose(LinuxDesktopNotifications* notifications);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_DESKTOP_NOTIFICATIONS_H_
