#include "wgc_capture_session.h"

#include <d3d11.h>
#include <dxgi1_2.h>
#include <roapi.h>
#include <windows.graphics.capture.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <windows.graphics.directx.h>
#include <winstring.h>
#include <wrl/client.h>
#include <wrl/event.h>
#include <wrl/implements.h>

#include <algorithm>
#include <chrono>

#include "gpu_texture_pool.h"

namespace {

using Microsoft::WRL::ComPtr;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFrame;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePool;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePoolStatics;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePoolStatics2;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureItem;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureSession;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureSession2;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureSessionStatics;
using ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
using ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
using ABI::Windows::Graphics::DirectX::DirectXPixelFormat_B8G8R8A8UIntNormalized;
using ABI::Windows::Graphics::SizeInt32;
using Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess;

using ItemClosedHandler = __FITypedEventHandler_2_Windows__CGraphics__CCapture__CGraphicsCaptureItem_IInspectable;
using FrameArrivedHandler = __FITypedEventHandler_2_Windows__CGraphics__CCapture__CDirect3D11CaptureFramePool_IInspectable;

class HStringRef {
 public:
  explicit HStringRef(const wchar_t* text) {
    const UINT32 len = static_cast<UINT32>(wcslen(text));
    WindowsCreateStringReference(text, len, &header_, &str_);
  }
  HSTRING get() const { return str_; }

 private:
  HSTRING_HEADER header_{};
  HSTRING str_ = nullptr;
};

}  // namespace

struct WgcCaptureSession::Impl {
  ComPtr<ID3D11Device> d3d_device;
  ComPtr<ID3D11DeviceContext> d3d_context;
  ComPtr<IDirect3DDevice> winrt_device;
  ComPtr<IGraphicsCaptureItem> capture_item;
  ComPtr<IDirect3D11CaptureFramePool> frame_pool;
  ComPtr<IGraphicsCaptureSession> capture_session;
  ComPtr<ID3D11Texture2D> staging_tex;
  uint32_t staging_w = 0;
  uint32_t staging_h = 0;
  std::vector<uint8_t> rgba_scratch;
  EventRegistrationToken closed_token{};
  EventRegistrationToken frame_token{};
  bool has_closed_token = false;
  bool has_frame_token = false;
  std::chrono::steady_clock::time_point last_frame_time{};
  std::mutex frame_mutex;

  void ReleaseWgcObjects() {
    std::lock_guard<std::mutex> lock(frame_mutex);
    if (capture_item && has_closed_token) {
      capture_item->remove_Closed(closed_token);
      has_closed_token = false;
    }
    if (frame_pool && has_frame_token) {
      frame_pool->remove_FrameArrived(frame_token);
      has_frame_token = false;
    }
    if (capture_session) {
      ComPtr<ABI::Windows::Foundation::IClosable> closable;
      if (SUCCEEDED(capture_session.As(&closable))) {
        closable->Close();
      }
      capture_session.Reset();
    }
    if (frame_pool) {
      ComPtr<ABI::Windows::Foundation::IClosable> closable;
      if (SUCCEEDED(frame_pool.As(&closable))) {
        closable->Close();
      }
      frame_pool.Reset();
    }
    capture_item.Reset();
    staging_tex.Reset();
    winrt_device.Reset();
    d3d_context.Reset();
    d3d_device.Reset();
    staging_w = 0;
    staging_h = 0;
  }

  void ProcessFrame(int target_fps, const WgcFrameCallback& on_frame) {
    std::lock_guard<std::mutex> lock(frame_mutex);
    if (!frame_pool || !d3d_device || !d3d_context || !on_frame) {
      return;
    }
    ComPtr<IDirect3D11CaptureFrame> frame;
    if (FAILED(frame_pool->TryGetNextFrame(&frame)) || !frame) {
      return;
    }
    const auto now = std::chrono::steady_clock::now();
    const int min_interval_ms = 1000 / std::clamp(target_fps, 5, 15);
    if (last_frame_time.time_since_epoch().count() > 0 &&
        std::chrono::duration_cast<std::chrono::milliseconds>(now - last_frame_time).count() <
            min_interval_ms) {
      return;
    }
    last_frame_time = now;

    ComPtr<IDirect3DSurface> surface;
    ComPtr<IDirect3DDxgiInterfaceAccess> dxgi_access;
    ComPtr<ID3D11Texture2D> src_tex;
    if (FAILED(frame->get_Surface(&surface)) || !surface ||
        FAILED(surface.As(&dxgi_access)) || !dxgi_access ||
        FAILED(dxgi_access->GetInterface(IID_PPV_ARGS(&src_tex))) || !src_tex) {
      return;
    }

    D3D11_TEXTURE2D_DESC desc{};
    src_tex->GetDesc(&desc);
    if (desc.Width == 0 || desc.Height == 0) {
      return;
    }
    if (!staging_tex || staging_w != desc.Width || staging_h != desc.Height) {
      D3D11_TEXTURE2D_DESC st_desc = desc;
      st_desc.Usage = D3D11_USAGE_STAGING;
      st_desc.BindFlags = 0;
      st_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
      st_desc.MiscFlags = 0;
      staging_tex.Reset();
      if (FAILED(d3d_device->CreateTexture2D(&st_desc, nullptr, &staging_tex))) {
        return;
      }
      staging_w = desc.Width;
      staging_h = desc.Height;
    }

    d3d_context->CopyResource(staging_tex.Get(), src_tex.Get());
    D3D11_MAPPED_SUBRESOURCE mapped{};
    if (FAILED(d3d_context->Map(staging_tex.Get(), 0, D3D11_MAP_READ, 0, &mapped))) {
      return;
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
    d3d_context->Unmap(staging_tex.Get(), 0);
    on_frame(rgba_scratch.data(), desc.Width, desc.Height);
  }

  bool TryStartWgc(const WindowsCaptureSource& source,
                   int clamped_fps,
                   const WgcFrameCallback& on_frame,
                   WgcCaptureSession* owner) {
    D3D_FEATURE_LEVEL level{};
    if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
                                 D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0,
                                 D3D11_SDK_VERSION, &d3d_device, &level, &d3d_context))) {
      return false;
    }
    ComPtr<IDXGIDevice> dxgi_dev;
    ComPtr<IInspectable> insp_dev;
    if (FAILED(d3d_device.As(&dxgi_dev)) ||
        FAILED(CreateDirect3D11DeviceFromDXGIDevice(dxgi_dev.Get(), &insp_dev)) ||
        FAILED(insp_dev.As(&winrt_device))) {
      return false;
    }

    HStringRef item_cls(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureItem);
    ComPtr<IGraphicsCaptureItemInterop> interop;
    if (FAILED(RoGetActivationFactory(item_cls.get(), IID_PPV_ARGS(&interop))) || !interop) {
      return false;
    }
    HRESULT item_hr = E_FAIL;
    if (source.is_window && source.window_handle != nullptr) {
      item_hr = interop->CreateForWindow(source.window_handle, IID_PPV_ARGS(&capture_item));
    } else if (!source.is_window && source.monitor_handle != nullptr) {
      item_hr = interop->CreateForMonitor(source.monitor_handle, IID_PPV_ARGS(&capture_item));
    }
    if (FAILED(item_hr) || !capture_item) {
      return false;
    }

    SizeInt32 item_size{static_cast<INT32>(source.width), static_cast<INT32>(source.height)};
    capture_item->get_Size(&item_size);
    auto [tex_w, tex_h] = GpuTexturePool::ClampAspectPreserving(item_size.Width, item_size.Height);
    SizeInt32 pool_size{static_cast<INT32>(tex_w), static_cast<INT32>(tex_h)};

    HStringRef pool_cls(RuntimeClass_Windows_Graphics_Capture_Direct3D11CaptureFramePool);
    ComPtr<IDirect3D11CaptureFramePoolStatics2> pool_s2;
    if (SUCCEEDED(RoGetActivationFactory(pool_cls.get(), IID_PPV_ARGS(&pool_s2))) && pool_s2) {
      pool_s2->CreateFreeThreaded(
          winrt_device.Get(), DirectXPixelFormat_B8G8R8A8UIntNormalized, 2, pool_size, &frame_pool);
    } else {
      ComPtr<IDirect3D11CaptureFramePoolStatics> pool_s1;
      if (SUCCEEDED(RoGetActivationFactory(pool_cls.get(), IID_PPV_ARGS(&pool_s1))) && pool_s1) {
        pool_s1->Create(
            winrt_device.Get(), DirectXPixelFormat_B8G8R8A8UIntNormalized, 2, pool_size, &frame_pool);
      }
    }
    if (!frame_pool || FAILED(frame_pool->CreateCaptureSession(capture_item.Get(), &capture_session)) ||
        !capture_session) {
      return false;
    }

    auto closed_cb = Microsoft::WRL::Callback<Microsoft::WRL::Implements<
        Microsoft::WRL::RuntimeClassFlags<Microsoft::WRL::ClassicCom>,
        ItemClosedHandler, Microsoft::WRL::FtmBase>>(
        [owner](IGraphicsCaptureItem*, IInspectable*) -> HRESULT {
          owner->NotifyClosedOnce("source_closed");
          return S_OK;
        });
    if (SUCCEEDED(capture_item->add_Closed(closed_cb.Get(), &closed_token))) {
      has_closed_token = true;
    }

    auto frame_cb = Microsoft::WRL::Callback<Microsoft::WRL::Implements<
        Microsoft::WRL::RuntimeClassFlags<Microsoft::WRL::ClassicCom>,
        FrameArrivedHandler, Microsoft::WRL::FtmBase>>(
        [this, clamped_fps, on_frame](IDirect3D11CaptureFramePool*, IInspectable*) -> HRESULT {
          ProcessFrame(clamped_fps, on_frame);
          return S_OK;
        });
    if (SUCCEEDED(frame_pool->add_FrameArrived(frame_cb.Get(), &frame_token))) {
      has_frame_token = true;
    }

    ComPtr<IGraphicsCaptureSession2> s2;
    if (SUCCEEDED(capture_session.As(&s2)) && s2) {
      s2->put_IsCursorCaptureEnabled(TRUE);
    }
    return SUCCEEDED(capture_session->StartCapture());
  }
};

WgcCaptureSession::WgcCaptureSession() : impl_(std::make_unique<Impl>()) {}
WgcCaptureSession::~WgcCaptureSession() { Stop(); }

std::vector<WindowsCaptureSource> WgcCaptureSession::EnumerateSources(HWND exclude_window) {
  return Win32SourceEnumerator::EnumerateAll(exclude_window);
}

bool WgcCaptureSession::IsWgcSupported() {
  HStringRef class_id(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureSession);
  ComPtr<IGraphicsCaptureSessionStatics> statics;
  if (FAILED(RoGetActivationFactory(class_id.get(), IID_PPV_ARGS(&statics))) || !statics) {
    return false;
  }
  boolean supported = FALSE;
  return SUCCEEDED(statics->IsSupported(&supported)) && supported == TRUE;
}

bool WgcCaptureSession::Start(const WindowsCaptureSource& source,
                              int target_fps,
                              WgcFrameCallback on_frame,
                              WgcClosedCallback on_closed) {
  Stop();
  closed_notified_.store(false);
  stop_requested_.store(false);
  on_closed_ = std::move(on_closed);

  const int clamped_fps = std::clamp(target_fps, 5, 15);
  if (!IsWgcSupported() || !impl_->TryStartWgc(source, clamped_fps, on_frame, this)) {
    impl_->ReleaseWgcObjects();
  }
  active_.store(true);
  StartWatchdogThread(source);
  return true;
}

void WgcCaptureSession::Stop() {
  stop_requested_.store(true);
  active_.store(false);
  StopWatchdogThread();
  impl_->ReleaseWgcObjects();
}

void WgcCaptureSession::StartWatchdogThread(const WindowsCaptureSource& source) {
  StopWatchdogThread();
  stop_requested_.store(false);
  watchdog_thread_ = std::thread([this, source]() {
    std::unique_lock<std::mutex> lock(watchdog_mutex_);
    while (!stop_requested_.load()) {
      if (watchdog_cv_.wait_for(lock, std::chrono::milliseconds(250),
                                [this]() { return stop_requested_.load(); })) {
        break;
      }
      if (source.is_window && source.window_handle != nullptr) {
        if (!IsWindow(source.window_handle) || !IsWindowVisible(source.window_handle)) {
          NotifyClosedOnce("source_closed");
          break;
        }
      } else if (!source.is_window && source.monitor_handle != nullptr) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (!GetMonitorInfoW(source.monitor_handle, &mi)) {
          NotifyClosedOnce("source_closed");
          break;
        }
      }
    }
  });
}

void WgcCaptureSession::StopWatchdogThread() {
  stop_requested_.store(true);
  watchdog_cv_.notify_all();
  if (watchdog_thread_.joinable()) {
    watchdog_thread_.join();
  }
}

void WgcCaptureSession::NotifyClosedOnce(const std::string& reason) {
  bool expected = false;
  if (closed_notified_.compare_exchange_strong(expected, true)) {
    active_.store(false);
    if (on_closed_) {
      on_closed_(reason);
    }
  }
}
