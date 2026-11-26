# Windows Flutter Runner CMake scaffold (Per-Monitor DPI v2 enabled via runner.exe.manifest).
cmake_minimum_required(VERSION 3.14)
project(chat_client LANGUAGES CXX)

set(BINARY_NAME "chat_client")
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

set(CHAT_WINDOWS_RUNNER_SOURCES
  "runner/flutter_window.cpp"
  "runner/desktop_call_bridge.cpp"
  "runner/gpu_texture_pool.cpp"
  "runner/media_picker_channel.cpp"
  "runner/media_staging_win.cpp"
  "runner/platform_media_channels.cpp"
  "runner/platform_storage_channel.cpp"
  "runner/screen_share_channel.cpp"
  "runner/wgc_capture_session.cpp"
  "runner/wgc_frame_converter.cpp"
  "runner/win32_source_enumerator.cpp"
  "runner/runner.exe.manifest"
  "flutter/generated_plugin_registrant.cc"
)

if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/flutter/CMakeLists.txt")
  add_subdirectory("flutter")
  add_executable(${BINARY_NAME} WIN32 ${CHAT_WINDOWS_RUNNER_SOURCES})
  target_compile_definitions(${BINARY_NAME} PRIVATE UNICODE _UNICODE NOMINMAX)
  target_link_libraries(${BINARY_NAME} PRIVATE
    flutter
    flutter_wrapper_app
    d3d11
    dwmapi
    ole32
    runtimeobject
    shcore
    shell32
    user32
  )
  include(flutter/generated_plugins.cmake)
endif()
