#include "media_picker_channel.h"

#include <flutter/standard_method_codec.h>
#include <shellapi.h>
#include <shobjidl.h>

#include <string>

#include "media_staging_win.h"
#include "platform_storage_channel.h"

namespace {

constexpr int64_t kDefaultMaxBytes = 25LL * 1024LL * 1024LL;

class ComInitGuard {
 public:
  ComInitGuard() {
    const HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (SUCCEEDED(hr)) { should_uninit_ = true; usable_ = true; }
    else if (hr == RPC_E_CHANGED_MODE) { usable_ = true; }
  }
  ~ComInitGuard() { if (should_uninit_) CoUninitialize(); }
  bool ok() const { return usable_; }

 private:
  bool should_uninit_ = false;
  bool usable_ = false;
};

std::string ArgStr(const flutter::EncodableMap* args, const char* key) {
  if (!args) return "";
  auto it = args->find(flutter::EncodableValue(key));
  if (it != args->end()) if (const auto* val = std::get_if<std::string>(&it->second)) return *val;
  return "";
}

bool ArgBool(const flutter::EncodableMap* args, const char* key, bool fallback) {
  if (!args) return fallback;
  auto it = args->find(flutter::EncodableValue(key));
  if (it != args->end()) if (const auto* val = std::get_if<bool>(&it->second)) return *val;
  return fallback;
}

int64_t ArgMaxBytes(const flutter::EncodableMap* args) {
  if (!args) return kDefaultMaxBytes;
  auto it = args->find(flutter::EncodableValue("maxBytes"));
  if (it == args->end()) return kDefaultMaxBytes;
  int64_t val = 0;
  if (const auto* v64 = std::get_if<int64_t>(&it->second)) val = *v64;
  else if (const auto* v32 = std::get_if<int32_t>(&it->second)) val = static_cast<int64_t>(*v32);
  return val > 0 ? val : kDefaultMaxBytes;
}

std::wstring ExtractDialogResultPath(IFileDialog* dialog) {
  IShellItem* item = nullptr;
  PWSTR raw = nullptr;
  std::wstring out;
  if (SUCCEEDED(dialog->GetResult(&item)) && item) {
    if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &raw)) && raw) {
      out.assign(raw);
      CoTaskMemFree(raw);
    }
    item->Release();
  }
  return out;
}

}  // namespace

MediaPickerChannel::MediaPickerChannel(flutter::BinaryMessenger* messenger, HWND window_handle)
    : hwnd_(window_handle) {
  const auto& codec = flutter::StandardMethodCodec::GetInstance();
  picker_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/media_picker", &codec);
  picker_channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    HandlePickerMethod(call, std::move(result));
  });
  actions_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/media_actions", &codec);
  actions_channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    HandleActionsMethod(call, std::move(result));
  });
}

MediaPickerChannel::~MediaPickerChannel() {
  if (picker_channel_) picker_channel_->SetMethodCallHandler(nullptr);
  if (actions_channel_) actions_channel_->SetMethodCallHandler(nullptr);
}

void MediaPickerChannel::HandlePickerMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();
  if (method == "pickVisualMedia") {
    HandleOpenDialog(true, ArgBool(args, "allowVideo", true), ArgMaxBytes(args), std::move(result));
  } else if (method == "pickDocument") {
    HandleOpenDialog(false, false, ArgMaxBytes(args), std::move(result));
  } else if (method == "capturePhoto") {
    result->Error("UNAVAILABLE", "Camera capture is unavailable on desktop");
  } else if (method == "readClipboardImage") {
    HandleReadClipboardImage(ArgMaxBytes(args), std::move(result));
  } else if (method == "cleanupStagingFile") {
    const bool deleted = media_staging_win::CleanupStagingFile(
        media_staging_win::Utf8ToWide(ArgStr(args, "path")));
    result->Success(flutter::EncodableValue(deleted));
  } else {
    result->NotImplemented();
  }
}

void MediaPickerChannel::HandleActionsMethod(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();
  if (method == "openWithSystemApp") {
    const std::string raw_path = ArgStr(args, "path");
    if (raw_path.empty()) {
      result->Error("INVALID_ARGUMENT", "File path is required");
      return;
    }
    const std::wstring wide = media_staging_win::Utf8ToWide(raw_path);
    std::wstring canon;
    if (!media_staging_win::ResolveAllowedActionFile(wide, &canon)) {
      result->Error("PERMISSION_DENIED", "File path is outside allowed media directories");
      return;
    }
    if (!media_staging_win::IsSafeForSystemOpen(wide) ||
        !media_staging_win::IsSafeForSystemOpen(canon)) {
      result->Error("BLOCKED_EXECUTABLE_TYPE",
                    "File type cannot be opened directly; use Save As instead");
      return;
    }
    HINSTANCE res = ShellExecuteW(hwnd_, L"open", canon.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
    result->Success(flutter::EncodableValue(reinterpret_cast<INT_PTR>(res) > 32));
  } else if (method == "saveAsFile") {
    HandleSaveAsFile(args, std::move(result));
  } else if (method == "shareFile") {
    const std::string raw_path = ArgStr(args, "path");
    if (raw_path.empty()) {
      result->Error("INVALID_ARGUMENT", "File path is required");
      return;
    }
    const std::wstring wide = media_staging_win::Utf8ToWide(raw_path);
    std::wstring canon;
    if (!media_staging_win::ResolveAllowedActionFile(wide, &canon)) {
      result->Error("PERMISSION_DENIED", "File path is outside allowed media directories");
      return;
    }
    const std::wstring params = L"/select,\"" + canon + L"\"";
    HINSTANCE res = ShellExecuteW(hwnd_, L"open", L"explorer.exe", params.c_str(), nullptr, SW_SHOWNORMAL);
    result->Success(flutter::EncodableValue(reinterpret_cast<INT_PTR>(res) > 32));
  } else {
    result->NotImplemented();
  }
}

void MediaPickerChannel::HandleOpenDialog(
    bool visual_only, bool allow_video, int64_t max_bytes,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  ComInitGuard com;
  if (!com.ok()) { result->Error("UNAVAILABLE", "COM initialization failed"); return; }
  IFileOpenDialog* dialog = nullptr;
  if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&dialog))) || !dialog) {
    result->Error("UNAVAILABLE", "Unable to create file open dialog");
    return;
  }
  DWORD opts = 0;
  if (SUCCEEDED(dialog->GetOptions(&opts))) {
    dialog->SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
  }
  const COMDLG_FILTERSPEC visual_spec[] = {
      allow_video
          ? COMDLG_FILTERSPEC{L"Images & Videos", L"*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp;*.mp4;*.webm;*.mov"}
          : COMDLG_FILTERSPEC{L"Images", L"*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp"},
  };
  const COMDLG_FILTERSPEC doc_spec[] = {{L"All Files", L"*.*"}};
  dialog->SetFileTypes(1, visual_only ? visual_spec : doc_spec);

  const HRESULT hr = dialog->Show(hwnd_);
  if (hr == HRESULT_FROM_WIN32(ERROR_CANCELLED)) { dialog->Release(); result->Success(); return; }
  if (FAILED(hr)) { dialog->Release(); result->Error("PICKER_FAILED", "File dialog failed"); return; }
  const std::wstring picked = ExtractDialogResultPath(dialog);
  dialog->Release();
  if (picked.empty()) { result->Success(); return; }
  int64_t size_bytes = 0;
  if (!media_staging_win::QueryRegularFileSize(picked, &size_bytes)) {
    result->Error("IO_ERROR", "Unable to inspect selected file");
    return;
  }
  if (size_bytes > max_bytes) {
    result->Error("PAYLOAD_TOO_LARGE", "Selected file exceeds maxBytes limit");
    return;
  }
  result->Success(media_staging_win::BuildPayload(
      picked, media_staging_win::GuessMimeFromPath(picked), size_bytes, false));
}

void MediaPickerChannel::HandleReadClipboardImage(
    int64_t max_bytes,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  if (!OpenClipboard(hwnd_)) { result->Success(); return; }
  if (IsClipboardFormatAvailable(CF_HDROP)) {
    HDROP hdrop = static_cast<HDROP>(GetClipboardData(CF_HDROP));
    const UINT len = hdrop ? DragQueryFileW(hdrop, 0, nullptr, 0) : 0;
    if (len > 0) {
      std::wstring path(len + 1, L'\0');
      DragQueryFileW(hdrop, 0, path.data(), len + 1);
      path.resize(len);
      CloseClipboard();
      int64_t size_bytes = 0;
      if (!media_staging_win::IsImageExtension(path) ||
          !media_staging_win::QueryRegularFileSize(path, &size_bytes)) {
        result->Success(); return;
      }
      if (size_bytes > max_bytes) {
        result->Error("PAYLOAD_TOO_LARGE", "Clipboard image exceeds maxBytes limit"); return;
      }
      result->Success(media_staging_win::BuildPayload(
          path, media_staging_win::GuessMimeFromPath(path), size_bytes, false));
      return;
    }
  }
  if (IsClipboardFormatAvailable(CF_DIB)) {
    HGLOBAL hmem = GetClipboardData(CF_DIB);
    const void* dib_ptr = hmem ? GlobalLock(hmem) : nullptr;
    const size_t dib_size = hmem ? GlobalSize(hmem) : 0;
    const std::wstring staging = PlatformStorageChannel::ResolveMediaStagingDirWide();
    const std::wstring dest = staging + L"\\clipboard_" + std::to_wstring(GetTickCount64()) + L".bmp";
    int64_t written = 0;
    bool too_large = false;
    const bool ok = !staging.empty() &&
                    media_staging_win::WriteDibToBmpFile(dib_ptr, dib_size, dest, max_bytes, &written, &too_large);
    if (dib_ptr) GlobalUnlock(hmem);
    CloseClipboard();
    if (too_large) { result->Error("PAYLOAD_TOO_LARGE", "Clipboard image exceeds maxBytes limit"); return; }
    if (!ok) { result->Success(); return; }
    result->Success(media_staging_win::BuildPayload(dest, "image/bmp", written, true));
    return;
  }
  CloseClipboard();
  result->Success();
}

void MediaPickerChannel::HandleSaveAsFile(
    const flutter::EncodableMap* args,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const std::string raw_source = ArgStr(args, "sourcePath");
  if (raw_source.empty()) {
    result->Error("INVALID_ARGUMENT", "Source file path is required");
    return;
  }
  const std::wstring source = media_staging_win::Utf8ToWide(raw_source);
  std::wstring canon_source;
  if (!media_staging_win::ResolveAllowedActionFile(source, &canon_source)) {
    result->Error("PERMISSION_DENIED", "Source file is outside allowed media directories");
    return;
  }
  ComInitGuard com;
  if (!com.ok()) { result->Error("UNAVAILABLE", "COM initialization failed"); return; }
  IFileSaveDialog* dialog = nullptr;
  if (FAILED(CoCreateInstance(CLSID_FileSaveDialog, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&dialog))) || !dialog) {
    result->Error("UNAVAILABLE", "Unable to create save dialog");
    return;
  }
  DWORD opts = 0;
  if (SUCCEEDED(dialog->GetOptions(&opts))) {
    dialog->SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
  }
  const std::wstring suggested = media_staging_win::Utf8ToWide(ArgStr(args, "suggestedFileName"));
  if (!suggested.empty()) dialog->SetFileName(suggested.c_str());
  const HRESULT hr = dialog->Show(hwnd_);
  if (hr == HRESULT_FROM_WIN32(ERROR_CANCELLED)) { dialog->Release(); result->Success(); return; }
  if (FAILED(hr)) { dialog->Release(); result->Error("SAVE_FAILED", "Save dialog failed"); return; }
  const std::wstring dest = ExtractDialogResultPath(dialog);
  dialog->Release();
  if (dest.empty()) { result->Success(); return; }
  if (!media_staging_win::StreamCopyFile(canon_source, dest)) {
    result->Error("SAVE_FAILED", "Unable to write destination file");
    return;
  }
  result->Success(flutter::EncodableValue(media_staging_win::WideToUtf8(dest)));
}
