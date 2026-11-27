#ifndef CLIENT_WINDOWS_RUNNER_DIB_PNG_ENCODER_WIN_H_
#define CLIENT_WINDOWS_RUNNER_DIB_PNG_ENCODER_WIN_H_

#include <windows.h>

#include <cstddef>
#include <cstdint>
#include <string>

namespace media_staging_win {

bool WriteDibToPngFile(const void* dib_ptr,
                       size_t dib_size,
                       const std::wstring& dest_path,
                       int64_t max_bytes,
                       int64_t* out_written,
                       bool* out_too_large);

}  // namespace media_staging_win

#endif  // CLIENT_WINDOWS_RUNNER_DIB_PNG_ENCODER_WIN_H_
