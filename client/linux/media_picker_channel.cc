#include "media_picker_channel.h"

#include <gio/gio.h>
#include <glib/gstdio.h>
#include <sys/stat.h>

#include <cstdint>
#include <cstdio>
#include <string>
#include <vector>

#include "media_path_guard.h"
#include "platform_storage_channel.h"

struct _LinuxMediaPickerChannel {
  GtkWindow* window = nullptr;
  FlMethodChannel* picker_channel = nullptr;
  FlMethodChannel* actions_channel = nullptr;
  gboolean dialog_active = FALSE;
  gboolean drag_inside = FALSE;
  gulong drag_motion_id = 0;
  gulong drag_leave_id = 0;
  gulong drag_data_id = 0;
};

namespace {

constexpr int64_t kDefaultMaxBytes = 25LL * 1024LL * 1024LL;
constexpr size_t kCopyChunkBytes = 64 * 1024;
constexpr int kMaxImageDimensionPx = 8192;

class DialogActiveGuard {
 public:
  explicit DialogActiveGuard(gboolean* flag) : flag_(flag) { *flag_ = TRUE; }
  ~DialogActiveGuard() { *flag_ = FALSE; }
  DialogActiveGuard(const DialogActiveGuard&) = delete;
  DialogActiveGuard& operator=(const DialogActiveGuard&) = delete;

 private:
  gboolean* flag_;
};

std::string arg_str(FlValue* args, const char* key) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return "";
  FlValue* v = fl_value_lookup_string(args, key);
  return (v && fl_value_get_type(v) == FL_VALUE_TYPE_STRING)
             ? std::string(fl_value_get_string(v))
             : "";
}

bool arg_bool(FlValue* args, const char* key, bool fallback) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return fallback;
  FlValue* v = fl_value_lookup_string(args, key);
  return (v && fl_value_get_type(v) == FL_VALUE_TYPE_BOOL)
             ? (fl_value_get_bool(v) == TRUE)
             : fallback;
}

int64_t arg_max_bytes(FlValue* args) {
  if (!args || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) return kDefaultMaxBytes;
  FlValue* v = fl_value_lookup_string(args, "maxBytes");
  if (v && fl_value_get_type(v) == FL_VALUE_TYPE_INT) {
    const int64_t raw = fl_value_get_int(v);
    if (raw > 0) return raw;
  }
  return kDefaultMaxBytes;
}

std::string guess_mime_type(const char* path) {
  gboolean uncertain = FALSE;
  g_autofree gchar* ctype = g_content_type_guess(path, nullptr, 0, &uncertain);
  if (ctype) {
    g_autofree gchar* mime = g_content_type_get_mime_type(ctype);
    if (mime && mime[0] != '\0') return std::string(mime);
  }
  return "application/octet-stream";
}

FlValue* build_payload(const char* path, const char* mime, int64_t size_bytes, bool is_staging) {
  g_autofree gchar* base = g_path_get_basename(path);
  FlValue* map = fl_value_new_map();
  fl_value_set_string_take(map, "path", fl_value_new_string(path));
  fl_value_set_string_take(map, "fileName", fl_value_new_string(base ? base : "attachment"));
  fl_value_set_string_take(map, "mimeType", fl_value_new_string(mime));
  fl_value_set_string_take(map, "sizeBytes", fl_value_new_int(size_bytes));
  fl_value_set_string_take(map, "isStaging", fl_value_new_bool(is_staging ? TRUE : FALSE));
  return map;
}

FlMethodResponse* err_resp(const char* code, const char* msg) {
  return FL_METHOD_RESPONSE(fl_method_error_response_new(code, msg, nullptr));
}

FlMethodResponse* run_open_dialog(LinuxMediaPickerChannel* self, bool visual_only,
                                  bool allow_video, int64_t max_bytes) {
  if (self->dialog_active) return err_resp("ALREADY_ACTIVE", "A file dialog is already open");
  DialogActiveGuard dialog_guard(&self->dialog_active);

  GtkFileChooserNative* native = gtk_file_chooser_native_new(
      visual_only ? "Select Media" : "Select Document",
      self->window, GTK_FILE_CHOOSER_ACTION_OPEN, "_Open", "_Cancel");
  GtkFileFilter* filter = gtk_file_filter_new();
  if (visual_only) {
    gtk_file_filter_set_name(filter, allow_video ? "Images & Videos" : "Images");
    gtk_file_filter_add_mime_type(filter, "image/*");
    if (allow_video) gtk_file_filter_add_mime_type(filter, "video/*");
  } else {
    gtk_file_filter_set_name(filter, "All Files");
    gtk_file_filter_add_pattern(filter, "*");
  }
  gtk_file_chooser_add_filter(GTK_FILE_CHOOSER(native), filter);

  const gint response = gtk_native_dialog_run(GTK_NATIVE_DIALOG(native));
  g_autofree gchar* chosen = (response == GTK_RESPONSE_ACCEPT)
      ? gtk_file_chooser_get_filename(GTK_FILE_CHOOSER(native))
      : nullptr;
  g_object_unref(native);
  self->dialog_active = FALSE;

  if (!chosen) {
    g_autoptr(FlValue) null_val = fl_value_new_null();
    return FL_METHOD_RESPONSE(fl_method_success_response_new(null_val));
  }
  struct stat st {};
  if (stat(chosen, &st) != 0 || !S_ISREG(st.st_mode)) {
    return err_resp("IO_ERROR", "Unable to inspect selected file");
  }
  const int64_t size_bytes = static_cast<int64_t>(st.st_size);
  if (size_bytes > max_bytes) {
    return err_resp("PAYLOAD_TOO_LARGE", "Selected file exceeds maxBytes limit");
  }
  const std::string mime = guess_mime_type(chosen);
  g_autoptr(FlValue) payload = build_payload(chosen, mime.c_str(), size_bytes, false);
  return FL_METHOD_RESPONSE(fl_method_success_response_new(payload));
}

FlMethodResponse* handle_read_clipboard_image(int64_t max_bytes) {
  GtkClipboard* cb = gtk_clipboard_get(GDK_SELECTION_CLIPBOARD);
  GdkPixbuf* pixbuf = cb ? gtk_clipboard_wait_for_image(cb) : nullptr;
  if (!pixbuf) {
    g_autoptr(FlValue) null_val = fl_value_new_null();
    return FL_METHOD_RESPONSE(fl_method_success_response_new(null_val));
  }
  const int width = gdk_pixbuf_get_width(pixbuf);
  const int height = gdk_pixbuf_get_height(pixbuf);
  if (width <= 0 || width > kMaxImageDimensionPx ||
      height <= 0 || height > kMaxImageDimensionPx) {
    g_object_unref(pixbuf);
    return err_resp("INVALID_IMAGE", "Clipboard image dimensions exceed 8192px limit");
  }
  g_autofree gchar* staging_dir = linux_platform_storage_ensure_staging_dir();
  const std::string name = "clipboard_" + std::to_string(g_get_real_time()) + ".png";
  g_autofree gchar* dest_path = g_build_filename(staging_dir, name.c_str(), nullptr);
  g_autoptr(GError) err = nullptr;
  const gboolean saved = gdk_pixbuf_save(pixbuf, dest_path, "png", &err, nullptr);
  g_object_unref(pixbuf);
  if (!saved) {
    g_unlink(dest_path);
    return err_resp("IO_ERROR", "Unable to encode clipboard image");
  }
  struct stat st {};
  if (stat(dest_path, &st) != 0 || !S_ISREG(st.st_mode)) {
    g_unlink(dest_path);
    return err_resp("IO_ERROR", "Unable to inspect staged clipboard image");
  }
  const int64_t size_bytes = static_cast<int64_t>(st.st_size);
  if (size_bytes > max_bytes) {
    g_unlink(dest_path);
    return err_resp("PAYLOAD_TOO_LARGE", "Clipboard image exceeds maxBytes limit");
  }
  g_autoptr(FlValue) payload = build_payload(dest_path, "image/png", size_bytes, true);
  return FL_METHOD_RESPONSE(fl_method_success_response_new(payload));
}

bool cleanup_staging_file(const std::string& raw_path) {
  g_autofree gchar* staging_dir = linux_platform_storage_ensure_staging_dir();
  if (!staging_dir) return false;
  std::string canon;
  if (!linux_media_guard::ResolveContainedRegularFile(staging_dir, raw_path, &canon)) return false;
  return g_unlink(canon.c_str()) == 0;
}

bool stream_copy_file(const char* src, const char* dst) {
  FILE* in = std::fopen(src, "rb");
  if (!in) return false;
  FILE* out = std::fopen(dst, "wb");
  if (!out) { std::fclose(in); return false; }
  std::vector<char> buf(kCopyChunkBytes);
  bool ok = true;
  while (true) {
    const size_t n = std::fread(buf.data(), 1, buf.size(), in);
    if (n > 0 && std::fwrite(buf.data(), 1, n, out) != n) { ok = false; break; }
    if (n < buf.size()) { ok = (std::ferror(in) == 0); break; }
  }
  std::fclose(out);
  std::fclose(in);
  return ok;
}

FlMethodResponse* handle_save_as_file(LinuxMediaPickerChannel* self, FlValue* args) {
  if (self->dialog_active) return err_resp("ALREADY_ACTIVE", "A file dialog is already open");
  const std::string source = arg_str(args, "sourcePath");
  if (source.empty()) return err_resp("INVALID_ARGUMENT", "Source file path is required");
  std::string canon_source;
  if (!linux_media_guard::ResolveAllowedActionFile(source, &canon_source)) {
    return err_resp("PERMISSION_DENIED", "Source file is outside allowed media directories");
  }

  DialogActiveGuard dialog_guard(&self->dialog_active);
  const std::string suggested = arg_str(args, "suggestedFileName");
  GtkFileChooserNative* native = gtk_file_chooser_native_new(
      "Save As", self->window, GTK_FILE_CHOOSER_ACTION_SAVE, "_Save", "_Cancel");
  gtk_file_chooser_set_do_overwrite_confirmation(GTK_FILE_CHOOSER(native), TRUE);
  if (!suggested.empty()) {
    gtk_file_chooser_set_current_name(GTK_FILE_CHOOSER(native), suggested.c_str());
  }
  const gint response = gtk_native_dialog_run(GTK_NATIVE_DIALOG(native));
  g_autofree gchar* dest = (response == GTK_RESPONSE_ACCEPT)
      ? gtk_file_chooser_get_filename(GTK_FILE_CHOOSER(native))
      : nullptr;
  g_object_unref(native);
  self->dialog_active = FALSE;

  if (!dest) {
    g_autoptr(FlValue) null_val = fl_value_new_null();
    return FL_METHOD_RESPONSE(fl_method_success_response_new(null_val));
  }
  if (!stream_copy_file(canon_source.c_str(), dest)) {
    return err_resp("SAVE_FAILED", "Unable to write destination file");
  }
  g_autoptr(FlValue) val = fl_value_new_string(dest);
  return FL_METHOD_RESPONSE(fl_method_success_response_new(val));
}

gboolean on_drag_motion(GtkWidget*, GdkDragContext*, gint, gint, guint, gpointer user_data) {
  auto* self = static_cast<LinuxMediaPickerChannel*>(user_data);
  if (!self->drag_inside && self->picker_channel) {
    self->drag_inside = TRUE;
    fl_method_channel_invoke_method(self->picker_channel, "onDragEntered", nullptr, nullptr, nullptr, nullptr);
  }
  return FALSE;
}

void on_drag_leave(GtkWidget*, GdkDragContext*, guint, gpointer user_data) {
  auto* self = static_cast<LinuxMediaPickerChannel*>(user_data);
  if (self->drag_inside && self->picker_channel) {
    self->drag_inside = FALSE;
    fl_method_channel_invoke_method(self->picker_channel, "onDragExited", nullptr, nullptr, nullptr, nullptr);
  }
}

void on_drag_data_received(GtkWidget*, GdkDragContext*, gint, gint,
                           GtkSelectionData* selection_data, guint, guint, gpointer user_data) {
  auto* self = static_cast<LinuxMediaPickerChannel*>(user_data);
  if (self->drag_inside && self->picker_channel) {
    self->drag_inside = FALSE;
    fl_method_channel_invoke_method(self->picker_channel, "onDragExited", nullptr, nullptr, nullptr, nullptr);
  }
  if (!self->picker_channel || !selection_data) return;

  gchar** uris = gtk_selection_data_get_uris(selection_data);
  if (!uris) return;
  g_autoptr(FlValue) dropped = fl_value_new_list();
  for (gsize i = 0; uris[i] != nullptr; ++i) {
    g_autofree gchar* local_path = g_filename_from_uri(uris[i], nullptr, nullptr);
    if (!local_path) continue;
    std::string canon;
    int64_t size_bytes = 0;
    if (!linux_media_guard::ResolveDroppedRegularFile(local_path, &canon, &size_bytes)) continue;
    const std::string mime = guess_mime_type(canon.c_str());
    fl_value_append_take(dropped, build_payload(canon.c_str(), mime.c_str(), size_bytes, false));
  }
  g_strfreev(uris);
  if (fl_value_get_length(dropped) > 0) {
    fl_method_channel_invoke_method(self->picker_channel, "onFilesDropped", dropped, nullptr, nullptr, nullptr);
  }
}

void handle_picker_method(FlMethodChannel*, FlMethodCall* call, gpointer user_data) {
  auto* self = static_cast<LinuxMediaPickerChannel*>(user_data);
  const std::string method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlMethodResponse) res = nullptr;

  if (method == "pickVisualMedia") {
    res = run_open_dialog(self, true, arg_bool(args, "allowVideo", true), arg_max_bytes(args));
  } else if (method == "pickDocument") {
    res = run_open_dialog(self, false, false, arg_max_bytes(args));
  } else if (method == "capturePhoto") {
    res = err_resp("UNAVAILABLE", "Camera capture is unavailable on desktop");
  } else if (method == "readClipboardImage") {
    res = handle_read_clipboard_image(arg_max_bytes(args));
  } else if (method == "cleanupStagingFile") {
    g_autoptr(FlValue) val =
        fl_value_new_bool(cleanup_staging_file(arg_str(args, "path")) ? TRUE : FALSE);
    res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
  } else {
    res = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, res, nullptr);
}

void handle_actions_method(FlMethodChannel*, FlMethodCall* call, gpointer user_data) {
  auto* self = static_cast<LinuxMediaPickerChannel*>(user_data);
  const std::string method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlMethodResponse) res = nullptr;

  if (method == "openWithSystemApp" || method == "shareFile") {
    const std::string raw_path = arg_str(args, "path");
    std::string canon;
    if (raw_path.empty()) {
      res = err_resp("INVALID_ARGUMENT", "File path is required");
    } else if (!linux_media_guard::ResolveAllowedActionFile(raw_path, &canon)) {
      res = err_resp("PERMISSION_DENIED", "File path is outside allowed media directories");
    } else if (linux_media_guard::IsBlockedExecutablePath(raw_path) ||
               linux_media_guard::IsBlockedExecutablePath(canon)) {
      res = err_resp("BLOCKED_EXECUTABLE_TYPE",
                     "Opening or sharing executable files directly is blocked; use Save As instead");
    } else {
      const bool ok = (method == "shareFile")
          ? linux_media_guard::ShowItemInFileManager(canon)
          : linux_media_guard::LaunchFileUri(canon);
      g_autoptr(FlValue) val = fl_value_new_bool(ok ? TRUE : FALSE);
      res = FL_METHOD_RESPONSE(fl_method_success_response_new(val));
    }
  } else if (method == "saveAsFile") {
    res = handle_save_as_file(self, args);
  } else {
    res = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, res, nullptr);
}

}  // namespace

LinuxMediaPickerChannel* linux_media_picker_channel_new(
    FlBinaryMessenger* messenger, GtkWindow* window) {
  auto* self = new LinuxMediaPickerChannel();
  self->window = window;
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  self->picker_channel = fl_method_channel_new(
      messenger, "chat.videocall/media_picker", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      self->picker_channel, handle_picker_method, self, nullptr);
  self->actions_channel = fl_method_channel_new(
      messenger, "chat.videocall/media_actions", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      self->actions_channel, handle_actions_method, self, nullptr);

  if (self->window) {
    GtkWidget* widget = GTK_WIDGET(self->window);
    static const GtkTargetEntry kDropTargets[] = {
        {const_cast<gchar*>("text/uri-list"), 0, 0},
    };
    gtk_drag_dest_set(widget, GTK_DEST_DEFAULT_ALL, kDropTargets, 1, GDK_ACTION_COPY);
    self->drag_motion_id = g_signal_connect(widget, "drag-motion", G_CALLBACK(on_drag_motion), self);
    self->drag_leave_id = g_signal_connect(widget, "drag-leave", G_CALLBACK(on_drag_leave), self);
    self->drag_data_id =
        g_signal_connect(widget, "drag-data-received", G_CALLBACK(on_drag_data_received), self);
  }
  return self;
}

void linux_media_picker_channel_dispose(LinuxMediaPickerChannel* self) {
  if (!self) return;
  if (self->window && GTK_IS_WIDGET(self->window)) {
    GtkWidget* widget = GTK_WIDGET(self->window);
    if (self->drag_motion_id != 0) g_signal_handler_disconnect(widget, self->drag_motion_id);
    if (self->drag_leave_id != 0) g_signal_handler_disconnect(widget, self->drag_leave_id);
    if (self->drag_data_id != 0) g_signal_handler_disconnect(widget, self->drag_data_id);
    gtk_drag_dest_unset(widget);
  }
  if (self->picker_channel) {
    fl_method_channel_set_method_call_handler(self->picker_channel, nullptr, nullptr, nullptr);
  }
  if (self->actions_channel) {
    fl_method_channel_set_method_call_handler(self->actions_channel, nullptr, nullptr, nullptr);
  }
  g_clear_object(&self->picker_channel);
  g_clear_object(&self->actions_channel);
  delete self;
}
