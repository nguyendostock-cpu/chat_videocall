#ifndef CLIENT_WINDOWS_RUNNER_GPU_TEXTURE_POOL_H_
#define CLIENT_WINDOWS_RUNNER_GPU_TEXTURE_POOL_H_

#include <flutter/texture_registrar.h>

#include <cstddef>
#include <cstdint>
#include <memory>
#include <mutex>
#include <optional>
#include <unordered_map>
#include <utility>
#include <vector>

// Thread-safe multi-texture GPU pixel buffer pool clamped strictly to 1..=4096 (SEC-G2-L03).
// Supports >= 18 simultaneous streams (1 local camera + 16 SFU remote tiles + 1 screen share).
class GpuTexturePool {
 public:
  static constexpr int64_t kMinDimension = 1;
  static constexpr int64_t kMaxDimension = 4096;
  static constexpr size_t kMinRequiredStreams = 18;
  static constexpr size_t kMaxConcurrentTextures = 64;

  explicit GpuTexturePool(flutter::TextureRegistrar* texture_registrar);
  ~GpuTexturePool();

  GpuTexturePool(const GpuTexturePool&) = delete;
  GpuTexturePool& operator=(const GpuTexturePool&) = delete;

  static uint32_t ClampDimension(int64_t value);
  static std::pair<uint32_t, uint32_t> ClampAspectPreserving(int64_t width, int64_t height);

  std::optional<int64_t> Allocate(int64_t width, int64_t height);
  bool UpdateFrameRgba(int64_t texture_id,
                       const uint8_t* rgba_data,
                       uint32_t src_width,
                       uint32_t src_height,
                       uint32_t src_stride_bytes);
  void MarkFrameAvailable(int64_t texture_id);
  bool Release(int64_t texture_id);
  void ReleaseAll();
  size_t ActiveCount() const;

 private:
  struct PixelTextureHolder {
    std::mutex buffer_mutex;
    uint32_t width = 1;
    uint32_t height = 1;
    std::vector<uint8_t> front_pixels;
    std::vector<uint8_t> back_pixels;
    FlutterDesktopPixelBuffer descriptor{};
    std::unique_ptr<flutter::TextureVariant> variant;
  };

  flutter::TextureRegistrar* texture_registrar_ = nullptr;
  mutable std::mutex pool_mutex_;
  std::unordered_map<int64_t, std::shared_ptr<PixelTextureHolder>> textures_;
};

#endif  // CLIENT_WINDOWS_RUNNER_GPU_TEXTURE_POOL_H_
