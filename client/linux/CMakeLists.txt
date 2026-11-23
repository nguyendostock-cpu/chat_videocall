# Linux Desktop Flutter scaffold (Ubuntu 22.04/24.04 & Debian 12).
# Policy: NEVER bundle libpipewire, libspa, or xdg-desktop-portal in AppImage (HRK-02).
cmake_minimum_required(VERSION 3.13)
project(chat_client LANGUAGES CXX)

set(BINARY_NAME "chat_client")
set(APPLICATION_ID "com.chatvideocall.client")
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(PkgConfig REQUIRED)
pkg_check_modules(GTK REQUIRED IMPORTED_TARGET gtk+-3.0)
pkg_check_modules(GIO REQUIRED IMPORTED_TARGET gio-2.0)

set(CHAT_LINUX_RUNNER_SOURCES
  "main.cc"
  "my_application.cc"
  "desktop_call_bridge.cc"
  "desktop_notifications.cc"
  "linux_gpu_texture_pool.cc"
  "platform_media_channels.cc"
  "screen_share_channel.cc"
  "screen_share_payloads.cc"
  "wayland_portal_screencast.cc"
  "x11_source_capture.cc"
  "flutter/generated_plugin_registrant.cc"
)

if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/flutter/CMakeLists.txt")
  add_subdirectory("flutter")
  add_executable(${BINARY_NAME} ${CHAT_LINUX_RUNNER_SOURCES})
  target_link_libraries(${BINARY_NAME} PRIVATE
    flutter
    PkgConfig::GTK
    PkgConfig::GIO
  )
  include(flutter/generated_plugins.cmake)
endif()
