#include "media_staging_win.h"

#include <algorithm>
#include <cstdint>
#include <cwctype>
#include <limits>
#include <unordered_set>
#include <vector>

#include "platform_storage_channel.h"

namespace media_staging_win {

namespace {

constexpr DWORD kCopyChunkBytes = 64 * 1024;
constexpr int kMaxPathSegments = 128;

std::wstring LowerWide(std::wstring value) {
  std::transform(value.begin(), value.end(), value.begin(),
                 [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
  return value;
}

std::wstring ExtractFileNameWide(const std::wstring& path) {
  const size_t sep = path.find_last_of(L"\\/");
  return sep == std::wstring::npos ? path : path.substr(sep + 1);
}

std::wstring ExtractLowerExtension(const std::wstring& path) {
  const std::wstring name = ExtractFileNameWide(path);
  const size_t dot = name.find_last_of(L'.');
  if (dot == std::wstring::npos || dot == 0 || dot + 1 >= name.size()) return L"";
  return LowerWide(name.substr(dot));
}

bool IsUncOrDevicePath(const std::wstring& path) {
  if (path.size() < 2) return false;
  return (path[0] == L'\\' && path[1] == L'\\') || (path[0] == L'/' && path[1] == L'/');
}

bool HasEmbeddedAdsColon(const std::wstring& path) {
  if (path.size() <= 2) return false;
  return path.find(L':', 2) != std::wstring::npos;
}

std::wstring NormalizeCanonicalExact(const std::wstring& path) {
  if (path.empty() || IsUncOrDevicePath(path)) return L"";
  HANDLE h = CreateFileW(path.c_str(), 0,
                         FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                         nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr);
  if (h == INVALID_HANDLE_VALUE) return L"";
  std::wstring resolved;
  const DWORD needed = GetFinalPathNameByHandleW(h, nullptr, 0, FILE_NAME_NORMALIZED);
  if (needed > 0) {
    std::wstring buf(needed, L'\0');
    const DWORD written = GetFinalPathNameByHandleW(h, buf.data(), needed, FILE_NAME_NORMALIZED);
    if (written > 0 && written < needed) {
      buf.resize(written);
      if (buf.rfind(L"\\\\?\\UNC\\", 0) == 0) {
        resolved = L"\\\\" + buf.substr(8);
      } else if (buf.rfind(L"\\\\?\\", 0) == 0) {
        resolved = buf.substr(4);
      } else {
        resolved = std::move(buf);
      }
    }
  }
  CloseHandle(h);
  if (IsUncOrDevicePath(resolved)) return L"";
  while (resolved.size() > 3 && resolved.back() == L'\\') resolved.pop_back();
  return resolved;
}

bool HasReparsePointBetween(const std::wstring& full_path, const std::wstring& root_canon_lower) {
  std::wstring cursor = full_path;
  while (cursor.size() > 3 && (cursor.back() == L'\\' || cursor.back() == L'/')) {
    cursor.pop_back();
  }
  bool checked_any = false;
  for (int step = 0; step < kMaxPathSegments && !cursor.empty(); ++step) {
    const std::wstring cursor_canon = LowerWide(NormalizeCanonicalExact(cursor));
    if (cursor_canon == root_canon_lower) {
      return !checked_any;
    }
    const DWORD attrs = GetFileAttributesW(cursor.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
      return true;
    }
    checked_any = true;
    const size_t sep = cursor.find_last_of(L"\\/");
    if (sep == std::wstring::npos || sep <= 2) break;
    cursor = cursor.substr(0, sep);
  }
  return true;
}

bool ResolveContainedRegularFile(const std::wstring& root_dir,
                                 const std::wstring& candidate,
                                 std::wstring* out_canonical) {
  if (root_dir.empty() || candidate.empty() || candidate.find(L'\0') != std::wstring::npos) {
    return false;
  }
  if (IsUncOrDevicePath(candidate) || HasEmbeddedAdsColon(candidate)) return false;

  const DWORD needed = GetFullPathNameW(candidate.c_str(), 0, nullptr, nullptr);
  if (needed == 0) return false;
  std::wstring full_path(needed, L'\0');
  const DWORD written = GetFullPathNameW(candidate.c_str(), needed, full_path.data(), nullptr);
  if (written == 0 || written >= needed) return false;
  full_path.resize(written);
  if (IsUncOrDevicePath(full_path) || HasEmbeddedAdsColon(full_path)) return false;

  const DWORD attrs = GetFileAttributesW(full_path.c_str());
  if (attrs == INVALID_FILE_ATTRIBUTES) return false;
  if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
    return false;
  }

  const std::wstring root_canon = NormalizeCanonicalExact(root_dir);
  const std::wstring cand_canon = NormalizeCanonicalExact(full_path);
  if (root_canon.empty() || cand_canon.empty()) return false;

  std::wstring root_lower = LowerWide(root_canon);
  const std::wstring cand_lower = LowerWide(cand_canon);
  std::wstring prefix = root_lower;
  if (prefix.back() != L'\\') prefix.push_back(L'\\');
  if (cand_lower.rfind(prefix, 0) != 0 || cand_lower.size() <= prefix.size()) return false;

  if (HasReparsePointBetween(full_path, root_lower)) return false;
  if (HasReparsePointBetween(cand_canon, root_lower)) return false;

  const DWORD canon_attrs = GetFileAttributesW(cand_canon.c_str());
  if (canon_attrs == INVALID_FILE_ATTRIBUTES ||
      (canon_attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
      (canon_attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
    return false;
  }
  if (out_canonical) *out_canonical = cand_canon;
  return true;
}

bool IsBlockedExecutableExtension(const std::wstring& ext) {
  static const std::unordered_set<std::wstring> kBlocked = {
      L".exe",      L".com",     L".bat",      L".cmd",     L".ps1",  L".psm1", L".vbs",
      L".vbe",      L".js",      L".jse",      L".wsf",     L".wsh",  L".hta",  L".msi",
      L".msp",      L".scr",     L".pif",      L".lnk",     L".url",  L".scf",  L".reg",
      L".cpl",      L".msc",     L".jar",      L".py",      L".sh",   L".desktop",
      L".command",  L".terminal", L".pkg",     L".dmg",     L".app",  L".appimage",
      L".run",      L".bin",
  };
  return kBlocked.find(ext) != kBlocked.end();
}

bool IsAllowlistedSafeOpenExtension(const std::wstring& ext) {
  static const std::unordered_set<std::wstring> kAllowed = {
      L".jpg",  L".jpeg", L".png",  L".webp", L".gif",  L".bmp",  L".heic", L".avif",
      L".mp3",  L".wav",  L".ogg",  L".m4a",  L".aac",  L".flac", L".opus", L".mp4",
      L".webm", L".mov",  L".mkv",  L".avi",  L".pdf",  L".txt",  L".csv",  L".json",
      L".log",  L".md",   L".doc",  L".docx", L".xls",  L".xlsx", L".ppt",  L".pptx",
      L".zip",
  };
  return kAllowed.find(ext) != kAllowed.end();
}

}  // namespace

std::wstring Utf8ToWide(const std::string& input) {
  if (input.empty()) return L"";
  const int req = MultiByteToWideChar(
      CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0);
  if (req <= 0) return L"";
  std::wstring out(static_cast<size_t>(req), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, input.data(), static_cast<int>(input.size()), out.data(), req);
  return out;
}

std::string WideToUtf8(const std::wstring& input) {
  if (input.empty()) return "";
  const int req = WideCharToMultiByte(
      CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0, nullptr, nullptr);
  if (req <= 0) return "";
  std::string out(static_cast<size_t>(req), '\0');
  WideCharToMultiByte(CP_UTF8, 0, input.data(), static_cast<int>(input.size()),
                      out.data(), req, nullptr, nullptr);
  return out;
}

std::string GuessMimeFromPath(const std::wstring& path) {
  const std::wstring ext = ExtractLowerExtension(path);
  if (ext == L".jpg" || ext == L".jpeg") return "image/jpeg";
  if (ext == L".png") return "image/png";
  if (ext == L".webp") return "image/webp";
  if (ext == L".gif") return "image/gif";
  if (ext == L".mp4") return "video/mp4";
  if (ext == L".webm") return "video/webm";
  if (ext == L".mov") return "video/quicktime";
  if (ext == L".mp3") return "audio/mpeg";
  if (ext == L".ogg") return "audio/ogg";
  if (ext == L".wav") return "audio/wav";
  if (ext == L".pdf") return "application/pdf";
  if (ext == L".txt") return "text/plain";
  if (ext == L".zip") return "application/zip";
  return "application/octet-stream";
}

bool IsImageExtension(const std::wstring& path) {
  return GuessMimeFromPath(path).rfind("image/", 0) == 0;
}

bool IsSafeForSystemOpen(const std::wstring& path) {
  const std::wstring ext = ExtractLowerExtension(path);
  if (ext.empty() || IsBlockedExecutableExtension(ext)) return false;
  return IsAllowlistedSafeOpenExtension(ext);
}

bool QueryRegularFileSize(const std::wstring& path, int64_t* out_size) {
  if (!out_size || path.empty() || path.find(L'\0') != std::wstring::npos) return false;
  if (IsUncOrDevicePath(path) || HasEmbeddedAdsColon(path)) return false;

  const DWORD needed = GetFullPathNameW(path.c_str(), 0, nullptr, nullptr);
  if (needed == 0) return false;
  std::wstring full_path(needed, L'\0');
  const DWORD written = GetFullPathNameW(path.c_str(), needed, full_path.data(), nullptr);
  if (written == 0 || written >= needed) return false;
  full_path.resize(written);
  if (IsUncOrDevicePath(full_path) || HasEmbeddedAdsColon(full_path)) return false;

  WIN32_FILE_ATTRIBUTE_DATA data{};
  if (!GetFileAttributesExW(full_path.c_str(), GetFileExInfoStandard, &data)) return false;
  if ((data.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
    return false;
  }

  const std::wstring canon = NormalizeCanonicalExact(full_path);
  if (canon.empty() || IsUncOrDevicePath(canon) || HasEmbeddedAdsColon(canon)) return false;

  WIN32_FILE_ATTRIBUTE_DATA canon_data{};
  if (!GetFileAttributesExW(canon.c_str(), GetFileExInfoStandard, &canon_data)) return false;
  if ((canon_data.dwFileAttributes &
       (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
    return false;
  }
  ULARGE_INTEGER sz{};
  sz.LowPart = canon_data.nFileSizeLow;
  sz.HighPart = canon_data.nFileSizeHigh;
  if (sz.QuadPart > static_cast<ULONGLONG>((std::numeric_limits<int64_t>::max)())) return false;
  *out_size = static_cast<int64_t>(sz.QuadPart);
  return true;
}

bool ResolveAllowedActionFile(const std::wstring& candidate, std::wstring* out_canonical) {
  const std::wstring staging = PlatformStorageChannel::ResolveMediaStagingDirWide();
  if (ResolveContainedRegularFile(staging, candidate, out_canonical)) return true;
  const std::wstring media_cache = PlatformStorageChannel::ResolveMediaCacheDirWide();
  return ResolveContainedRegularFile(media_cache, candidate, out_canonical);
}

flutter::EncodableValue BuildPayload(const std::wstring& wide_path,
                                     const std::string& mime,
                                     int64_t size_bytes,
                                     bool is_staging) {
  flutter::EncodableMap map;
  map[flutter::EncodableValue("path")] = flutter::EncodableValue(WideToUtf8(wide_path));
  map[flutter::EncodableValue("fileName")] =
      flutter::EncodableValue(WideToUtf8(ExtractFileNameWide(wide_path)));
  map[flutter::EncodableValue("mimeType")] = flutter::EncodableValue(mime);
  map[flutter::EncodableValue("sizeBytes")] = flutter::EncodableValue(size_bytes);
  map[flutter::EncodableValue("isStaging")] = flutter::EncodableValue(is_staging);
  return flutter::EncodableValue(map);
}

bool CleanupStagingFile(const std::wstring& candidate) {
  const std::wstring staging = PlatformStorageChannel::ResolveMediaStagingDirWide();
  std::wstring cand_canon;
  if (!ResolveContainedRegularFile(staging, candidate, &cand_canon)) return false;
  return DeleteFileW(cand_canon.c_str()) == TRUE;
}

bool StreamCopyFile(const std::wstring& src, const std::wstring& dst) {
  HANDLE in = CreateFileW(src.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                          OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (in == INVALID_HANDLE_VALUE) return false;
  HANDLE out = CreateFileW(dst.c_str(), GENERIC_WRITE, 0, nullptr,
                           CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (out == INVALID_HANDLE_VALUE) {
    CloseHandle(in);
    return false;
  }
  std::vector<char> buf(kCopyChunkBytes);
  DWORD read_bytes = 0;
  bool ok = true;
  while (ReadFile(in, buf.data(), kCopyChunkBytes, &read_bytes, nullptr) && read_bytes > 0) {
    DWORD written = 0;
    if (!WriteFile(out, buf.data(), read_bytes, &written, nullptr) || written != read_bytes) {
      ok = false;
      break;
    }
  }
  CloseHandle(out);
  CloseHandle(in);
  return ok;
}

}  // namespace media_staging_win
