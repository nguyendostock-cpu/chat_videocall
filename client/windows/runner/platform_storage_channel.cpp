#include "platform_storage_channel.h"

#include <flutter/standard_method_codec.h>
#include <knownfolders.h>
#include <shlobj.h>

#include <cstdint>
#include <limits>

namespace {

std::wstring Utf8ToWide(const std::string& input) {
  if (input.empty()) return L"";
  const int req = MultiByteToWideChar(CP_UTF8, 0, input.data(), static_cast<int>(input.size()), nullptr, 0);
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

std::wstring ResolveExistingDirWide(std::wstring cursor) {
  while (!cursor.empty()) {
    const DWORD attrs = GetFileAttributesW(cursor.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES) {
      if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) return cursor;
      const size_t sep = cursor.find_last_of(L"\\/");
      if (sep != std::wstring::npos && GetFileAttributesW(cursor.substr(0, sep + 1).c_str()) != INVALID_FILE_ATTRIBUTES) {
        return cursor.substr(0, sep + 1);
      }
    }
    const size_t sep = cursor.find_last_of(L"\\/");
    if (sep == std::wstring::npos || sep == 0) break;
    if (sep == 2 && cursor[1] == L':') {
      const std::wstring root = cursor.substr(0, 3);
      return GetFileAttributesW(root.c_str()) != INVALID_FILE_ATTRIBUTES ? root : PlatformStorageChannel::ResolveAppFilesDirWide();
    }
    cursor = cursor.substr(0, sep);
  }
  return PlatformStorageChannel::ResolveAppFilesDirWide();
}

}  // namespace

PlatformStorageChannel::PlatformStorageChannel(flutter::BinaryMessenger* messenger) {
  const auto& codec = flutter::StandardMethodCodec::GetInstance();
  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/platform_storage", &codec);
  channel_->SetMethodCallHandler([this](const auto& call, auto result) { HandleMethodCall(call, std::move(result)); });
}

PlatformStorageChannel::~PlatformStorageChannel() { if (channel_) channel_->SetMethodCallHandler(nullptr); }

std::wstring PlatformStorageChannel::ResolveAppFilesDirWide() {
  PWSTR raw = nullptr;
  std::wstring base;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) && raw) {
    base.assign(raw); CoTaskMemFree(raw);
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
    const std::wstring target = ResolveExistingDirWide(req);
    ULARGE_INTEGER free_bytes{};
    if (target.empty() || !GetDiskFreeSpaceExW(target.c_str(), &free_bytes, nullptr, nullptr)) {
      result->Success(); return;
    }
    const uint64_t cap = static_cast<uint64_t>(std::numeric_limits<int64_t>::max());
    result->Success(flutter::EncodableValue(static_cast<int64_t>(free_bytes.QuadPart > cap ? cap : free_bytes.QuadPart)));
  } else {
    result->NotImplemented();
  }
}
