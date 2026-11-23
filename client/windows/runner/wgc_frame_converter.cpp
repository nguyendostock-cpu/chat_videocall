#include "wgc_frame_converter.h"

#include <dxgi1_2.h>
#include <roapi.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.h>

#include <cwchar>

namespace {

using ABI::Windows::Graphics::SizeInt32;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFrame;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePool;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePoolStatics;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePoolStatics2;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureItem;
using ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
using ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
using ABI::Windows::Graphics::DirectX::DirectXPixelFormat_B8G8R8A8UIntNormalized;
using Microsoft::WRL::ComPtr;
using Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess;

}  // namespace

WgcHStringRef::WgcHStringRef(const wchar_t* text) {
  const UINT32 len = static_cast<UINT32>(wcslen(text));
  WindowsCreateStringReference(text, len, &header_, &str_);
}

void WgcFrameStaging::Reset() {
  staging_tex.Reset();
  width = 0;
  height = 0;
}

bool WgcFrameStaging::CopyFrameToRgba(ID3D11Device* device,
                                      ID3D11DeviceContext* context,
                                      IDirect3D11CaptureFrame* frame,
                                      uint32_t& out_w,
                                      uint32_t& out_h) {
  ComPtr<IDirect3DSurface> surface;
  ComPtr<IDirect3DDxgiInterfaceAccess> dxgi_access;
  ComPtr<ID3D11Texture2D> src_tex;
  if (FAILED(frame->get_Surface(&surface)) || !surface ||
      FAILED(surface.As(&dxgi_access)) || !dxgi_access ||
      FAILED(dxgi_access->GetInterface(IID_PPV_ARGS(&src_tex))) || !src_tex) {
    return false;
  }

  D3D11_TEXTURE2D_DESC desc{};
  src_tex->GetDesc(&desc);
  if (desc.Width == 0 || desc.Height == 0) {
    return false;
  }
  if (!staging_tex || width != desc.Width || height != desc.Height) {
    D3D11_TEXTURE2D_DESC st_desc = desc;
    st_desc.Usage = D3D11_USAGE_STAGING;
    st_desc.BindFlags = 0;
    st_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    st_desc.MiscFlags = 0;
    staging_tex.Reset();
    if (FAILED(device->CreateTexture2D(&st_desc, nullptr, &staging_tex))) {
      return false;
    }
    width = desc.Width;
    height = desc.Height;
  }

  context->CopyResource(staging_tex.Get(), src_tex.Get());
  D3D11_MAPPED_SUBRESOURCE mapped{};
  if (FAILED(context->Map(staging_tex.Get(), 0, D3D11_MAP_READ, 0, &mapped))) {
    return false;
  }

  const size_t row_bytes = static_cast<size_t>(desc.Width) * 4u;
  rgba_scratch.resize(row_bytes * static_cast<size_t>(desc.Height));
  const auto* src_bytes = static_cast<const uint8_t*>(mapped.pData);
  for (UINT y = 0; y < desc.Height; ++y) {
    const uint8_t* src_row = src_bytes + static_cast<size_t>(y) * mapped.RowPitch;
    uint8_t* dst_row = rgba_scratch.data() + static_cast<size_t>(y) * row_bytes;
    for (UINT x = 0; x < desc.Width; ++x) {
      const size_t idx = static_cast<size_t>(x) * 4u;
      dst_row[idx + 0] = src_row[idx + 2];
      dst_row[idx + 1] = src_row[idx + 1];
      dst_row[idx + 2] = src_row[idx + 0];
      dst_row[idx + 3] = src_row[idx + 3];
    }
  }
  context->Unmap(staging_tex.Get(), 0);
  out_w = desc.Width;
  out_h = desc.Height;
  return true;
}

bool CreateD3D11AndWinRtDevice(ComPtr<ID3D11Device>& out_d3d_device,
                               ComPtr<ID3D11DeviceContext>& out_d3d_context,
                               ComPtr<IDirect3DDevice>& out_winrt_device) {
  D3D_FEATURE_LEVEL level{};
  if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
                               D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0,
                               D3D11_SDK_VERSION, &out_d3d_device, &level, &out_d3d_context))) {
    return false;
  }
  ComPtr<IDXGIDevice> dxgi_dev;
  ComPtr<IInspectable> insp_dev;
  return SUCCEEDED(out_d3d_device.As(&dxgi_dev)) &&
         SUCCEEDED(CreateDirect3D11DeviceFromDXGIDevice(dxgi_dev.Get(), &insp_dev)) &&
         SUCCEEDED(insp_dev.As(&out_winrt_device));
}

bool CreateWgcCaptureItem(const WindowsCaptureSource& source, ComPtr<IGraphicsCaptureItem>& out_item) {
  WgcHStringRef item_cls(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureItem);
  ComPtr<IGraphicsCaptureItemInterop> interop;
  if (FAILED(RoGetActivationFactory(item_cls.get(), IID_PPV_ARGS(&interop))) || !interop) {
    return false;
  }
  HRESULT item_hr = E_FAIL;
  if (source.is_window && source.window_handle != nullptr) {
    item_hr = interop->CreateForWindow(source.window_handle, IID_PPV_ARGS(&out_item));
  } else if (!source.is_window && source.monitor_handle != nullptr) {
    item_hr = interop->CreateForMonitor(source.monitor_handle, IID_PPV_ARGS(&out_item));
  }
  return SUCCEEDED(item_hr) && out_item != nullptr;
}

bool CreateWgcFramePool(IDirect3DDevice* winrt_device,
                        SizeInt32 pool_size,
                        ComPtr<IDirect3D11CaptureFramePool>& out_pool) {
  WgcHStringRef pool_cls(RuntimeClass_Windows_Graphics_Capture_Direct3D11CaptureFramePool);
  ComPtr<IDirect3D11CaptureFramePoolStatics2> pool_s2;
  if (SUCCEEDED(RoGetActivationFactory(pool_cls.get(), IID_PPV_ARGS(&pool_s2))) && pool_s2) {
    return SUCCEEDED(pool_s2->CreateFreeThreaded(
               winrt_device, DirectXPixelFormat_B8G8R8A8UIntNormalized, 2, pool_size, &out_pool)) &&
           out_pool != nullptr;
  }
  ComPtr<IDirect3D11CaptureFramePoolStatics> pool_s1;
  if (SUCCEEDED(RoGetActivationFactory(pool_cls.get(), IID_PPV_ARGS(&pool_s1))) && pool_s1) {
    return SUCCEEDED(pool_s1->Create(
               winrt_device, DirectXPixelFormat_B8G8R8A8UIntNormalized, 2, pool_size, &out_pool)) &&
           out_pool != nullptr;
  }
  return false;
}
