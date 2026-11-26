#include "platform_storage_channel.h"

#include <glib.h>
#include <sys/statvfs.h>

#include <cstdint>
#include <limits>
#include <string>

struct _LinuxPlatformStorageChannel {
  FlMethodChannel* channel = nullptr;
};

namespace {

gchar* ensure_app_files_dir() {
  gchar* dir = g_build_filename(g_get_user_data_dir(), "chat_videocall", nullptr);
  g_mkdir_with_parents(dir, 0700);
  return dir;
}

std::string resolve_existing_path(const char* requested) {
  if (requested != nullptr && requested[0] != '\0') {
    std::string cursor(requested);
    while (!cursor.empty()) {
      if (g_file_test(cursor.c_str(), G_FILE_TEST_EXISTS)) {
        return cursor;
      }
      g_autofree gchar* parent = g_path_get_dirname(cursor.c_str());
      if (!parent || cursor == parent) break;
      cursor = parent;
    }
  }
  g_autofree gchar* fallback = ensure_app_files_dir();
  return fallback ? std::string(fallback) : "/";
}

void handle_storage_method(FlMethodChannel*, FlMethodCall* call, gpointer) {
  const std::string method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlMethodResponse) res = nullptr;

  if (method == "getAppFilesDir") {
    g_autofree gchar* dir = ensure_app_files_dir();
    g_autoptr(FlValue) val = fl_value_new_string(dir);
    res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
  } else if (method == "getMediaStagingDir") {
    g_autofree gchar* dir = linux_platform_storage_ensure_staging_dir();
    g_autoptr(FlValue) val = fl_value_new_string(dir);
    res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
  } else if (method == "excludeFromBackup") {
    g_autoptr(FlValue) val = fl_value_new_bool(TRUE);
    res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
  } else if (method == "getAvailableDiskBytes") {
    const char* req_path = nullptr;
    if (args && fl_value_get_type(args) == FL_VALUE_TYPE_MAP) {
      FlValue* v = fl_value_lookup_string(args, "path");
      if (v && fl_value_get_type(v) == FL_VALUE_TYPE_STRING) {
        req_path = fl_value_get_string(v);
      }
    }
    const std::string target = resolve_existing_path(req_path);
    struct statvfs buf {};
    if (statvfs(target.c_str(), &buf) == 0) {
      const uint64_t bavail = static_cast<uint64_t>(buf.f_bavail);
      const uint64_t frsize = static_cast<uint64_t>(buf.f_frsize > 0 ? buf.f_frsize : buf.f_bsize);
      const uint64_t max_i64 = static_cast<uint64_t>(std::numeric_limits<int64_t>::max());
      const uint64_t bytes = (frsize > 0 && bavail > max_i64 / frsize) ? max_i64 : (bavail * frsize);
      g_autoptr(FlValue) val = fl_value_new_int(static_cast<int64_t>(bytes));
      res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
    } else {
      g_autoptr(FlValue) val = fl_value_new_null();
      res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
    }
  } else {
    res = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, res, nullptr);
}

}  // namespace

gchar* linux_platform_storage_ensure_staging_dir(void) {
  gchar* dir = g_build_filename(
      g_get_user_cache_dir(), "chat_videocall", "media_staging", nullptr);
  g_mkdir_with_parents(dir, 0700);
  return dir;
}

LinuxPlatformStorageChannel* linux_platform_storage_channel_new(
    FlBinaryMessenger* messenger) {
  auto* self = new LinuxPlatformStorageChannel();
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  self->channel = fl_method_channel_new(
      messenger, "chat.videocall/platform_storage", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      self->channel, handle_storage_method, self, nullptr);
  return self;
}

void linux_platform_storage_channel_dispose(LinuxPlatformStorageChannel* self) {
  if (!self) return;
  if (self->channel) {
    fl_method_channel_set_method_call_handler(self->channel, nullptr, nullptr, nullptr);
  }
  g_clear_object(&self->channel);
  delete self;
}
