#ifndef CLIENT_LINUX_PLATFORM_STORAGE_CHANNEL_H_
#define CLIENT_LINUX_PLATFORM_STORAGE_CHANNEL_H_

#include <flutter_linux/flutter_linux.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxPlatformStorageChannel LinuxPlatformStorageChannel;

LinuxPlatformStorageChannel* linux_platform_storage_channel_new(
    FlBinaryMessenger* messenger);

void linux_platform_storage_channel_dispose(
    LinuxPlatformStorageChannel* channel);

// Returns newly allocated path strings (caller frees with g_free).
gchar* linux_platform_storage_ensure_app_files_dir(void);
gchar* linux_platform_storage_get_media_cache_dir(void);
gchar* linux_platform_storage_ensure_staging_dir(void);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_PLATFORM_STORAGE_CHANNEL_H_
