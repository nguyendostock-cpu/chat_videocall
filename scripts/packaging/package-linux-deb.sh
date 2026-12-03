#!/usr/bin/env bash
set -euo pipefail

# Packages Ubuntu/Debian .deb (<= 45 MB) with complete Depends:, RPATH=$ORIGIN/lib,
# stripped symbols, and zero bundled PipeWire/Portal ABI libraries (US-030).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLIENT_DIR="${ROOT_DIR}/client"
VERSION="${VERSION:-0.4.0}"
ARCH="${DEB_ARCH:-amd64}"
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
  amd64) RUST_TARGET="x86_64-unknown-linux-gnu"; FLUTTER_ARCH="x64" ;;
  arm64) RUST_TARGET="aarch64-unknown-linux-gnu"; FLUTTER_ARCH="arm64" ;;
  *)     echo "Unsupported Debian arch: ${ARCH}" >&2; exit 2 ;;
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
  echo "==> [Linux .deb] Building core-sdk (${RUST_TARGET})..."
  (
    cd "$ROOT_DIR"
    cargo build -p core-sdk --release --target "$RUST_TARGET"
  )

  echo "==> [Linux .deb] Building Flutter Linux release..."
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

DEB_ROOT="${ROOT_DIR}/dist/stage/linux-deb"
rm -rf "$DEB_ROOT"
mkdir -p \
  "${DEB_ROOT}/DEBIAN" \
  "${DEB_ROOT}/opt/chat-videocall/lib" \
  "${DEB_ROOT}/usr/bin" \
  "${DEB_ROOT}/usr/share/applications" \
  "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps"

cp -a "${BUNDLE_DIR}/." "${DEB_ROOT}/opt/chat-videocall/"

CORE_SO="${ROOT_DIR}/target/${RUST_TARGET}/release/libcore_sdk.so"
if [[ -f "$CORE_SO" ]]; then
  cp -f "$CORE_SO" "${DEB_ROOT}/opt/chat-videocall/lib/libcore_sdk.so"
fi

# Strip binaries and enforce RPATH=$ORIGIN/lib
if command -v strip >/dev/null 2>&1; then
  strip --strip-unneeded "${DEB_ROOT}/opt/chat-videocall/chat_client" || true
  find "${DEB_ROOT}/opt/chat-videocall/lib" -type f -name '*.so*' -exec strip --strip-unneeded {} + || true
fi

if command -v patchelf >/dev/null 2>&1; then
  patchelf --set-rpath '$ORIGIN/lib' "${DEB_ROOT}/opt/chat-videocall/chat_client"
  if [[ -f "${DEB_ROOT}/opt/chat-videocall/lib/libcore_sdk.so" ]]; then
    patchelf --set-rpath '$ORIGIN' "${DEB_ROOT}/opt/chat-videocall/lib/libcore_sdk.so"
  fi
fi

# Never bundle host system PipeWire/Portal libraries inside .deb
find "${DEB_ROOT}/opt/chat-videocall/lib" -maxdepth 2 \( -name '*libpipewire*' -o -name '*libspa*' -o -name '*libdbus*' \) -delete

ln -sf /opt/chat-videocall/chat_client "${DEB_ROOT}/usr/bin/chat-videocall"
cp -f "${CLIENT_DIR}/linux/packaging/com.chatvideocall.client.desktop" \
  "${DEB_ROOT}/usr/share/applications/com.chatvideocall.client.desktop"
APP_ICON="${CLIENT_DIR}/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png"
if [[ -f "$APP_ICON" ]]; then
  cp -f "$APP_ICON" "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps/com.chatvideocall.client.png"
fi

INSTALLED_KB="$(du -sk "${DEB_ROOT}/opt" | awk '{print $1}')"
sed \
  -e "s/@VERSION@/${VERSION}/g" \
  -e "s/@ARCH@/${ARCH}/g" \
  -e "s/@INSTALLED_SIZE@/${INSTALLED_KB}/g" \
  "${CLIENT_DIR}/linux/packaging/debian/control.in" > "${DEB_ROOT}/DEBIAN/control"

cp -f "${CLIENT_DIR}/linux/packaging/debian/postinst" "${DEB_ROOT}/DEBIAN/postinst"
cp -f "${CLIENT_DIR}/linux/packaging/debian/prerm" "${DEB_ROOT}/DEBIAN/prerm"
chmod 0755 "${DEB_ROOT}/DEBIAN/postinst" "${DEB_ROOT}/DEBIAN/prerm"

DEB_PATH="${OUTPUT_DIR}/chat-videocall_${VERSION}_${ARCH}.deb"
rm -f "$DEB_PATH"
dpkg-deb --build --root-owner-group -Zxz "$DEB_ROOT" "$DEB_PATH"

dpkg-deb --info "$DEB_PATH" | grep -E 'Depends:|Package:|Version:'
bash "$VERIFY_SCRIPT" --platform linux-deb --artifact "$DEB_PATH"

(
  cd "$OUTPUT_DIR"
  sha256sum "$(basename "$DEB_PATH")" > "$(basename "$DEB_PATH").sha256"
)
echo "[PASS] Linux .deb packaging complete: ${DEB_PATH}"
