#ifndef CLIENT_WINDOWS_RUNNER_MEDIA_PICKER_CHANNEL_H_
#define CLIENT_WINDOWS_RUNNER_MEDIA_PICKER_CHANNEL_H_

#include <windows.h>

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>

#include <cstdint>
#include <memory>

class MediaPickerChannel {
 public:
  MediaPickerChannel(flutter::BinaryMessenger* messenger, HWND window_handle);
  ~MediaPickerChannel();

  MediaPickerChannel(const MediaPickerChannel&) = delete;
  MediaPickerChannel& operator=(const MediaPickerChannel&) = delete;

 private:
  void HandlePickerMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleActionsMethod(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleOpenDialog(
      bool visual_only,
      bool allow_video,
      int64_t max_bytes,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleReadClipboardImage(
      int64_t max_bytes,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  void HandleSaveAsFile(
      const flutter::EncodableMap* args,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  HWND hwnd_ = nullptr;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> picker_channel_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> actions_channel_;
};

#endif  // CLIENT_WINDOWS_RUNNER_MEDIA_PICKER_CHANNEL_H_
