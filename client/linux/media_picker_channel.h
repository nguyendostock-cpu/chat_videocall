#ifndef CLIENT_LINUX_MEDIA_PICKER_CHANNEL_H_
#define CLIENT_LINUX_MEDIA_PICKER_CHANNEL_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxMediaPickerChannel LinuxMediaPickerChannel;

// Attaches zero-subprocess GTK3/XDG-Portal channels:
// - chat.videocall/media_picker
// - chat.videocall/media_actions
LinuxMediaPickerChannel* linux_media_picker_channel_new(
    FlBinaryMessenger* messenger,
    GtkWindow* window);

void linux_media_picker_channel_dispose(LinuxMediaPickerChannel* channel);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_MEDIA_PICKER_CHANNEL_H_
