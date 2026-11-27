#ifndef CLIENT_LINUX_MEDIA_PATH_GUARD_H_
#define CLIENT_LINUX_MEDIA_PATH_GUARD_H_

#include <cstdint>
#include <string>

namespace linux_media_guard {

bool ResolveContainedRegularFile(const std::string& root_dir,
                                 const std::string& raw_path,
                                 std::string* out_canonical);

bool ResolveAllowedActionFile(const std::string& raw_path,
                              std::string* out_canonical);

bool ResolveDroppedRegularFile(const std::string& raw_path,
                               std::string* out_canonical,
                               int64_t* out_size_bytes);

bool LaunchFileUri(const std::string& canon_path);

bool ShowItemInFileManager(const std::string& canon_path);

bool IsBlockedExecutablePath(const std::string& path);

}  // namespace linux_media_guard

#endif  // CLIENT_LINUX_MEDIA_PATH_GUARD_H_
