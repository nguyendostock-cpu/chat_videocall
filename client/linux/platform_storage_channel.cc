#include "platform_storage_channel.h"

#include <glib.h>
#include <limits.h>
#include <sys/statvfs.h>

#include <cstdint>
#include <cstdlib>
#include <limits>
#include <string>
#include <vector>

struct _LinuxPlatformStorageChannel {
  FlMethodChannel* channel = nullptr;
};

namespace {

constexpr int kMaxPathWalkDepth = 128;

gchar* ensure_app_cache_root_dir() {
  gchar* dir = g_build_filename(g_get_user_cache_dir(), "chat_videocall", nullptr);
  g_mkdir_with_parents(dir, 0700);
  return dir;
}

std::string normalize_lexical_abs_path(const char* raw) {
  if (!raw || raw[0] != '/') return "";
  std::vector<std::string> parts;
  const char* p = raw;
  while (*p != '\0') {
    while (*p == '/') ++p;
    const char* start = p;
    while (*p != '\0' && *p != '/') ++p;
    const size_t len = static_cast<size_t>(p - start);
    if (len == 0 || (len == 1 && start[0] == '.')) continue;
    if (len == 2 && start[0] == '.' && start[1] == '.') {
      if (!parts.empty()) parts.pop_back();
    } else {
      parts.emplace_back(start, len);
    }
  }
  if (parts.empty()) return "/";
  std::string out;
  for (const auto& seg : parts) {
    out.push_back('/');
    out.append(seg);
  }
  return out;
}

std::string resolve_realpath_str(const std::string& path) {
  if (path.empty()) return "";
  char buf[PATH_MAX];
  if (!realpath(path.c_str(), buf)) return "";
  return std::string(buf);
}

bool is_within_root(const std::string& cand_real, const std::string& root_real) {
  if (cand_real.empty() || root_real.empty()) return false;
  if (cand_real == root_real) return true;
  std::string prefix = root_real;
  if (prefix.back() != '/') prefix.push_back('/');
  return cand_real.rfind(prefix, 0) == 0;
}

std::string resolve_existing_path_in_sandbox(const char* requested) {
  g_autofree gchar* app_files = linux_platform_storage_ensure_app_files_dir();
  g_autofree gchar* app_cache = ensure_app_cache_root_dir();
  const std::string fallback = app_files ? std::string(app_files) : "/";

  if (!requested || requested[0] != '/') return fallback;
  const std::string normalized = normalize_lexical_abs_path(requested);
  if (normalized.empty()) return fallback;

  const std::string files_real = resolve_realpath_str(fallback);
  const std::string cache_real = app_cache ? resolve_realpath_str(app_cache) : "";

  std::string cursor = normalized;
  for (int depth = 0; depth < kMaxPathWalkDepth && !cursor.empty(); ++depth) {
    if (g_file_test(cursor.c_str(), G_FILE_TEST_EXISTS)) {
      const std::string cand_real = resolve_realpath_str(cursor);
      if (is_within_root(cand_real, files_real) || is_within_root(cand_real, cache_real)) {
        return cand_real;
      }
      return fallback;
    }
    g_autofree gchar* parent = g_path_get_dirname(cursor.c_str());
    if (!parent || cursor == parent) break;
    cursor = parent;
  }
  return fallback;
}

void handle_storage_method(FlMethodChannel*, FlMethodCall* call, gpointer) {
  const std::string method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlMethodResponse) res = nullptr;

  if (method == "getAppFilesDir") {
    g_autofree gchar* dir = linux_platform_storage_ensure_app_files_dir();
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
    const std::string target = resolve_existing_path_in_sandbox(req_path);
    struct statvfs buf {};
    if (statvfs(target.c_str(), &buf) == 0) {
      const uint64_t bavail = static_cast<uint64_t>(buf.f_bavail);
      const uint64_t frsize = static_cast<uint64_t>(buf.f_frsize > 0 ? buf.f_frsize : buf.f_bsize);
      const uint64_t max_i64 = static_cast<uint64_t>(std::numeric_limits<int64_t>::max());
      const uint64_t bytes =
          (frsize > 0 && bavail > max_i64 / frsize) ? max_i64 : (bavail * frsize);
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

gchar* linux_platform_storage_ensure_app_files_dir(void) {
  gchar* dir = g_build_filename(g_get_user_data_dir(), "chat_videocall", nullptr);
  g_mkdir_with_parents(dir, 0700);
  return dir;
}

gchar* linux_platform_storage_get_media_cache_dir(void) {
  g_autofree gchar* app_dir = linux_platform_storage_ensure_app_files_dir();
  return g_build_filename(app_dir, "media_cache", nullptr);
}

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
