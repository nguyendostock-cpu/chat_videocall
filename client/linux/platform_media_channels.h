#ifndef CLIENT_LINUX_PLATFORM_MEDIA_CHANNELS_H_
#define CLIENT_LINUX_PLATFORM_MEDIA_CHANNELS_H_

#include <flutter_linux/flutter_linux.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxPlatformMediaChannels LinuxPlatformMediaChannels;

// Attaches Linux MethodChannels for private storage and 0-copy WebRTC textures:
// - chat.videocall/platform_storage (getAppFilesDir)
// - chat.videocall/webrtc_media (createRendererTexture / disposeRendererTexture)
LinuxPlatformMediaChannels* linux_platform_media_channels_new(
    FlBinaryMessenger* messenger,
    FlTextureRegistrar* texture_registrar);

void linux_platform_media_channels_dispose(LinuxPlatformMediaChannels* channels);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_PLATFORM_MEDIA_CHANNELS_H_
