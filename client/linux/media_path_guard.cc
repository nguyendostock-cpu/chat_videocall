#include "media_path_guard.h"

#include <gio/gio.h>
#include <glib.h>
#include <limits.h>
#include <sys/stat.h>

#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <string>
#include <unordered_set>
#include <vector>

#include "platform_storage_channel.h"

namespace linux_media_guard {

namespace {

constexpr int kMaxPathSegments = 128;

std::string NormalizeLexicalAbsPath(const std::string& raw) {
  if (raw.empty() || raw[0] != '/') return "";
  std::vector<std::string> parts;
  size_t i = 0;
  while (i < raw.size()) {
    while (i < raw.size() && raw[i] == '/') ++i;
    const size_t start = i;
    while (i < raw.size() && raw[i] != '/') ++i;
    const size_t len = i - start;
    if (len == 0 || (len == 1 && raw[start] == '.')) continue;
    if (len == 2 && raw[start] == '.' && raw[start + 1] == '.') {
      if (!parts.empty()) parts.pop_back();
    } else {
      parts.emplace_back(raw, start, len);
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

bool HasSymlinkSegmentBelowRoot(const std::string& normalized_path,
                                const std::string& root_real) {
  std::string cursor = normalized_path;
  bool checked_any = false;
  for (int step = 0; step < kMaxPathSegments && !cursor.empty(); ++step) {
    char cur_real[PATH_MAX];
    if (realpath(cursor.c_str(), cur_real) && root_real == cur_real) {
      return !checked_any;
    }
    struct stat lst {};
    if (lstat(cursor.c_str(), &lst) != 0 || S_ISLNK(lst.st_mode)) {
      return true;
    }
    checked_any = true;
    const size_t sep = cursor.find_last_of('/');
    if (sep == std::string::npos || sep == 0) break;
    cursor.resize(sep);
  }
  return true;
}

std::string ExtractLowerExtension(const std::string& path) {
  const size_t sep = path.find_last_of("/\\");
  const std::string name = (sep == std::string::npos) ? path : path.substr(sep + 1);
  const size_t dot = name.find_last_of('.');
  if (dot == std::string::npos || dot + 1 >= name.size()) return "";
  std::string ext = name.substr(dot);
  std::transform(ext.begin(), ext.end(), ext.begin(), [](unsigned char ch) {
    return static_cast<char>(std::tolower(ch));
  });
  return ext;
}

}  // namespace

bool ResolveContainedRegularFile(const std::string& root_dir,
                                 const std::string& raw_path,
                                 std::string* out_canonical) {
  if (root_dir.empty() || raw_path.empty()) return false;
  if (raw_path.find('\0') != std::string::npos) return false;
  if (raw_path.rfind("\\\\", 0) == 0 || raw_path[0] != '/') return false;

  struct stat lst {};
  if (lstat(raw_path.c_str(), &lst) != 0 || !S_ISREG(lst.st_mode)) return false;

  char root_buf[PATH_MAX];
  char cand_buf[PATH_MAX];
  if (!realpath(root_dir.c_str(), root_buf) || !realpath(raw_path.c_str(), cand_buf)) {
    return false;
  }

  const std::string root_real(root_buf);
  const std::string cand_real(cand_buf);
  std::string prefix = root_real;
  if (prefix.empty() || prefix.back() != '/') prefix.push_back('/');
  if (cand_real.rfind(prefix, 0) != 0 || cand_real.size() <= prefix.size()) {
    return false;
  }

  const std::string normalized_raw = NormalizeLexicalAbsPath(raw_path);
  if (normalized_raw.empty()) return false;
  if (HasSymlinkSegmentBelowRoot(normalized_raw, root_real)) return false;
  if (HasSymlinkSegmentBelowRoot(cand_real, root_real)) return false;

  struct stat cst {};
  if (lstat(cand_real.c_str(), &cst) != 0 || !S_ISREG(cst.st_mode)) return false;

  if (out_canonical) *out_canonical = cand_real;
  return true;
}

bool ResolveAllowedActionFile(const std::string& raw_path,
                              std::string* out_canonical) {
  g_autofree gchar* staging_dir = linux_platform_storage_ensure_staging_dir();
  if (staging_dir && ResolveContainedRegularFile(staging_dir, raw_path, out_canonical)) {
    return true;
  }
  g_autofree gchar* cache_dir = linux_platform_storage_get_media_cache_dir();
  return cache_dir && ResolveContainedRegularFile(cache_dir, raw_path, out_canonical);
}

bool ResolveDroppedRegularFile(const std::string& raw_path,
                               std::string* out_canonical,
                               int64_t* out_size_bytes) {
  if (raw_path.empty() || raw_path.find('\0') != std::string::npos) return false;
  if (raw_path.rfind("\\\\", 0) == 0 || raw_path[0] != '/') return false;

  // Reject symlinks, directories, FIFOs, sockets, and special files.
  struct stat lst {};
  if (lstat(raw_path.c_str(), &lst) != 0 || !S_ISREG(lst.st_mode)) return false;

  char real_buf[PATH_MAX];
  if (!realpath(raw_path.c_str(), real_buf)) return false;
  const std::string canon(real_buf);

  struct stat cst {};
  if (lstat(canon.c_str(), &cst) != 0 || !S_ISREG(cst.st_mode)) return false;
  if (cst.st_size < 0) return false;

  if (out_canonical) *out_canonical = canon;
  if (out_size_bytes) *out_size_bytes = static_cast<int64_t>(cst.st_size);
  return true;
}

bool LaunchFileUri(const std::string& canon_path) {
  if (canon_path.empty() || !g_file_test(canon_path.c_str(), G_FILE_TEST_IS_REGULAR)) return false;
  g_autoptr(GError) err = nullptr;
  g_autofree gchar* uri = g_filename_to_uri(canon_path.c_str(), nullptr, &err);
  if (!uri) return false;
  return g_app_info_launch_default_for_uri(uri, nullptr, &err) == TRUE;
}

bool ShowItemInFileManager(const std::string& canon_path) {
  if (canon_path.empty() || !g_file_test(canon_path.c_str(), G_FILE_TEST_IS_REGULAR)) return false;
  g_autoptr(GError) uri_err = nullptr;
  g_autofree gchar* uri = g_filename_to_uri(canon_path.c_str(), nullptr, &uri_err);
  if (!uri) return false;
  g_autoptr(GError) bus_err = nullptr;
  g_autoptr(GDBusConnection) bus = g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, &bus_err);
  if (bus) {
    GVariantBuilder uris_builder;
    g_variant_builder_init(&uris_builder, G_VARIANT_TYPE("as"));
    g_variant_builder_add(&uris_builder, "s", uri);
    g_autoptr(GError) call_err = nullptr;
    g_autoptr(GVariant) reply = g_dbus_connection_call_sync(
        bus, "org.freedesktop.FileManager1", "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1", "ShowItems",
        g_variant_new("(ass)", &uris_builder, ""),
        nullptr, G_DBUS_CALL_FLAGS_NONE, 3000, nullptr, &call_err);
    if (reply) return true;
  }
  return LaunchFileUri(canon_path);
}

bool IsBlockedExecutablePath(const std::string& path) {
  const std::string ext = ExtractLowerExtension(path);
  if (ext.empty()) return false;
  static const std::unordered_set<std::string> kBlocked = {
      ".exe",     ".com",      ".bat",      ".cmd", ".ps1",  ".psm1", ".vbs",
      ".vbe",     ".js",       ".jse",      ".wsf", ".wsh",  ".hta",  ".msi",
      ".msp",     ".scr",      ".pif",      ".lnk", ".url",  ".scf",  ".reg",
      ".cpl",     ".msc",      ".jar",      ".py",  ".sh",   ".desktop",
      ".command", ".terminal", ".pkg",      ".dmg", ".app",  ".appimage",
      ".run",     ".bin",
  };
  return kBlocked.find(ext) != kBlocked.end();
}

}  // namespace linux_media_guard
