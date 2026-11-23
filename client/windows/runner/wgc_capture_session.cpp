#include "wgc_capture_session.h"

#include <roapi.h>
#include <windows.graphics.capture.h>
#include <wrl/client.h>
#include <wrl/event.h>
#include <wrl/implements.h>

#include <algorithm>
#include <chrono>

#include "gpu_texture_pool.h"
#include "wgc_frame_converter.h"

namespace {

using Microsoft::WRL::ComPtr;
using ABI::Windows::Graphics::SizeInt32;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFrame;
using ABI::Windows::Graphics::Capture::IDirect3D11CaptureFramePool;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureItem;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureSession;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureSession2;
using ABI::Windows::Graphics::Capture::IGraphicsCaptureSessionStatics;
using ABI::Windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;

using ItemClosedHandler = __FITypedEventHandler_2_Windows__CGraphics__CCapture__CGraphicsCaptureItem_IInspectable;
using FrameArrivedHandler = __FITypedEventHandler_2_Windows__CGraphics__CCapture__CDirect3D11CaptureFramePool_IInspectable;

void CloseWinRtObject(const ComPtr<IUnknown>& obj) {
  if (!obj) return;
  ComPtr<ABI::Windows::Foundation::IClosable> closable;
  if (SUCCEEDED(obj.As(&closable)) && closable) {
    closable->Close();
  }
}

}  // namespace

struct WgcCaptureSession::Impl {
  ComPtr<ID3D11Device> d3d_device;
  ComPtr<ID3D11DeviceContext> d3d_context;
  ComPtr<IDirect3DDevice> winrt_device;
  ComPtr<IGraphicsCaptureItem> capture_item;
  ComPtr<IDirect3D11CaptureFramePool> frame_pool;
  ComPtr<IGraphicsCaptureSession> capture_session;
  WgcFrameStaging staging;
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
    CloseWinRtObject(capture_session);
    capture_session.Reset();
    CloseWinRtObject(frame_pool);
    frame_pool.Reset();
    capture_item.Reset();
    staging.Reset();
    winrt_device.Reset();
    d3d_context.Reset();
    d3d_device.Reset();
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

    uint32_t out_w = 0;
    uint32_t out_h = 0;
    if (staging.CopyFrameToRgba(d3d_device.Get(), d3d_context.Get(), frame.Get(), out_w, out_h)) {
      on_frame(staging.rgba_scratch.data(), out_w, out_h);
    }
  }

  bool TryStartWgc(const WindowsCaptureSource& source,
                   int clamped_fps,
                   const WgcFrameCallback& on_frame,
                   WgcCaptureSession* owner) {
    if (!CreateD3D11AndWinRtDevice(d3d_device, d3d_context, winrt_device) ||
        !CreateWgcCaptureItem(source, capture_item)) {
      return false;
    }

    SizeInt32 item_size{static_cast<INT32>(source.width), static_cast<INT32>(source.height)};
    capture_item->get_Size(&item_size);
    auto [tex_w, tex_h] = GpuTexturePool::ClampAspectPreserving(item_size.Width, item_size.Height);
    SizeInt32 pool_size{static_cast<INT32>(tex_w), static_cast<INT32>(tex_h)};

    if (!CreateWgcFramePool(winrt_device.Get(), pool_size, frame_pool) ||
        FAILED(frame_pool->CreateCaptureSession(capture_item.Get(), &capture_session)) ||
        !capture_session) {
      return false;
    }
    AttachCaptureCallbacks(clamped_fps, on_frame, owner);
    ComPtr<IGraphicsCaptureSession2> s2;
    if (SUCCEEDED(capture_session.As(&s2)) && s2) {
      s2->put_IsCursorCaptureEnabled(TRUE);
    }
    return SUCCEEDED(capture_session->StartCapture());
  }

  void AttachCaptureCallbacks(int clamped_fps,
                              const WgcFrameCallback& on_frame,
                              WgcCaptureSession* owner) {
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
  }
};

WgcCaptureSession::WgcCaptureSession() : impl_(std::make_unique<Impl>()) {}
WgcCaptureSession::~WgcCaptureSession() { Stop(); }

std::vector<WindowsCaptureSource> WgcCaptureSession::EnumerateSources(HWND exclude_window) {
  return Win32SourceEnumerator::EnumerateAll(exclude_window);
}

bool WgcCaptureSession::IsWgcSupported() {
  WgcHStringRef class_id(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureSession);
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
