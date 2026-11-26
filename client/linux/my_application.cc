#include "my_application.h"

#include <flutter_linux/flutter_linux.h>

#include "desktop_call_bridge.h"
#include "flutter/generated_plugin_registrant.h"
#include "media_picker_channel.h"
#include "platform_storage_channel.h"

struct _MyApplication {
  GtkApplication parent_instance;
  char** dart_entrypoint_arguments;
  DesktopCallBridge* call_bridge;
  LinuxPlatformStorageChannel* storage_channel;
  LinuxMediaPickerChannel* media_picker_channel;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);
  GtkWindow* window =
      GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));

  gtk_window_set_title(window, "Chat & Video Call");
  gtk_window_set_default_size(window, 1280, 720);
  gtk_widget_show(GTK_WIDGET(window));

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(
      project, self->dart_entrypoint_arguments);

  FlView* view = fl_view_new(project);
  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));

  FlEngine* engine = fl_view_get_engine(view);
  FlBinaryMessenger* messenger = fl_engine_get_binary_messenger(engine);
  self->call_bridge = desktop_call_bridge_new(
      messenger,
      fl_engine_get_texture_registrar(engine),
      window);
  self->storage_channel = linux_platform_storage_channel_new(messenger);
  self->media_picker_channel = linux_media_picker_channel_new(messenger, window);

  gtk_widget_grab_focus(GTK_WIDGET(view));
}

static gboolean my_application_local_command_line(GApplication* application,
                                                  gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    g_warning("Failed to register application");
    *exit_status = 1;
    return TRUE;
  }

  g_application_activate(application);
  *exit_status = 0;
  return TRUE;
}

static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  if (self->media_picker_channel != nullptr) {
    linux_media_picker_channel_dispose(self->media_picker_channel);
    self->media_picker_channel = nullptr;
  }
  if (self->storage_channel != nullptr) {
    linux_platform_storage_channel_dispose(self->storage_channel);
    self->storage_channel = nullptr;
  }
  if (self->call_bridge != nullptr) {
    desktop_call_bridge_dispose(self->call_bridge);
    self->call_bridge = nullptr;
  }
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line =
      my_application_local_command_line;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {
  self->dart_entrypoint_arguments = nullptr;
  self->call_bridge = nullptr;
  self->storage_channel = nullptr;
  self->media_picker_channel = nullptr;
}

MyApplication* my_application_new() {
  return MY_APPLICATION(g_object_new(
      my_application_get_type(),
      "application-id", "com.chatvideocall.client",
      "flags", G_APPLICATION_NON_UNIQUE,
      nullptr));
}
