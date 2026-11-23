#include "gpu_texture_pool.h"

#include <algorithm>
#include <cstring>

GpuTexturePool::GpuTexturePool(flutter::TextureRegistrar* texture_registrar)
    : texture_registrar_(texture_registrar) {}

GpuTexturePool::~GpuTexturePool() {
  ReleaseAll();
}

uint32_t GpuTexturePool::ClampDimension(int64_t value) {
  if (value < kMinDimension) {
    return static_cast<uint32_t>(kMinDimension);
  }
  if (value > kMaxDimension) {
    return static_cast<uint32_t>(kMaxDimension);
  }
  return static_cast<uint32_t>(value);
}

std::pair<uint32_t, uint32_t> GpuTexturePool::ClampAspectPreserving(
    int64_t width, int64_t height) {
  const int64_t safe_w = std::max<int64_t>(kMinDimension, width);
  const int64_t safe_h = std::max<int64_t>(kMinDimension, height);
  if (safe_w <= kMaxDimension && safe_h <= kMaxDimension) {
    return {static_cast<uint32_t>(safe_w), static_cast<uint32_t>(safe_h)};
  }
  const double scale_w = static_cast<double>(kMaxDimension) / static_cast<double>(safe_w);
  const double scale_h = static_cast<double>(kMaxDimension) / static_cast<double>(safe_h);
  const double scale = std::min(scale_w, scale_h);
  const uint32_t out_w = ClampDimension(static_cast<int64_t>(safe_w * scale));
  const uint32_t out_h = ClampDimension(static_cast<int64_t>(safe_h * scale));
  return {out_w, out_h};
}

std::optional<int64_t> GpuTexturePool::Allocate(int64_t width, int64_t height) {
  if (texture_registrar_ == nullptr) {
    return std::nullopt;
  }
  {
    std::lock_guard<std::mutex> lock(pool_mutex_);
    if (textures_.size() >= kMaxConcurrentTextures) {
      return std::nullopt;
    }
  }

  const uint32_t w = ClampDimension(width);
  const uint32_t h = ClampDimension(height);
  const size_t byte_count = static_cast<size_t>(w) * static_cast<size_t>(h) * 4u;

  auto holder = std::make_shared<PixelTextureHolder>();
  holder->width = w;
  holder->height = h;
  holder->front_pixels.assign(byte_count, 0);
  holder->back_pixels.assign(byte_count, 0);
  holder->descriptor.buffer = holder->front_pixels.data();
  holder->descriptor.width = w;
  holder->descriptor.height = h;

  std::weak_ptr<PixelTextureHolder> weak_holder = holder;
  holder->variant = std::make_unique<flutter::TextureVariant>(
      flutter::PixelBufferTexture([weak_holder](size_t, size_t) -> const FlutterDesktopPixelBuffer* {
        auto locked = weak_holder.lock();
        if (!locked) {
          return nullptr;
        }
        std::lock_guard<std::mutex> buf_lock(locked->buffer_mutex);
        locked->descriptor.buffer = locked->front_pixels.data();
        locked->descriptor.width = locked->width;
        locked->descriptor.height = locked->height;
        return &locked->descriptor;
      }));

  const int64_t id = texture_registrar_->RegisterTexture(holder->variant.get());
  {
    std::lock_guard<std::mutex> lock(pool_mutex_);
    textures_[id] = std::move(holder);
  }
  return id;
}

bool GpuTexturePool::UpdateFrameRgba(int64_t texture_id,
                                     const uint8_t* rgba_data,
                                     uint32_t src_width,
                                     uint32_t src_height,
                                     uint32_t src_stride_bytes) {
  if (rgba_data == nullptr || src_width == 0 || src_height == 0) {
    return false;
  }
  std::shared_ptr<PixelTextureHolder> holder;
  {
    std::lock_guard<std::mutex> lock(pool_mutex_);
    auto it = textures_.find(texture_id);
    if (it == textures_.end()) {
      return false;
    }
    holder = it->second;
  }

  const uint32_t dst_w = holder->width;
  const uint32_t dst_h = holder->height;
  const size_t expected_bytes = static_cast<size_t>(dst_w) * static_cast<size_t>(dst_h) * 4u;
  if (holder->back_pixels.size() != expected_bytes) {
    return false;
  }

  if (src_width == dst_w && src_height == dst_h) {
    const size_t row_bytes = static_cast<size_t>(dst_w) * 4u;
    for (uint32_t y = 0; y < dst_h; ++y) {
      std::memcpy(holder->back_pixels.data() + static_cast<size_t>(y) * row_bytes,
                  rgba_data + static_cast<size_t>(y) * src_stride_bytes, row_bytes);
    }
  } else {
    for (uint32_t y = 0; y < dst_h; ++y) {
      const uint32_t sy = static_cast<uint32_t>((static_cast<uint64_t>(y) * src_height) / dst_h);
      const uint8_t* src_row = rgba_data + static_cast<size_t>(sy) * src_stride_bytes;
      uint8_t* dst_row = holder->back_pixels.data() + static_cast<size_t>(y) * dst_w * 4u;
      for (uint32_t x = 0; x < dst_w; ++x) {
        const uint32_t sx = static_cast<uint32_t>((static_cast<uint64_t>(x) * src_width) / dst_w);
        std::memcpy(dst_row + static_cast<size_t>(x) * 4u, src_row + static_cast<size_t>(sx) * 4u, 4u);
      }
    }
  }

  {
    std::lock_guard<std::mutex> buf_lock(holder->buffer_mutex);
    holder->front_pixels.swap(holder->back_pixels);
    holder->descriptor.buffer = holder->front_pixels.data();
  }
  return true;
}

void GpuTexturePool::MarkFrameAvailable(int64_t texture_id) {
  if (texture_registrar_ == nullptr) {
    return;
  }
  {
    std::lock_guard<std::mutex> lock(pool_mutex_);
    if (textures_.find(texture_id) == textures_.end()) {
      return;
    }
  }
  texture_registrar_->MarkTextureFrameAvailable(texture_id);
}

bool GpuTexturePool::Release(int64_t texture_id) {
  std::shared_ptr<PixelTextureHolder> holder;
  {
    std::lock_guard<std::mutex> lock(pool_mutex_);
    auto it = textures_.find(texture_id);
    if (it == textures_.end()) {
      return false;
    }
    holder = std::move(it->second);
    textures_.erase(it);
  }
  if (texture_registrar_ != nullptr) {
    texture_registrar_->UnregisterTexture(texture_id);
  }
  return true;
}

void GpuTexturePool::ReleaseAll() {
  std::vector<int64_t> ids;
  std::vector<std::shared_ptr<PixelTextureHolder>> holders;
  {
    std::lock_guard<std::mutex> lock(pool_mutex_);
    ids.reserve(textures_.size());
    holders.reserve(textures_.size());
    for (auto& kv : textures_) {
      ids.push_back(kv.first);
      holders.push_back(std::move(kv.second));
    }
    textures_.clear();
  }
  if (texture_registrar_ != nullptr) {
    for (int64_t id : ids) {
      texture_registrar_->UnregisterTexture(id);
    }
  }
}

size_t GpuTexturePool::ActiveCount() const {
  std::lock_guard<std::mutex> lock(pool_mutex_);
  return textures_.size();
}
