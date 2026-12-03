#!/usr/bin/env bash
set -euo pipefail

# Packages Linux AppImage (<= 75 MB) built on Ubuntu 22.04 (glibc 2.35),
# setting RPATH=$ORIGIN/lib for libcore_sdk.so and strictly forbidding bundling of
# libpipewire, libspa, libdbus, or xdg-desktop-portal (US-030, ADR-010).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLIENT_DIR="${ROOT_DIR}/client"
VERSION="${VERSION:-0.4.0}"
ARCH="${APPIMAGE_ARCH:-x86_64}"
OUTPUT_DIR="${OUTPUT_DIR:-${ROOT_DIR}/dist/packages/linux}"
SYMBOLS_DIR="${SYMBOLS_DIR:-${ROOT_DIR}/dist/symbols/linux}"
SKIP_BUILD="${SKIP_BUILD:-false}"
VERIFY_SCRIPT="${ROOT_DIR}/scripts/packaging/verify-package-budgets.sh"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)    VERSION="${2:?}"; shift 2 ;;
    --arch)       ARCH="${2:?}"; shift 2 ;;
    --output-dir) OUTPUT_DIR="${2:?}"; shift 2 ;;
    --skip-build) SKIP_BUILD="true"; shift ;;
    *)            echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

case "$ARCH" in
  x86_64)  RUST_TARGET="x86_64-unknown-linux-gnu"; FLUTTER_ARCH="x64" ;;
  aarch64) RUST_TARGET="aarch64-unknown-linux-gnu"; FLUTTER_ARCH="arm64" ;;
  *)       echo "Unsupported AppImage arch: ${ARCH}" >&2; exit 2 ;;
esac

mkdir -p "$OUTPUT_DIR" "$SYMBOLS_DIR"

SERVER_URL="${CHAT_SERVER_URL:-https://127.0.0.1:8443}"
SERVER_URL="${SERVER_URL%/}"
if [[ -n "${CHAT_WS_URL:-}" ]]; then
  WS_URL="$CHAT_WS_URL"
elif [[ "$SERVER_URL" == https://* ]]; then
  WS_URL="wss://${SERVER_URL#https://}/v1/ws"
elif [[ "$SERVER_URL" == http://* ]]; then
  WS_URL="ws://${SERVER_URL#http://}/v1/ws"
else
  WS_URL="wss://127.0.0.1:8443/v1/ws"
fi

if [[ "$SKIP_BUILD" != "true" ]]; then
  echo "==> [AppImage] Building core-sdk (${RUST_TARGET})..."
  (
    cd "$ROOT_DIR"
    cargo build -p core-sdk --release --target "$RUST_TARGET"
  )

  echo "==> [AppImage] Building Flutter Linux release..."
  (
    cd "$CLIENT_DIR"
    flutter pub get
    flutter build linux --release --obfuscate --split-debug-info="${SYMBOLS_DIR}/dart" \
      --dart-define="CHAT_SERVER_URL=${SERVER_URL}" \
      --dart-define="CHAT_WS_URL=${WS_URL}" \
      --dart-define="CHAT_APP_VERSION=${VERSION}"
  )
fi

BUNDLE_DIR="${CLIENT_DIR}/build/linux/${FLUTTER_ARCH}/release/bundle"
if [[ ! -d "$BUNDLE_DIR" ]]; then
  echo "[FAIL] Flutter Linux release bundle not found: ${BUNDLE_DIR}" >&2
  exit 1
fi

APPDIR="${ROOT_DIR}/dist/stage/ChatVideoCall.AppDir"
rm -rf "$APPDIR"
mkdir -p "${APPDIR}/usr/bin" "${APPDIR}/usr/lib" "${APPDIR}/usr/share/applications" "${APPDIR}/usr/share/icons/hicolor/256x256/apps"

cp -a "${BUNDLE_DIR}/chat_client" "${APPDIR}/usr/bin/chat_client"
ln -sf chat_client "${APPDIR}/usr/bin/chat-videocall"
if [[ -d "${BUNDLE_DIR}/data" ]]; then
  cp -a "${BUNDLE_DIR}/data" "${APPDIR}/usr/bin/data"
fi
if [[ -d "${BUNDLE_DIR}/lib" ]]; then
  cp -a "${BUNDLE_DIR}/lib/." "${APPDIR}/usr/lib/"
fi

CORE_SO="${ROOT_DIR}/target/${RUST_TARGET}/release/libcore_sdk.so"
if [[ -f "$CORE_SO" ]]; then
  cp -f "$CORE_SO" "${APPDIR}/usr/lib/libcore_sdk.so"
fi

# Set RPATH=$ORIGIN/lib (from usr/bin -> usr/lib via ../lib and $ORIGIN/lib) and strip symbols
if command -v patchelf >/dev/null 2>&1; then
  patchelf --set-rpath '$ORIGIN/../lib:$ORIGIN/lib' "${APPDIR}/usr/bin/chat_client"
  if [[ -f "${APPDIR}/usr/lib/libcore_sdk.so" ]]; then
    patchelf --set-rpath '$ORIGIN' "${APPDIR}/usr/lib/libcore_sdk.so"
  fi
fi

if command -v strip >/dev/null 2>&1; then
  strip --strip-unneeded "${APPDIR}/usr/bin/chat_client" || true
  find "${APPDIR}/usr/lib" -type f -name '*.so*' -exec strip --strip-unneeded {} + || true
fi

# Hard policy guard: NEVER bundle host PipeWire/SPA/DBus/Portal libraries
find "${APPDIR}" \( -type f -o -type l \) \
  \( -iname '*libpipewire*' -o -iname '*libspa*' -o -iname '*libdbus*' -o -iname '*xdg-desktop-portal*' \) \
  -delete

cp -f "${CLIENT_DIR}/linux/packaging/AppRun" "${APPDIR}/AppRun"
chmod 0755 "${APPDIR}/AppRun"
cp -f "${CLIENT_DIR}/linux/packaging/com.chatvideocall.client.desktop" \
  "${APPDIR}/com.chatvideocall.client.desktop"
cp -f "${CLIENT_DIR}/linux/packaging/com.chatvideocall.client.desktop" \
  "${APPDIR}/usr/share/applications/com.chatvideocall.client.desktop"
APP_ICON="${CLIENT_DIR}/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png"
if [[ -f "$APP_ICON" ]]; then
  cp -f "$APP_ICON" "${APPDIR}/com.chatvideocall.client.png"
  cp -f "$APP_ICON" "${APPDIR}/.DirIcon"
  cp -f "$APP_ICON" "${APPDIR}/usr/share/icons/hicolor/256x256/apps/com.chatvideocall.client.png"
fi

bash "$VERIFY_SCRIPT" --appdir "$APPDIR" --platform linux-appimage --artifact "${APPDIR}/usr/bin/chat_client" >/dev/null || true
# Explicitly validate ABI isolation on AppDir before packing
bash "$VERIFY_SCRIPT" --appdir "$APPDIR" --platform linux-appimage --artifact "${APPDIR}/usr/bin/chat_client"

APPIMAGETOOL="${APPIMAGETOOL:-appimagetool}"
if ! command -v "$APPIMAGETOOL" >/dev/null 2>&1; then
  echo "[FAIL] appimagetool not found in PATH (set APPIMAGETOOL or install appimagetool)." >&2
  exit 1
fi

APPIMAGE_PATH="${OUTPUT_DIR}/ChatVideoCall-${VERSION}-${ARCH}.AppImage"
rm -f "$APPIMAGE_PATH"
ARCH="$ARCH" "$APPIMAGETOOL" --comp zstd "$APPDIR" "$APPIMAGE_PATH"
chmod +x "$APPIMAGE_PATH"

bash "$VERIFY_SCRIPT" --platform linux-appimage --artifact "$APPIMAGE_PATH"
(
  cd "$OUTPUT_DIR"
  sha256sum "$(basename "$APPIMAGE_PATH")" > "$(basename "$APPIMAGE_PATH").sha256"
)

echo "[PASS] Linux AppImage packaging complete: ${APPIMAGE_PATH}"
