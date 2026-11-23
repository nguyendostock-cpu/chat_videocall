#include "screen_share_channel.h"

#include <flutter/event_stream_handler_functions.h>
#include <flutter/standard_method_codec.h>

#include <algorithm>
#include <utility>

namespace {

std::string ArgString(const flutter::EncodableMap* args,
                      const char* key,
                      const std::string& fallback) {
  if (args == nullptr) return fallback;
  auto it = args->find(flutter::EncodableValue(key));
  if (it != args->end()) {
    if (const auto* val = std::get_if<std::string>(&it->second)) return *val;
  }
  return fallback;
}

int64_t ArgInt(const flutter::EncodableMap* args, const char* key, int64_t fallback) {
  if (args == nullptr) return fallback;
  auto it = args->find(flutter::EncodableValue(key));
  if (it == args->end()) return fallback;
  if (const auto* v64 = std::get_if<int64_t>(&it->second)) return *v64;
  if (const auto* v32 = std::get_if<int32_t>(&it->second)) return static_cast<int64_t>(*v32);
  return fallback;
}

flutter::EncodableMap SourceToEncodableMap(const WindowsCaptureSource& src) {
  flutter::EncodableMap item;
  item[flutter::EncodableValue("id")] = flutter::EncodableValue(src.id);
  item[flutter::EncodableValue("sourceId")] = flutter::EncodableValue(src.id);
  item[flutter::EncodableValue("title")] = flutter::EncodableValue(src.title);
  item[flutter::EncodableValue("kind")] = flutter::EncodableValue(src.is_window ? "window" : "display");
  item[flutter::EncodableValue("isWindow")] = flutter::EncodableValue(src.is_window);
  item[flutter::EncodableValue("isPrimary")] = flutter::EncodableValue(src.is_primary);
  item[flutter::EncodableValue("width")] = flutter::EncodableValue(src.width);
  item[flutter::EncodableValue("height")] = flutter::EncodableValue(src.height);
  item[flutter::EncodableValue("dpiScalePercent")] = flutter::EncodableValue(src.dpi_scale_percent);
  return item;
}

const WindowsCaptureSource* SelectCaptureSource(const std::vector<WindowsCaptureSource>& sources,
                                                const std::string& requested_id) {
  for (const auto& src : sources) {
    if (!requested_id.empty() && src.id == requested_id) return &src;
  }
  for (const auto& src : sources) {
    if (src.is_primary) return &src;
  }
  return &sources.front();
}

flutter::EncodableMap BuildStartedEvent(const std::string& source_id,
                                        const std::string& title,
                                        int64_t texture_id,
                                        uint32_t width,
                                        uint32_t height,
                                        int dpi_scale_percent) {
  flutter::EncodableMap ev;
  ev[flutter::EncodableValue("type")] = flutter::EncodableValue("screen_share_started");
  ev[flutter::EncodableValue("sourceId")] = flutter::EncodableValue(source_id);
  ev[flutter::EncodableValue("title")] = flutter::EncodableValue(title);
  ev[flutter::EncodableValue("textureId")] = flutter::EncodableValue(texture_id);
  ev[flutter::EncodableValue("width")] = flutter::EncodableValue(static_cast<int64_t>(width));
  ev[flutter::EncodableValue("height")] = flutter::EncodableValue(static_cast<int64_t>(height));
  ev[flutter::EncodableValue("dpiScalePercent")] = flutter::EncodableValue(dpi_scale_percent);
  return ev;
}

flutter::EncodableMap BuildStartedResponse(const std::string& source_id,
                                           const std::string& title,
                                           int64_t texture_id,
                                           uint32_t width,
                                           uint32_t height,
                                           int dpi_scale_percent,
                                           int target_fps,
                                           int64_t bitrate_kbps) {
  flutter::EncodableMap res;
  res[flutter::EncodableValue("textureId")] = flutter::EncodableValue(texture_id);
  res[flutter::EncodableValue("sourceId")] = flutter::EncodableValue(source_id);
  res[flutter::EncodableValue("title")] = flutter::EncodableValue(title);
  res[flutter::EncodableValue("width")] = flutter::EncodableValue(static_cast<int64_t>(width));
  res[flutter::EncodableValue("height")] = flutter::EncodableValue(static_cast<int64_t>(height));
  res[flutter::EncodableValue("dpiScalePercent")] = flutter::EncodableValue(dpi_scale_percent);
  res[flutter::EncodableValue("fps")] = flutter::EncodableValue(static_cast<int64_t>(target_fps));
  res[flutter::EncodableValue("bitrateKbps")] = flutter::EncodableValue(bitrate_kbps);
  res[flutter::EncodableValue("contentHint")] = flutter::EncodableValue("detail");
  res[flutter::EncodableValue("canceled")] = flutter::EncodableValue(false);
  return res;
}

}  // namespace

WindowsScreenShareChannel::WindowsScreenShareChannel(
    flutter::BinaryMessenger* messenger,
    std::shared_ptr<GpuTexturePool> texture_pool,
    HWND host_window)
    : texture_pool_(std::move(texture_pool)), host_window_(host_window) {
  const auto& codec = flutter::StandardMethodCodec::GetInstance();
  method_channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/screen_share", &codec);
  method_channel_->SetMethodCallHandler(
      [this](const auto& call, auto result) { HandleMethodCall(call, std::move(result)); });

  event_channel_ = std::make_unique<flutter::EventChannel<flutter::EncodableValue>>(
      messenger, "chat.videocall/screen_share_events", &codec);
  auto stream_handler = std::make_unique<flutter::StreamHandlerFunctions<flutter::EncodableValue>>(
      [this](const flutter::EncodableValue*,
             std::unique_ptr<flutter::EventSink<flutter::EncodableValue>>&& sink)
          -> std::unique_ptr<flutter::StreamHandlerError<flutter::EncodableValue>> {
        event_sink_ = std::move(sink);
        FlushPendingEvents();
        return nullptr;
      },
      [this](const flutter::EncodableValue*)
          -> std::unique_ptr<flutter::StreamHandlerError<flutter::EncodableValue>> {
        event_sink_.reset();
        return nullptr;
      });
  event_channel_->SetStreamHandler(std::move(stream_handler));
}

WindowsScreenShareChannel::~WindowsScreenShareChannel() {
  StopActiveCapture("user_stopped", false);
  if (method_channel_) method_channel_->SetMethodCallHandler(nullptr);
  if (event_channel_) event_channel_->SetStreamHandler(nullptr);
  event_sink_.reset();
}

void WindowsScreenShareChannel::FlushPendingEvents() {
  bool should_stop = false;
  std::string close_reason;
  std::vector<int64_t> frame_marks;
  std::vector<flutter::EncodableMap> events;
  {
    std::lock_guard<std::mutex> lock(pending_mutex_);
    should_stop = pending_source_close_stop_;
    close_reason = std::move(pending_close_reason_);
    pending_source_close_stop_ = false;
    frame_marks.swap(pending_frame_marks_);
    events.swap(pending_events_);
  }

  if (should_stop) {
    StopActiveCapture(close_reason.empty() ? "source_closed" : close_reason, true);
  }
  if (texture_pool_) {
    for (int64_t tid : frame_marks) texture_pool_->MarkFrameAvailable(tid);
  }
  for (const auto& ev : events) EmitEventOnUiThread(ev);
}

void WindowsScreenShareChannel::HandleMethodCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  const std::string& method = call.method_name();

  if (method == "preflightPermission" || method == "checkMacosScreenCaptureAccess") {
    flutter::EncodableMap res;
    res[flutter::EncodableValue("granted")] = flutter::EncodableValue(true);
    res[flutter::EncodableValue("requiresRestart")] = flutter::EncodableValue(false);
    res[flutter::EncodableValue("canOpenSettings")] = flutter::EncodableValue(false);
    res[flutter::EncodableValue("platform")] = flutter::EncodableValue("windows");
    result->Success(flutter::EncodableValue(res));
  } else if (method == "requestPermission") {
    flutter::EncodableMap res;
    res[flutter::EncodableValue("granted")] = flutter::EncodableValue(true);
    res[flutter::EncodableValue("platform")] = flutter::EncodableValue("windows");
    result->Success(flutter::EncodableValue(res));
  } else if (method == "openSystemSettings" || method == "openMacosScreenCaptureSettings" ||
             method == "restartApp") {
    result->Success(flutter::EncodableValue(false));
  } else if (method == "listSources") {
    HandleListSources(std::move(result));
  } else if (method == "startScreenShare") {
    HandleStartScreenShare(args, std::move(result));
  } else if (method == "stopScreenShare") {
    const bool had_active = active_texture_id_.has_value() || capture_session_ != nullptr;
    StopActiveCapture("user_stopped", had_active);
    result->Success(flutter::EncodableValue(true));
  } else {
    result->NotImplemented();
  }
}

void WindowsScreenShareChannel::HandleListSources(
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto sources = WgcCaptureSession::EnumerateSources(host_window_);
  flutter::EncodableList list;
  list.reserve(sources.size());
  for (const auto& src : sources) list.push_back(flutter::EncodableValue(SourceToEncodableMap(src)));
  result->Success(flutter::EncodableValue(list));
}

void WindowsScreenShareChannel::HandleStartScreenShare(
    const flutter::EncodableMap* args,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  if (!texture_pool_) {
    result->Error("TEXTURE_UNAVAILABLE", "GPU texture pool unavailable");
    return;
  }
  const auto sources = WgcCaptureSession::EnumerateSources(host_window_);
  if (sources.empty()) {
    result->Error("SOURCE_UNAVAILABLE", "No capture display or window available");
    return;
  }

  const WindowsCaptureSource* chosen =
      SelectCaptureSource(sources, ArgString(args, "sourceId", ArgString(args, "id", "")));
  StopActiveCapture("user_stopped", false);

  const int target_fps = static_cast<int>(
      std::clamp<int64_t>(ArgInt(args, "targetFps", ArgInt(args, "maxFps", 12)), 5, 15));
  const int64_t bitrate_kbps = std::clamp<int64_t>(
      ArgInt(args, "targetBitrateKbps", ArgInt(args, "maxBitrateKbps", 450)), 200, 800);
  auto [tex_w, tex_h] = GpuTexturePool::ClampAspectPreserving(
      ArgInt(args, "width", chosen->width), ArgInt(args, "height", chosen->height));

  const auto texture_id = texture_pool_->Allocate(tex_w, tex_h);
  if (!texture_id) {
    result->Error("TEXTURE_POOL_EXHAUSTED", "Unable to allocate GPU texture for screen share");
    return;
  }

  active_texture_id_ = *texture_id;
  active_source_id_ = chosen->id;
  active_source_title_ = chosen->title;

  capture_session_ = std::make_unique<WgcCaptureSession>();
  const int64_t captured_tid = *texture_id;
  const std::string captured_source_id = active_source_id_;
  capture_session_->Start(
      *chosen, target_fps,
      [this, captured_tid](const uint8_t* rgba, uint32_t w, uint32_t h) {
        if (!texture_pool_) return;
        if (texture_pool_->UpdateFrameRgba(captured_tid, rgba, w, h, w * 4u)) {
          std::lock_guard<std::mutex> lock(pending_mutex_);
          if (pending_frame_marks_.size() < 8) pending_frame_marks_.push_back(captured_tid);
          if (host_window_ != nullptr) PostMessageW(host_window_, kEventMessage, 0, 0);
        }
      },
      [this, captured_source_id](const std::string& reason) {
        EnqueueUiStopEvent(reason, captured_source_id);
      });

  EmitEventOnUiThread(BuildStartedEvent(
      active_source_id_, active_source_title_, *texture_id, tex_w, tex_h, chosen->dpi_scale_percent));
  result->Success(flutter::EncodableValue(BuildStartedResponse(
      active_source_id_, active_source_title_, *texture_id, tex_w, tex_h,
      chosen->dpi_scale_percent, target_fps, bitrate_kbps)));
}

void WindowsScreenShareChannel::StopActiveCapture(const std::string& reason, bool emit_event) {
  if (capture_session_) {
    capture_session_->Stop();
    capture_session_.reset();
  }
  const std::optional<int64_t> released_tid = active_texture_id_;
  const std::string released_source = active_source_id_;
  if (active_texture_id_ && texture_pool_) texture_pool_->Release(*active_texture_id_);
  active_texture_id_.reset();
  active_source_id_.clear();
  active_source_title_.clear();

  if (emit_event) {
    flutter::EncodableMap ev;
    ev[flutter::EncodableValue("type")] = flutter::EncodableValue("screen_share_stopped");
    ev[flutter::EncodableValue("reason")] = flutter::EncodableValue(reason);
    if (!released_source.empty()) ev[flutter::EncodableValue("sourceId")] = flutter::EncodableValue(released_source);
    if (released_tid) ev[flutter::EncodableValue("textureId")] = flutter::EncodableValue(*released_tid);
    EmitEventOnUiThread(ev);
  }
}

void WindowsScreenShareChannel::EnqueueUiStopEvent(const std::string& reason,
                                                   const std::string& source_id) {
  {
    std::lock_guard<std::mutex> lock(pending_mutex_);
    if (active_source_id_ != source_id && !active_source_id_.empty()) return;
    pending_source_close_stop_ = true;
    pending_close_reason_ = reason;
  }
  if (host_window_ != nullptr) PostMessageW(host_window_, kEventMessage, 0, 0);
}

void WindowsScreenShareChannel::EmitEventOnUiThread(const flutter::EncodableMap& event) {
  if (event_sink_) {
    event_sink_->Success(flutter::EncodableValue(event));
    return;
  }
  std::lock_guard<std::mutex> lock(pending_mutex_);
  if (pending_events_.size() >= 16) pending_events_.erase(pending_events_.begin());
  pending_events_.push_back(event);
}
