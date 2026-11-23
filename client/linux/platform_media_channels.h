#ifndef CLIENT_LINUX_PLATFORM_MEDIA_CHANNELS_H_
#define CLIENT_LINUX_PLATFORM_MEDIA_CHANNELS_H_

#include <flutter_linux/flutter_linux.h>

#include "linux_gpu_texture_pool.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxPlatformMediaChannels LinuxPlatformMediaChannels;

// Attaches Linux MethodChannels for private storage and 0-copy WebRTC multi-texture pool:
// - chat.videocall/platform_storage (getAppFilesDir)
// - chat.videocall/webrtc_media (all 13 WebRTC methods + >= 18 textures clamped 1..=4096)
LinuxPlatformMediaChannels* linux_platform_media_channels_new(
    FlBinaryMessenger* messenger,
    FlTextureRegistrar* texture_registrar,
    LinuxGpuTexturePool* shared_pool);

void linux_platform_media_channels_dispose(LinuxPlatformMediaChannels* channels);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_PLATFORM_MEDIA_CHANNELS_H_
