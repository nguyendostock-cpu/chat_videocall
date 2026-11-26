#ifndef CLIENT_WINDOWS_RUNNER_PLATFORM_STORAGE_CHANNEL_H_
#define CLIENT_WINDOWS_RUNNER_PLATFORM_STORAGE_CHANNEL_H_

#include <windows.h>

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>

#include <memory>
#include <string>

class PlatformStorageChannel {
 public:
  explicit PlatformStorageChannel(flutter::BinaryMessenger* messenger);
  ~PlatformStorageChannel();

  PlatformStorageChannel(const PlatformStorageChannel&) = delete;
  PlatformStorageChannel& operator=(const PlatformStorageChannel&) = delete;

  static std::wstring ResolveAppFilesDirWide();
  static std::wstring ResolveMediaCacheDirWide();
  static std::wstring ResolveMediaStagingDirWide();

 private:
  void HandleMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // CLIENT_WINDOWS_RUNNER_PLATFORM_STORAGE_CHANNEL_H_
