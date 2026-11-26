#include "platform_storage_channel.h"

#include <flutter/standard_method_codec.h>
#include <knownfolders.h>
#include <shlobj.h>

#include <algorithm>
#include <cstdint>
#include <cwctype>
#include <limits>

namespace {

std::wstring LowerWide(std::wstring value) {
  std::transform(value.begin(), value.end(), value.begin(),
                 [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
  return value;
}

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

bool IsUncOrDevicePath(const std::wstring& path) {
  if (path.size() < 2) return false;
  return (path[0] == L'\\' && path[1] == L'\\') || (path[0] == L'/' && path[1] == L'/');
}

std::wstring StripExtendedPrefix(std::wstring path) {
  if (path.rfind(L"\\\\?\\UNC\\", 0) == 0) return L"\\\\" + path.substr(8);
  if (path.rfind(L"\\\\?\\", 0) == 0) return path.substr(4);
  return path;
}

std::wstring NormalizeCanonicalExistingWide(const std::wstring& path) {
  if (path.empty()) return L"";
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
      resolved = StripExtendedPrefix(std::move(buf));
    }
  }
  CloseHandle(h);
  if (IsUncOrDevicePath(resolved)) return L"";
  while (resolved.size() > 3 && resolved.back() == L'\\') resolved.pop_back();
  return LowerWide(std::move(resolved));
}

bool IsWithinRootLower(const std::wstring& cand_lower, const std::wstring& root_lower) {
  if (cand_lower.empty() || root_lower.empty()) return false;
  if (cand_lower == root_lower) return true;
  std::wstring prefix = root_lower;
  if (prefix.back() != L'\\') prefix.push_back(L'\\');
  return cand_lower.rfind(prefix, 0) == 0;
}

std::wstring ResolveExistingDirInAppSandboxWide(const std::wstring& requested) {
  const std::wstring app_files = PlatformStorageChannel::ResolveAppFilesDirWide();
  const std::wstring staging = PlatformStorageChannel::ResolveMediaStagingDirWide();
  if (requested.empty() || IsUncOrDevicePath(requested) ||
      requested.find(L'\0') != std::wstring::npos) {
    return app_files;
  }

  const DWORD needed = GetFullPathNameW(requested.c_str(), 0, nullptr, nullptr);
  if (needed == 0) return app_files;
  std::wstring cursor(needed, L'\0');
  const DWORD written = GetFullPathNameW(requested.c_str(), needed, cursor.data(), nullptr);
  if (written == 0 || written >= needed) return app_files;
  cursor.resize(written);
  if (IsUncOrDevicePath(cursor)) return app_files;

  const std::wstring app_root_lower = NormalizeCanonicalExistingWide(app_files);
  const std::wstring staging_root_lower = NormalizeCanonicalExistingWide(staging);
  for (int depth = 0; depth < 128 && !cursor.empty(); ++depth) {
    const DWORD attrs = GetFileAttributesW(cursor.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES) {
      std::wstring dir = cursor;
      if ((attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        const size_t sep = cursor.find_last_of(L"\\/");
        if (sep == std::wstring::npos) break;
        dir = cursor.substr(0, sep + 1);
      }
      const std::wstring dir_lower = NormalizeCanonicalExistingWide(dir);
      if (IsWithinRootLower(dir_lower, app_root_lower) ||
          IsWithinRootLower(dir_lower, staging_root_lower)) {
        return dir;
      }
      return app_files;
    }
    const size_t sep = cursor.find_last_of(L"\\/");
    if (sep == std::wstring::npos || sep <= 2) break;
    cursor = cursor.substr(0, sep);
  }
  return app_files;
}

}  // namespace

PlatformStorageChannel::PlatformStorageChannel(flutter::BinaryMessenger* messenger) {
  const auto& codec = flutter::StandardMethodCodec::GetInstance();
  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/platform_storage", &codec);
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    HandleMethodCall(call, std::move(result));
  });
}

PlatformStorageChannel::~PlatformStorageChannel() {
  if (channel_) channel_->SetMethodCallHandler(nullptr);
}

std::wstring PlatformStorageChannel::ResolveAppFilesDirWide() {
  PWSTR raw = nullptr;
  std::wstring base;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) && raw) {
    base.assign(raw);
    CoTaskMemFree(raw);
  } else {
    wchar_t buf[MAX_PATH + 1] = {};
    const DWORD len = GetTempPathW(MAX_PATH, buf);
    if (len > 0 && len <= MAX_PATH) {
      base.assign(buf, len);
      while (!base.empty() && (base.back() == L'\\' || base.back() == L'/')) base.pop_back();
    }
  }
  if (base.empty()) return L"";
  base += L"\\chat_videocall";
  CreateDirectoryW(base.c_str(), nullptr);
  return base;
}

std::wstring PlatformStorageChannel::ResolveMediaCacheDirWide() {
  const std::wstring app_dir = ResolveAppFilesDirWide();
  if (app_dir.empty()) return L"";
  return app_dir + L"\\media_cache";
}

std::wstring PlatformStorageChannel::ResolveMediaStagingDirWide() {
  wchar_t buf[MAX_PATH + 1] = {};
  const DWORD len = GetTempPathW(MAX_PATH, buf);
  if (len == 0 || len > MAX_PATH) return L"";
  std::wstring root(buf, len);
  while (!root.empty() && (root.back() == L'\\' || root.back() == L'/')) root.pop_back();
  root += L"\\chat_videocall";
  CreateDirectoryW(root.c_str(), nullptr);
  std::wstring staging = root + L"\\media_staging";
  CreateDirectoryW(staging.c_str(), nullptr);
  return staging;
}

void PlatformStorageChannel::HandleMethodCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const std::string& method = call.method_name();
  if (method == "getAppFilesDir") {
    const std::string path = WideToUtf8(ResolveAppFilesDirWide());
    if (path.empty()) result->Error("STORAGE_UNAVAILABLE", "Unable to resolve LocalAppData dir");
    else result->Success(flutter::EncodableValue(path));
  } else if (method == "getMediaStagingDir") {
    const std::string path = WideToUtf8(ResolveMediaStagingDirWide());
    if (path.empty()) result->Error("STORAGE_UNAVAILABLE", "Unable to resolve media_staging dir");
    else result->Success(flutter::EncodableValue(path));
  } else if (method == "excludeFromBackup") {
    result->Success(flutter::EncodableValue(true));
  } else if (method == "getAvailableDiskBytes") {
    std::wstring req;
    if (const auto* args = std::get_if<flutter::EncodableMap>(call.arguments())) {
      if (auto it = args->find(flutter::EncodableValue("path")); it != args->end()) {
        if (const auto* s = std::get_if<std::string>(&it->second)) req = Utf8ToWide(*s);
      }
    }
    const std::wstring target = ResolveExistingDirInAppSandboxWide(req);
    ULARGE_INTEGER free_bytes{};
    if (target.empty() || !GetDiskFreeSpaceExW(target.c_str(), &free_bytes, nullptr, nullptr)) {
      result->Success();
      return;
    }
    const uint64_t cap = static_cast<uint64_t>(std::numeric_limits<int64_t>::max());
    result->Success(flutter::EncodableValue(
        static_cast<int64_t>(free_bytes.QuadPart > cap ? cap : free_bytes.QuadPart)));
  } else {
    result->NotImplemented();
  }
}
