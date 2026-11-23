#include "platform_media_channels.h"

#include <cstdint>
#include <string>
#include <unordered_map>
#include <vector>

namespace {

struct ChatPixelBufferTexture {
  FlPixelBufferTexture parent_instance;
  uint32_t width;
  uint32_t height;
  std::vector<uint8_t>* buffer;
};

struct ChatPixelBufferTextureClass {
  FlPixelBufferTextureClass parent_class;
};

G_DEFINE_TYPE(ChatPixelBufferTexture,
              chat_pixel_buffer_texture,
              fl_pixel_buffer_texture_get_type())

gboolean chat_pixel_buffer_texture_copy_pixels(
    FlPixelBufferTexture* texture,
    const uint8_t** out_buffer,
    uint32_t* width,
    uint32_t* height,
    GError** /*error*/) {
  auto* self = reinterpret_cast<ChatPixelBufferTexture*>(texture);
  if (self->buffer == nullptr || self->buffer->empty()) {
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
  G_OBJECT_CLASS(chat_pixel_buffer_texture_parent_class)->finalize(object);
}

void chat_pixel_buffer_texture_class_init(ChatPixelBufferTextureClass* klass) {
  G_OBJECT_CLASS(klass)->finalize = chat_pixel_buffer_texture_finalize;
  FL_PIXEL_BUFFER_TEXTURE_CLASS(klass)->copy_pixels =
      chat_pixel_buffer_texture_copy_pixels;
}

void chat_pixel_buffer_texture_init(ChatPixelBufferTexture* self) {
  self->width = 1;
  self->height = 1;
  self->buffer = nullptr;
}

FlTexture* create_pixel_texture(uint32_t width, uint32_t height) {
  auto* tex = static_cast<ChatPixelBufferTexture*>(
      g_object_new(chat_pixel_buffer_texture_get_type(), nullptr));
  tex->width = width > 0 ? width : 1;
  tex->height = height > 0 ? height : 1;
  const size_t byte_count =
      static_cast<size_t>(tex->width) * static_cast<size_t>(tex->height) * 4u;
  tex->buffer = new std::vector<uint8_t>(byte_count, 0);
  return FL_TEXTURE(tex);
}

int64_t lookup_int_arg(FlValue* args, const char* key, int64_t fallback) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return fallback;
  }
  FlValue* val = fl_value_lookup_string(args, key);
  if (val == nullptr || fl_value_get_type(val) != FL_VALUE_TYPE_INT) {
    return fallback;
  }
  return fl_value_get_int(val);
}

}  // namespace

struct _LinuxPlatformMediaChannels {
  FlTextureRegistrar* texture_registrar = nullptr;
  FlMethodChannel* storage_channel = nullptr;
  FlMethodChannel* media_channel = nullptr;
  std::unordered_map<int64_t, FlTexture*> textures;
};

namespace {

void handle_storage_method(FlMethodChannel* /*channel*/,
                           FlMethodCall* method_call,
                           gpointer /*user_data*/) {
  g_autoptr(FlMethodResponse) response = nullptr;
  if (std::string(fl_method_call_get_name(method_call)) == "getAppFilesDir") {
    g_autofree gchar* app_dir =
        g_build_filename(g_get_user_data_dir(), "chat_videocall", nullptr);
    g_mkdir_with_parents(app_dir, 0700);
    response = FL_METHOD_RESPONSE(
        fl_method_success_response_new(fl_value_new_string(app_dir)));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(method_call, response, nullptr);
}

void handle_media_method(FlMethodChannel* /*channel*/,
                         FlMethodCall* method_call,
                         gpointer user_data) {
  auto* channels = static_cast<LinuxPlatformMediaChannels*>(user_data);
  const std::string method = fl_method_call_get_name(method_call);
  FlValue* args = fl_method_call_get_args(method_call);
  g_autoptr(FlMethodResponse) response = nullptr;

  if (method == "createRendererTexture" && channels->texture_registrar != nullptr) {
    const auto width = static_cast<uint32_t>(lookup_int_arg(args, "width", 640));
    const auto height = static_cast<uint32_t>(lookup_int_arg(args, "height", 360));
    FlTexture* texture = create_pixel_texture(width, height);
    if (fl_texture_registrar_register_texture(channels->texture_registrar, texture)) {
      const int64_t texture_id = fl_texture_get_id(texture);
      channels->textures[texture_id] = texture;
      response = FL_METHOD_RESPONSE(
          fl_method_success_response_new(fl_value_new_int(texture_id)));
    } else {
      g_object_unref(texture);
      response = FL_METHOD_RESPONSE(fl_method_error_response_new(
          "TEXTURE_REGISTER_FAILED", "Failed to register texture", nullptr));
    }
  } else if (method == "disposeRendererTexture" && channels->texture_registrar != nullptr) {
    const int64_t texture_id = lookup_int_arg(args, "textureId", -1);
    auto it = channels->textures.find(texture_id);
    if (it != channels->textures.end()) {
      fl_texture_registrar_unregister_texture(channels->texture_registrar, it->second);
      g_object_unref(it->second);
      channels->textures.erase(it);
      response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(TRUE)));
    } else {
      response = FL_METHOD_RESPONSE(fl_method_success_response_new(fl_value_new_bool(FALSE)));
    }
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(method_call, response, nullptr);
}

}  // namespace

LinuxPlatformMediaChannels* linux_platform_media_channels_new(
    FlBinaryMessenger* messenger,
    FlTextureRegistrar* texture_registrar) {
  auto* channels = new LinuxPlatformMediaChannels();
  channels->texture_registrar = texture_registrar;

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channels->storage_channel = fl_method_channel_new(
      messenger, "chat.videocall/platform_storage", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      channels->storage_channel, handle_storage_method, channels, nullptr);

  channels->media_channel = fl_method_channel_new(
      messenger, "chat.videocall/webrtc_media", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      channels->media_channel, handle_media_method, channels, nullptr);
  return channels;
}

void linux_platform_media_channels_dispose(LinuxPlatformMediaChannels* channels) {
  if (channels == nullptr) {
    return;
  }
  for (auto& kv : channels->textures) {
    if (channels->texture_registrar != nullptr) {
      fl_texture_registrar_unregister_texture(channels->texture_registrar, kv.second);
    }
    g_object_unref(kv.second);
  }
  channels->textures.clear();
  g_clear_object(&channels->storage_channel);
  g_clear_object(&channels->media_channel);
  delete channels;
}
