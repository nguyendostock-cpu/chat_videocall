#include "dib_png_encoder_win.h"

#include <objbase.h>
#include <wincodec.h>

#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <limits>

namespace media_staging_win {

namespace {

constexpr int32_t kMaxImageDimensionPx = 8192;

class ComInitGuard {
 public:
  ComInitGuard() {
    const HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (SUCCEEDED(hr)) {
      should_uninit_ = true;
      usable_ = true;
    } else if (hr == RPC_E_CHANGED_MODE) {
      usable_ = true;
    }
  }
  ~ComInitGuard() {
    if (should_uninit_) CoUninitialize();
  }
  bool ok() const { return usable_; }

 private:
  bool should_uninit_ = false;
  bool usable_ = false;
};

template <typename T>
class ScopedComPtr {
 public:
  ScopedComPtr() = default;
  ~ScopedComPtr() { Reset(); }
  ScopedComPtr(const ScopedComPtr&) = delete;
  ScopedComPtr& operator=(const ScopedComPtr&) = delete;

  void Reset() {
    if (ptr_) {
      ptr_->Release();
      ptr_ = nullptr;
    }
  }
  T** Put() {
    Reset();
    return &ptr_;
  }
  T* Get() const { return ptr_; }
  T* operator->() const { return ptr_; }
  explicit operator bool() const { return ptr_ != nullptr; }

 private:
  T* ptr_ = nullptr;
};

bool EncodeHbitmapToPng(HBITMAP hbm, UINT width, UINT height, const std::wstring& dest_path) {
  ComInitGuard com;
  if (!com.ok()) return false;

  ScopedComPtr<IWICImagingFactory> factory;
  if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(factory.Put()))) || !factory) {
    return false;
  }

  ScopedComPtr<IWICBitmap> wic_bitmap;
  if (FAILED(factory->CreateBitmapFromHBITMAP(
          hbm, nullptr, WICBitmapIgnoreAlpha, wic_bitmap.Put())) || !wic_bitmap) {
    return false;
  }

  ScopedComPtr<IWICStream> stream;
  if (FAILED(factory->CreateStream(stream.Put())) || !stream) return false;
  if (FAILED(stream->InitializeFromFilename(dest_path.c_str(), GENERIC_WRITE))) return false;

  ScopedComPtr<IWICBitmapEncoder> encoder;
  if (FAILED(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, encoder.Put())) ||
      !encoder) {
    return false;
  }
  if (FAILED(encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache))) return false;

  ScopedComPtr<IWICBitmapFrameEncode> frame;
  if (FAILED(encoder->CreateNewFrame(frame.Put(), nullptr)) || !frame) return false;
  if (FAILED(frame->Initialize(nullptr))) return false;
  if (FAILED(frame->SetSize(width, height))) return false;

  WICPixelFormatGUID pixel_fmt = GUID_WICPixelFormat24bppBGR;
  if (FAILED(frame->SetPixelFormat(&pixel_fmt))) return false;
  if (FAILED(frame->WriteSource(wic_bitmap.Get(), nullptr))) return false;
  if (FAILED(frame->Commit())) return false;
  if (FAILED(encoder->Commit())) return false;
  return true;
}

bool ValidateDibAndComputePixelOffset(const void* dib_ptr,
                                      size_t dib_size,
                                      int32_t* out_width,
                                      int32_t* out_abs_height,
                                      size_t* out_pixel_offset) {
  if (!dib_ptr || dib_size < sizeof(BITMAPINFOHEADER)) return false;
  const auto* hdr = reinterpret_cast<const BITMAPINFOHEADER*>(dib_ptr);
  if (hdr->biSize < sizeof(BITMAPINFOHEADER) || hdr->biSize > dib_size) return false;
  if (hdr->biPlanes != 1) return false;
  if (hdr->biWidth <= 0 || hdr->biWidth > kMaxImageDimensionPx) return false;

  const int32_t raw_height = static_cast<int32_t>(hdr->biHeight);
  if (raw_height == (std::numeric_limits<int32_t>::min)()) return false;
  const int32_t abs_height = std::abs(raw_height);
  if (abs_height <= 0 || abs_height > kMaxImageDimensionPx) return false;

  const WORD bpp = hdr->biBitCount;
  const size_t remaining_after_hdr = dib_size - static_cast<size_t>(hdr->biSize);
  uint64_t color_bytes64 = 0;
  if (hdr->biCompression == BI_BITFIELDS) {
    if (bpp != 16 && bpp != 32) return false;
    if (hdr->biSize == sizeof(BITMAPINFOHEADER)) {
      color_bytes64 += uint64_t{3} * sizeof(DWORD);
      if (remaining_after_hdr < color_bytes64) return false;
    }
    if (hdr->biClrUsed > 0) {
      const size_t rem_palette = remaining_after_hdr - static_cast<size_t>(color_bytes64);
      if (hdr->biClrUsed > rem_palette / sizeof(RGBQUAD)) return false;
      color_bytes64 += static_cast<uint64_t>(hdr->biClrUsed) * sizeof(RGBQUAD);
    }
  } else if (hdr->biCompression == BI_RGB) {
    if (bpp != 1 && bpp != 4 && bpp != 8 && bpp != 16 && bpp != 24 && bpp != 32) return false;
    if (hdr->biClrUsed > 0) {
      if (hdr->biClrUsed > remaining_after_hdr / sizeof(RGBQUAD)) return false;
      color_bytes64 = static_cast<uint64_t>(hdr->biClrUsed) * sizeof(RGBQUAD);
    } else if (bpp <= 8) {
      color_bytes64 = (uint64_t{1} << bpp) * sizeof(RGBQUAD);
    }
  } else {
    return false;
  }

  const uint64_t pixel_offset64 = uint64_t{hdr->biSize} + color_bytes64;
  if (pixel_offset64 > static_cast<uint64_t>(dib_size)) return false;

  const uint64_t row_bits = static_cast<uint64_t>(hdr->biWidth) * static_cast<uint64_t>(bpp);
  const uint64_t row_stride = ((row_bits + 31ULL) / 32ULL) * 4ULL;
  const uint64_t required_pixels = row_stride * static_cast<uint64_t>(abs_height);
  if (required_pixels > static_cast<uint64_t>(dib_size) - pixel_offset64) return false;

  *out_width = hdr->biWidth;
  *out_abs_height = abs_height;
  *out_pixel_offset = static_cast<size_t>(pixel_offset64);
  return true;
}

}  // namespace

bool WriteDibToPngFile(const void* dib_ptr,
                       size_t dib_size,
                       const std::wstring& dest_path,
                       int64_t max_bytes,
                       int64_t* out_written,
                       bool* out_too_large) {
  if (out_too_large) *out_too_large = false;
  if (out_written) *out_written = 0;
  if (!out_written || !out_too_large || dest_path.empty() || max_bytes <= 0) return false;

  int32_t width = 0;
  int32_t abs_height = 0;
  size_t pixel_offset = 0;
  if (!ValidateDibAndComputePixelOffset(dib_ptr, dib_size, &width, &abs_height, &pixel_offset)) {
    return false;
  }

  BITMAPINFO dst_bmi{};
  dst_bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
  dst_bmi.bmiHeader.biWidth = width;
  dst_bmi.bmiHeader.biHeight = -abs_height;
  dst_bmi.bmiHeader.biPlanes = 1;
  dst_bmi.bmiHeader.biBitCount = 32;
  dst_bmi.bmiHeader.biCompression = BI_RGB;

  HDC mem_dc = CreateCompatibleDC(nullptr);
  if (!mem_dc) return false;
  void* dst_bits = nullptr;
  HBITMAP hbm = CreateDIBSection(mem_dc, &dst_bmi, DIB_RGB_COLORS, &dst_bits, nullptr, 0);
  if (!hbm || !dst_bits) {
    if (hbm) DeleteObject(hbm);
    DeleteDC(mem_dc);
    return false;
  }

  const auto* pixel_ptr = static_cast<const uint8_t*>(dib_ptr) + pixel_offset;
  const int copied = SetDIBits(mem_dc, hbm, 0, static_cast<UINT>(abs_height), pixel_ptr,
                               reinterpret_cast<const BITMAPINFO*>(dib_ptr), DIB_RGB_COLORS);
  DeleteDC(mem_dc);
  if (copied <= 0) {
    DeleteObject(hbm);
    return false;
  }

  const bool encoded =
      EncodeHbitmapToPng(hbm, static_cast<UINT>(width), static_cast<UINT>(abs_height), dest_path);
  DeleteObject(hbm);
  if (!encoded) {
    DeleteFileW(dest_path.c_str());
    return false;
  }

  WIN32_FILE_ATTRIBUTE_DATA data{};
  if (!GetFileAttributesExW(dest_path.c_str(), GetFileExInfoStandard, &data) ||
      (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
    DeleteFileW(dest_path.c_str());
    return false;
  }
  ULARGE_INTEGER sz{};
  sz.LowPart = data.nFileSizeLow;
  sz.HighPart = data.nFileSizeHigh;
  if (sz.QuadPart == 0 ||
      sz.QuadPart > static_cast<ULONGLONG>((std::numeric_limits<int64_t>::max)())) {
    DeleteFileW(dest_path.c_str());
    return false;
  }

  const int64_t written = static_cast<int64_t>(sz.QuadPart);
  if (written > max_bytes) {
    DeleteFileW(dest_path.c_str());
    *out_too_large = true;
    return false;
  }
  *out_written = written;
  return true;
}

}  // namespace media_staging_win
