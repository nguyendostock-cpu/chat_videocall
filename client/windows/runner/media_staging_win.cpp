#include "media_staging_win.h"

#include <algorithm>
#include <cwctype>
#include <vector>

#include "platform_storage_channel.h"

namespace media_staging_win {

namespace {

constexpr DWORD kCopyChunkBytes = 64 * 1024;

std::wstring LowerWide(std::wstring value) {
  std::transform(value.begin(), value.end(), value.begin(),
                 [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
  return value;
}

std::wstring ExtractFileNameWide(const std::wstring& path) {
  const size_t sep = path.find_last_of(L"\\/");
  return sep == std::wstring::npos ? path : path.substr(sep + 1);
}

std::wstring NormalizeCanonicalPath(const std::wstring& path) {
  HANDLE h = CreateFileW(path.c_str(), 0,
                         FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                         nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr);
  std::wstring resolved;
  if (h != INVALID_HANDLE_VALUE) {
    DWORD needed = GetFinalPathNameByHandleW(h, nullptr, 0, FILE_NAME_NORMALIZED);
    if (needed > 0) {
      std::wstring buf(needed, L'\0');
      DWORD written = GetFinalPathNameByHandleW(h, buf.data(), needed, FILE_NAME_NORMALIZED);
      if (written > 0 && written < needed) { buf.resize(written); resolved = std::move(buf); }
    }
    CloseHandle(h);
  }
  if (resolved.empty()) {
    DWORD needed = GetFullPathNameW(path.c_str(), 0, nullptr, nullptr);
    if (needed > 0) {
      std::wstring buf(needed, L'\0');
      DWORD written = GetFullPathNameW(path.c_str(), needed, buf.data(), nullptr);
      if (written > 0 && written < needed) { buf.resize(written); resolved = std::move(buf); }
    }
  }
  if (resolved.rfind(L"\\\\?\\UNC\\", 0) == 0) resolved = L"\\\\" + resolved.substr(8);
  else if (resolved.rfind(L"\\\\?\\", 0) == 0) resolved = resolved.substr(4);
  return LowerWide(resolved);
}

}  // namespace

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

std::string GuessMimeFromPath(const std::wstring& path) {
  const size_t dot = path.find_last_of(L'.');
  if (dot == std::wstring::npos) return "application/octet-stream";
  const std::wstring ext = LowerWide(path.substr(dot));
  if (ext == L".jpg" || ext == L".jpeg") return "image/jpeg";
  if (ext == L".png") return "image/png";
  if (ext == L".webp") return "image/webp";
  if (ext == L".gif") return "image/gif";
  if (ext == L".bmp") return "image/bmp";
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

bool QueryRegularFileSize(const std::wstring& path, int64_t* out_size) {
  WIN32_FILE_ATTRIBUTE_DATA data{};
  if (!GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &data)) return false;
  if ((data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) return false;
  ULARGE_INTEGER sz{};
  sz.LowPart = data.nFileSizeLow;
  sz.HighPart = data.nFileSizeHigh;
  *out_size = static_cast<int64_t>(sz.QuadPart);
  return true;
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
  if (candidate.empty()) return false;
  const DWORD attrs = GetFileAttributesW(candidate.c_str());
  if (attrs == INVALID_FILE_ATTRIBUTES) return false;
  if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) return false;
  const std::wstring staging = PlatformStorageChannel::ResolveMediaStagingDirWide();
  if (staging.empty()) return false;
  std::wstring root_canon = NormalizeCanonicalPath(staging);
  const std::wstring cand_canon = NormalizeCanonicalPath(candidate);
  if (root_canon.empty() || cand_canon.empty()) return false;
  if (root_canon.back() != L'\\') root_canon.push_back(L'\\');
  if (cand_canon.rfind(root_canon, 0) != 0 || cand_canon.size() <= root_canon.size()) return false;
  return DeleteFileW(candidate.c_str()) == TRUE;
}

bool StreamCopyFile(const std::wstring& src, const std::wstring& dst) {
  HANDLE in = CreateFileW(src.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                          OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (in == INVALID_HANDLE_VALUE) return false;
  HANDLE out = CreateFileW(dst.c_str(), GENERIC_WRITE, 0, nullptr,
                           CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (out == INVALID_HANDLE_VALUE) { CloseHandle(in); return false; }
  std::vector<char> buf(kCopyChunkBytes);
  DWORD read_bytes = 0;
  bool ok = true;
  while (ReadFile(in, buf.data(), kCopyChunkBytes, &read_bytes, nullptr) && read_bytes > 0) {
    DWORD written = 0;
    if (!WriteFile(out, buf.data(), read_bytes, &written, nullptr) || written != read_bytes) {
      ok = false; break;
    }
  }
  CloseHandle(out);
  CloseHandle(in);
  return ok;
}

bool WriteDibToBmpFile(const void* dib_ptr, size_t dib_size,
                       const std::wstring& dest_path, int64_t max_bytes,
                       int64_t* out_written, bool* out_too_large) {
  *out_too_large = false;
  if (!dib_ptr || dib_size < sizeof(BITMAPINFOHEADER)) return false;
  const auto* hdr = reinterpret_cast<const BITMAPINFOHEADER*>(dib_ptr);
  if (hdr->biSize < sizeof(BITMAPINFOHEADER) || hdr->biSize > dib_size) return false;
  DWORD color_bytes = 0;
  if (hdr->biClrUsed > 0) color_bytes = hdr->biClrUsed * sizeof(RGBQUAD);
  else if (hdr->biBitCount > 0 && hdr->biBitCount <= 8) {
    color_bytes = static_cast<DWORD>((1ULL << hdr->biBitCount) * sizeof(RGBQUAD));
  } else if (hdr->biCompression == BI_BITFIELDS && hdr->biSize == sizeof(BITMAPINFOHEADER)) {
    color_bytes = 3 * sizeof(DWORD);
  }
  const int64_t total = static_cast<int64_t>(sizeof(BITMAPFILEHEADER) + dib_size);
  if (dib_size > 0x7FFFFFFFU || total > max_bytes) { *out_too_large = true; return false; }
  BITMAPFILEHEADER file_hdr{};
  file_hdr.bfType = 0x4D42;
  file_hdr.bfSize = static_cast<DWORD>(total);
  file_hdr.bfOffBits = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + hdr->biSize + color_bytes);
  HANDLE out = CreateFileW(dest_path.c_str(), GENERIC_WRITE, 0, nullptr,
                           CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (out == INVALID_HANDLE_VALUE) return false;
  DWORD w1 = 0, w2 = 0;
  const bool ok = WriteFile(out, &file_hdr, sizeof(file_hdr), &w1, nullptr) == TRUE &&
                  w1 == sizeof(file_hdr) &&
                  WriteFile(out, dib_ptr, static_cast<DWORD>(dib_size), &w2, nullptr) == TRUE &&
                  w2 == dib_size;
  CloseHandle(out);
  if (!ok) { DeleteFileW(dest_path.c_str()); return false; }
  *out_written = total;
  return true;
}

}  // namespace media_staging_win
