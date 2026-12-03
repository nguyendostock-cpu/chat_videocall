# Windows Flutter Runner CMake scaffold (Per-Monitor DPI v2 enabled via main.cpp & runner.exe.manifest).
cmake_minimum_required(VERSION 3.14)
project(chat_client LANGUAGES CXX)

set(BINARY_NAME "chat_client")
cmake_policy(VERSION 3.14...3.25)

get_property(IS_MULTICONFIG GLOBAL PROPERTY GENERATOR_IS_MULTI_CONFIG)
if(IS_MULTICONFIG)
  set(CMAKE_CONFIGURATION_TYPES "Debug;Profile;Release"
    CACHE STRING "" FORCE)
else()
  if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
    set(CMAKE_BUILD_TYPE "Debug" CACHE
      STRING "Flutter build mode" FORCE)
    set_property(CACHE CMAKE_BUILD_TYPE PROPERTY STRINGS
      "Debug" "Profile" "Release")
  endif()
endif()

set(CMAKE_EXE_LINKER_FLAGS_PROFILE "${CMAKE_EXE_LINKER_FLAGS_RELEASE}")
set(CMAKE_SHARED_LINKER_FLAGS_PROFILE "${CMAKE_SHARED_LINKER_FLAGS_RELEASE}")
set(CMAKE_C_FLAGS_PROFILE "${CMAKE_C_FLAGS_RELEASE}")
set(CMAKE_CXX_FLAGS_PROFILE "${CMAKE_CXX_FLAGS_RELEASE}")

add_definitions(-DUNICODE -D_UNICODE)

function(APPLY_STANDARD_SETTINGS TARGET)
  target_compile_features(${TARGET} PUBLIC cxx_std_17)
  target_compile_options(${TARGET} PRIVATE /W4 /WX /wd"4100")
  target_compile_options(${TARGET} PRIVATE /EHsc)
  target_compile_definitions(${TARGET} PRIVATE "_HAS_EXCEPTIONS=0")
  target_compile_definitions(${TARGET} PRIVATE "$<$<CONFIG:Debug>:_DEBUG>")
endfunction()

set(CHAT_WINDOWS_RUNNER_SOURCES
  "runner/main.cpp"
  "runner/flutter_window.cpp"
  "runner/desktop_call_bridge.cpp"
  "runner/dib_png_encoder_win.cpp"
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
  target_compile_features(${BINARY_NAME} PUBLIC cxx_std_17)
  target_compile_options(${BINARY_NAME} PRIVATE /EHsc /W4 /wd"4100")
  target_compile_definitions(${BINARY_NAME} PRIVATE UNICODE _UNICODE NOMINMAX)
  target_include_directories(${BINARY_NAME} PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
  target_link_libraries(${BINARY_NAME} PRIVATE
    flutter
    flutter_wrapper_app
    flutter_wrapper_plugin
    d3d11
    dxgi
    dwmapi
    ole32
    propsys
    runtimeobject
    shcore
    shell32
    shlwapi
    user32
    gdi32
    comdlg32
    windowscodecs
    windowsapp
  )
  add_dependencies(${BINARY_NAME} flutter_assemble)
  include(flutter/generated_plugins.cmake)

  # === Installation ===
  set(BUILD_BUNDLE_DIR "$<TARGET_FILE_DIR:${BINARY_NAME}>")
  set(CMAKE_VS_INCLUDE_INSTALL_TO_DEFAULT_BUILD 1)
  if(CMAKE_INSTALL_PREFIX_INITIALIZED_TO_DEFAULT)
    set(CMAKE_INSTALL_PREFIX "${BUILD_BUNDLE_DIR}" CACHE PATH "..." FORCE)
  endif()

  set(INSTALL_BUNDLE_DATA_DIR "${CMAKE_INSTALL_PREFIX}/data")
  set(INSTALL_BUNDLE_LIB_DIR "${CMAKE_INSTALL_PREFIX}")

  install(TARGETS ${BINARY_NAME} RUNTIME DESTINATION "${CMAKE_INSTALL_PREFIX}"
    COMPONENT Runtime)

  install(FILES "${FLUTTER_ICU_DATA_FILE}" DESTINATION "${INSTALL_BUNDLE_DATA_DIR}"
    COMPONENT Runtime)

  install(FILES "${FLUTTER_LIBRARY}" DESTINATION "${INSTALL_BUNDLE_LIB_DIR}"
    COMPONENT Runtime)

  if(PLUGIN_BUNDLED_LIBRARIES)
    install(FILES "${PLUGIN_BUNDLED_LIBRARIES}"
      DESTINATION "${INSTALL_BUNDLE_LIB_DIR}"
      COMPONENT Runtime)
  endif()

  set(NATIVE_ASSETS_DIR "${PROJECT_BUILD_DIR}native_assets/windows/")
  install(DIRECTORY "${NATIVE_ASSETS_DIR}"
    DESTINATION "${INSTALL_BUNDLE_LIB_DIR}"
    COMPONENT Runtime
    OPTIONAL)

  set(FLUTTER_ASSET_DIR_NAME "flutter_assets")
  install(CODE "
    file(REMOVE_RECURSE \"${INSTALL_BUNDLE_DATA_DIR}/${FLUTTER_ASSET_DIR_NAME}\")
    " COMPONENT Runtime)
  install(DIRECTORY "${PROJECT_BUILD_DIR}/${FLUTTER_ASSET_DIR_NAME}"
    DESTINATION "${INSTALL_BUNDLE_DATA_DIR}" COMPONENT Runtime)

  install(FILES "${AOT_LIBRARY}" DESTINATION "${INSTALL_BUNDLE_DATA_DIR}"
    CONFIGURATIONS Profile;Release
    COMPONENT Runtime)
endif()
