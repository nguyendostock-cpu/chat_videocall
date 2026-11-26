#ifndef CLIENT_LINUX_MEDIA_PATH_GUARD_H_
#define CLIENT_LINUX_MEDIA_PATH_GUARD_H_

#include <string>

namespace linux_media_guard {

bool ResolveContainedRegularFile(const std::string& root_dir,
                                 const std::string& raw_path,
                                 std::string* out_canonical);

bool ResolveAllowedActionFile(const std::string& raw_path,
                              std::string* out_canonical);

bool IsBlockedExecutablePath(const std::string& path);

}  // namespace linux_media_guard

#endif  // CLIENT_LINUX_MEDIA_PATH_GUARD_H_
