#ifndef CLIENT_LINUX_LINUX_GPU_TEXTURE_POOL_H_
#define CLIENT_LINUX_LINUX_GPU_TEXTURE_POOL_H_

#include <flutter_linux/flutter_linux.h>

#include <cstdint>
#include <optional>
#include <utility>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct _LinuxGpuTexturePool LinuxGpuTexturePool;

// Creates a multi-texture GPU pool clamped strictly to 1..=4096 (SEC-G2-L03).
// Supports >= 18 simultaneous streams (1 local camera + 16 SFU remote + 1 screen share).
LinuxGpuTexturePool* linux_gpu_texture_pool_new(FlTextureRegistrar* registrar);
void linux_gpu_texture_pool_dispose(LinuxGpuTexturePool* pool);

std::optional<int64_t> linux_gpu_texture_pool_allocate(
    LinuxGpuTexturePool* pool, int64_t width, int64_t height);
bool linux_gpu_texture_pool_update_rgba(
    LinuxGpuTexturePool* pool,
    int64_t texture_id,
    const uint8_t* rgba_data,
    uint32_t src_width,
    uint32_t src_height,
    uint32_t src_stride_bytes);
bool linux_gpu_texture_pool_release(LinuxGpuTexturePool* pool, int64_t texture_id);
std::pair<uint32_t, uint32_t> linux_gpu_texture_pool_clamp_aspect(
    int64_t width, int64_t height);

#ifdef __cplusplus
}
#endif

#endif  // CLIENT_LINUX_LINUX_GPU_TEXTURE_POOL_H_
