#include "linux_gpu_texture_pool.h"

#include <algorithm>
#include <cstring>
#include <mutex>
#include <unordered_map>
#include <vector>

namespace {

constexpr int64_t kMinDim = 1;
constexpr int64_t kMaxDim = 4096;
constexpr size_t kMaxConcurrentTextures = 64;

struct ChatPixelBufferTexture {
  FlPixelBufferTexture parent_instance;
  uint32_t width;
  uint32_t height;
  std::vector<uint8_t>* buffer;
  std::mutex* mutex;
};

struct ChatPixelBufferTextureClass {
  FlPixelBufferTextureClass parent_class;
};

G_DEFINE_TYPE(ChatPixelBufferTexture, chat_pixel_buffer_texture, fl_pixel_buffer_texture_get_type())

gboolean chat_pixel_buffer_texture_copy_pixels(
    FlPixelBufferTexture* texture, const uint8_t** out_buffer,
    uint32_t* width, uint32_t* height, GError**) {
  auto* self = reinterpret_cast<ChatPixelBufferTexture*>(texture);
  if (self->mutex == nullptr || self->buffer == nullptr) {
    return FALSE;
  }
  std::lock_guard<std::mutex> lock(*self->mutex);
  if (self->buffer->empty()) {
    return FALSE;
  }
  *out_buffer = self->buffer->data();
  *width = self->width;
  *height = self->height;
  return TRUE;
}

void chat_pixel_buffer_texture_finalize(GObject* object) {
  auto* self = reinterpret_cast<ChatPixelBufferTexture*>(object);
  delete self->buffer;
  self->buffer = nullptr;
  delete self->mutex;
  self->mutex = nullptr;
  G_OBJECT_CLASS(chat_pixel_buffer_texture_parent_class)->finalize(object);
}

void chat_pixel_buffer_texture_class_init(ChatPixelBufferTextureClass* klass) {
  G_OBJECT_CLASS(klass)->finalize = chat_pixel_buffer_texture_finalize;
  FL_PIXEL_BUFFER_TEXTURE_CLASS(klass)->copy_pixels = chat_pixel_buffer_texture_copy_pixels;
}

void chat_pixel_buffer_texture_init(ChatPixelBufferTexture* self) {
  self->width = 1;
  self->height = 1;
  self->buffer = nullptr;
  self->mutex = nullptr;
}

uint32_t clamp_dim(int64_t value) {
  return static_cast<uint32_t>(std::clamp<int64_t>(value, kMinDim, kMaxDim));
}

FlTexture* create_pixel_texture(uint32_t w, uint32_t h) {
  auto* tex = static_cast<ChatPixelBufferTexture*>(
      g_object_new(chat_pixel_buffer_texture_get_type(), nullptr));
  tex->width = clamp_dim(w);
  tex->height = clamp_dim(h);
  tex->mutex = new std::mutex();
  tex->buffer = new std::vector<uint8_t>(
      static_cast<size_t>(tex->width) * static_cast<size_t>(tex->height) * 4u, 0);
  return FL_TEXTURE(tex);
}

}  // namespace

struct _LinuxGpuTexturePool {
  FlTextureRegistrar* registrar = nullptr;
  std::mutex pool_mutex;
  std::unordered_map<int64_t, FlTexture*> textures;
};

LinuxGpuTexturePool* linux_gpu_texture_pool_new(FlTextureRegistrar* registrar) {
  auto* pool = new LinuxGpuTexturePool();
  pool->registrar = registrar;
  return pool;
}

void linux_gpu_texture_pool_dispose(LinuxGpuTexturePool* pool) {
  if (pool == nullptr) {
    return;
  }
  std::unordered_map<int64_t, FlTexture*> snapshot;
  {
    std::lock_guard<std::mutex> lock(pool->pool_mutex);
    snapshot.swap(pool->textures);
  }
  for (auto& kv : snapshot) {
    if (pool->registrar != nullptr) {
      fl_texture_registrar_unregister_texture(pool->registrar, kv.second);
    }
    g_object_unref(kv.second);
  }
  delete pool;
}

std::pair<uint32_t, uint32_t> linux_gpu_texture_pool_clamp_aspect(
    int64_t width, int64_t height) {
  const int64_t safe_w = std::max<int64_t>(kMinDim, width);
  const int64_t safe_h = std::max<int64_t>(kMinDim, height);
  if (safe_w <= kMaxDim && safe_h <= kMaxDim) {
    return {static_cast<uint32_t>(safe_w), static_cast<uint32_t>(safe_h)};
  }
  const double scale = std::min(
      static_cast<double>(kMaxDim) / static_cast<double>(safe_w),
      static_cast<double>(kMaxDim) / static_cast<double>(safe_h));
  return {clamp_dim(static_cast<int64_t>(safe_w * scale)),
          clamp_dim(static_cast<int64_t>(safe_h * scale))};
}

std::optional<int64_t> linux_gpu_texture_pool_allocate(
    LinuxGpuTexturePool* pool, int64_t width, int64_t height) {
  if (pool == nullptr || pool->registrar == nullptr) {
    return std::nullopt;
  }
  {
    std::lock_guard<std::mutex> lock(pool->pool_mutex);
    if (pool->textures.size() >= kMaxConcurrentTextures) {
      return std::nullopt;
    }
  }
  FlTexture* tex = create_pixel_texture(clamp_dim(width), clamp_dim(height));
  if (!fl_texture_registrar_register_texture(pool->registrar, tex)) {
    g_object_unref(tex);
    return std::nullopt;
  }
  const int64_t id = fl_texture_get_id(tex);
  std::lock_guard<std::mutex> lock(pool->pool_mutex);
  pool->textures[id] = tex;
  return id;
}

bool linux_gpu_texture_pool_update_rgba(
    LinuxGpuTexturePool* pool,
    int64_t texture_id,
    const uint8_t* rgba_data,
    uint32_t src_width,
    uint32_t src_height,
    uint32_t src_stride_bytes) {
  if (pool == nullptr || rgba_data == nullptr || src_width == 0 || src_height == 0) {
    return false;
  }
  FlTexture* tex = nullptr;
  {
    std::lock_guard<std::mutex> lock(pool->pool_mutex);
    auto it = pool->textures.find(texture_id);
    if (it == pool->textures.end()) {
      return false;
    }
    tex = it->second;
  }
  auto* self = reinterpret_cast<ChatPixelBufferTexture*>(tex);
  if (self->mutex == nullptr || self->buffer == nullptr) {
    return false;
  }
  {
    std::lock_guard<std::mutex> lock(*self->mutex);
    const uint32_t dst_w = self->width;
    const uint32_t dst_h = self->height;
    const size_t row_bytes = static_cast<size_t>(dst_w) * 4u;
    if (self->buffer->size() != row_bytes * dst_h) {
      return false;
    }
    if (src_width == dst_w && src_height == dst_h) {
      for (uint32_t y = 0; y < dst_h; ++y) {
        std::memcpy(self->buffer->data() + static_cast<size_t>(y) * row_bytes,
                    rgba_data + static_cast<size_t>(y) * src_stride_bytes, row_bytes);
      }
    } else {
      for (uint32_t y = 0; y < dst_h; ++y) {
        const uint32_t sy = static_cast<uint32_t>((static_cast<uint64_t>(y) * src_height) / dst_h);
        const uint8_t* src_row = rgba_data + static_cast<size_t>(sy) * src_stride_bytes;
        uint8_t* dst_row = self->buffer->data() + static_cast<size_t>(y) * row_bytes;
        for (uint32_t x = 0; x < dst_w; ++x) {
          const uint32_t sx = static_cast<uint32_t>((static_cast<uint64_t>(x) * src_width) / dst_w);
          std::memcpy(dst_row + static_cast<size_t>(x) * 4u, src_row + static_cast<size_t>(sx) * 4u, 4u);
        }
      }
    }
  }
  if (pool->registrar != nullptr) {
    fl_texture_registrar_mark_texture_frame_available(pool->registrar, tex);
  }
  return true;
}

bool linux_gpu_texture_pool_release(LinuxGpuTexturePool* pool, int64_t texture_id) {
  if (pool == nullptr) {
    return false;
  }
  FlTexture* tex = nullptr;
  {
    std::lock_guard<std::mutex> lock(pool->pool_mutex);
    auto it = pool->textures.find(texture_id);
    if (it == pool->textures.end()) {
      return false;
    }
    tex = it->second;
    pool->textures.erase(it);
  }
  if (pool->registrar != nullptr) {
    fl_texture_registrar_unregister_texture(pool->registrar, tex);
  }
  g_object_unref(tex);
  return true;
}
