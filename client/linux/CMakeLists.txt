# Linux Desktop Flutter scaffold (Ubuntu 22.04/24.04 & Debian 12).
# Policy: NEVER bundle libpipewire, libspa, or xdg-desktop-portal in AppImage (HRK-02).
cmake_minimum_required(VERSION 3.13)
project(chat_client LANGUAGES CXX)
set(BINARY_NAME "chat_client")
set(APPLICATION_ID "com.chatvideocall.client")
