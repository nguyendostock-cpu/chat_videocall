#ifndef CLIENT_WINDOWS_RUNNER_WGC_FRAME_CONVERTER_H_
#define CLIENT_WINDOWS_RUNNER_WGC_FRAME_CONVERTER_H_

#include <d3d11.h>
#include <windows.graphics.capture.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winstring.h>
#include <wrl/client.h>

#include <cstdint>
#include <vector>

#include "win32_source_enumerator.h"

class WgcHStringRef {
 public:
  explicit WgcHStringRef(const wchar_t* text);
  HSTRING get() const { return str_; }

 private:
  HSTRING_HEADER header_{};
  HSTRING str_ = nullptr;
};

struct WgcFrameStaging {
  Microsoft::WRL::ComPtr<ID3D11Texture2D> staging_tex;
  uint32_t width = 0;
  uint32_t height = 0;
  std::vector<uint8_t> rgba_scratch;

  void Reset();
  bool CopyFrameToRgba(ID3D11Device* device,
                       ID3D11DeviceContext* context,
                       ABI::Windows::Graphics::Capture::IDirect3D11CaptureFrame* frame,
                       uint32_t& out_w,
                       uint32_t& out_h);
};

bool CreateD3D11AndWinRtDevice(
    Microsoft::WRL::ComPtr<ID3D11Device>& out_d3d_device,
    Microsoft::WRL::ComPtr<ID3D11DeviceContext>& out_d3d_context,
    Microsoft::WRL::ComPtr<ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>&
        out_winrt_device);

bool CreateWgcCaptureItem(
    const WindowsCaptureSource& source,
    Microsoft::WRL::ComPtr<ABI::Windows::Graphics::Capture::IGraphicsCaptureItem>& out_item);

bool CreateWgcFramePool(
    ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DDevice* winrt_device,
    ABI::Windows::Graphics::SizeInt32 pool_size,
    Microsoft::WRL::ComPtr<ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePool>&
        out_pool);

#endif  // CLIENT_WINDOWS_RUNNER_WGC_FRAME_CONVERTER_H_
