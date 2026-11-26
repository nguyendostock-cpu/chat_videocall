#ifndef CLIENT_WINDOWS_RUNNER_MEDIA_STAGING_WIN_H_
#define CLIENT_WINDOWS_RUNNER_MEDIA_STAGING_WIN_H_

#include <windows.h>

#include <flutter/encodable_value.h>

#include <cstddef>
#include <cstdint>
#include <string>

namespace media_staging_win {

std::wstring Utf8ToWide(const std::string& input);
std::string WideToUtf8(const std::wstring& input);
std::string GuessMimeFromPath(const std::wstring& path);
bool IsImageExtension(const std::wstring& path);
bool IsSafeForSystemOpen(const std::wstring& path);
bool QueryRegularFileSize(const std::wstring& path, int64_t* out_size);
bool ResolveAllowedActionFile(const std::wstring& candidate, std::wstring* out_canonical);
flutter::EncodableValue BuildPayload(const std::wstring& wide_path,
                                     const std::string& mime,
                                     int64_t size_bytes,
                                     bool is_staging);
bool CleanupStagingFile(const std::wstring& candidate);
bool StreamCopyFile(const std::wstring& src, const std::wstring& dst);
bool WriteDibToBmpFile(const void* dib_ptr,
                       size_t dib_size,
                       const std::wstring& dest_path,
                       int64_t max_bytes,
                       int64_t* out_written,
                       bool* out_too_large);

}  // namespace media_staging_win

#endif  // CLIENT_WINDOWS_RUNNER_MEDIA_STAGING_WIN_H_
