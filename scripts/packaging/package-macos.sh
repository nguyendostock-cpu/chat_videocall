#!/usr/bin/env bash
set -euo pipefail

# Packages macOS single-arch .dmg (<= 45 MB) with Hardened Runtime, Release
# entitlements, symbol stripping, and optional Apple Notarization (US-030).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLIENT_DIR="${ROOT_DIR}/client"
VERSION="${VERSION:-0.4.0}"
ARCH="${ARCH:-arm64}"
OUTPUT_DIR="${OUTPUT_DIR:-${ROOT_DIR}/dist/packages/macos}"
SYMBOLS_DIR="${SYMBOLS_DIR:-${ROOT_DIR}/dist/symbols/macos}"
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
  arm64)  RUST_TARGET="aarch64-apple-darwin" ;;
  x86_64) RUST_TARGET="x86_64-apple-darwin" ;;
  *)      echo "Unsupported macOS single-arch: ${ARCH} (expected arm64 or x86_64)" >&2; exit 2 ;;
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
  bash "${ROOT_DIR}/scripts/packaging/prepare-apple-scaffold.sh" --platform macos

  echo "==> [macOS] Building core-sdk (${RUST_TARGET})..."
  (
    cd "$ROOT_DIR"
    cargo build -p core-sdk --release --target "$RUST_TARGET"
  )

  echo "==> [macOS] Building Flutter macOS release (single-arch ${ARCH})..."
  (
    cd "$CLIENT_DIR"
    flutter pub get
    flutter build macos --release --obfuscate --split-debug-info="${SYMBOLS_DIR}/dart" \
      --dart-define="CHAT_SERVER_URL=${SERVER_URL}" \
      --dart-define="CHAT_WS_URL=${WS_URL}" \
      --dart-define="CHAT_APP_VERSION=${VERSION}"
  )
fi

APP_BUNDLE="${CLIENT_DIR}/build/macos/Build/Products/Release/chat_client.app"
if [[ ! -d "$APP_BUNDLE" ]]; then
  APP_BUNDLE="$(find "${CLIENT_DIR}/build/macos/Build/Products/Release" -maxdepth 1 -name '*.app' | head -n 1 || true)"
fi
if [[ -z "$APP_BUNDLE" || ! -d "$APP_BUNDLE" ]]; then
  echo "[FAIL] Built macOS .app bundle not found under ${CLIENT_DIR}/build/macos/Build/Products/Release" >&2
  exit 1
fi

CORE_DYLIB="${ROOT_DIR}/target/${RUST_TARGET}/release/libcore_sdk.dylib"
FRAMEWORKS_DIR="${APP_BUNDLE}/Contents/Frameworks"
mkdir -p "$FRAMEWORKS_DIR"
if [[ -f "$CORE_DYLIB" ]]; then
  cp -f "$CORE_DYLIB" "${FRAMEWORKS_DIR}/libcore_sdk.dylib"
  strip -x "${FRAMEWORKS_DIR}/libcore_sdk.dylib" || true
fi

# Strip debug symbols from main Mach-O binary while archiving dSYM outside bundle
MAIN_BIN="${APP_BUNDLE}/Contents/MacOS/chat_client"
if [[ -f "$MAIN_BIN" ]]; then
  dsymutil "$MAIN_BIN" -o "${SYMBOLS_DIR}/chat_client.dSYM" >/dev/null 2>&1 || true
  strip -x "$MAIN_BIN" || true
fi

# Enforce single-arch thin slice inside frameworks/dylibs to keep .dmg <= 45 MB
if command -v lipo >/dev/null 2>&1 && [[ -f "$MAIN_BIN" ]]; then
  if lipo -info "$MAIN_BIN" 2>/dev/null | grep -q 'Architectures in the fat file'; then
    lipo "$MAIN_BIN" -thin "$ARCH" -output "${MAIN_BIN}.thin"
    mv "${MAIN_BIN}.thin" "$MAIN_BIN"
    chmod +x "$MAIN_BIN"
  fi
fi

ENTITLEMENTS="${CLIENT_DIR}/macos/Runner/Release.entitlements"
SIGN_IDENTITY="${MACOS_CODESIGN_IDENTITY:-}"

if [[ -n "$SIGN_IDENTITY" ]]; then
  echo "==> [macOS] Signing app bundle with Hardened Runtime..."
  find "$FRAMEWORKS_DIR" -maxdepth 2 \( -name '*.dylib' -o -name '*.framework' \) -print0 \
    | xargs -0 -I{} codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "{}"
  codesign --force --deep --options runtime --timestamp \
    --entitlements "$ENTITLEMENTS" \
    --sign "$SIGN_IDENTITY" \
    "$APP_BUNDLE"
  codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"
else
  echo "==> [macOS] Ad-hoc signing app bundle for \$0 local/internal distribution..."
  if [[ -f "${FRAMEWORKS_DIR}/libcore_sdk.dylib" ]]; then
    codesign --force --sign - "${FRAMEWORKS_DIR}/libcore_sdk.dylib"
  fi
  codesign --force --deep --sign - "$APP_BUNDLE"
  codesign --verify --deep --strict "$APP_BUNDLE"
fi

STAGE_DMG_DIR="${ROOT_DIR}/dist/stage/macos-dmg"
rm -rf "$STAGE_DMG_DIR"
mkdir -p "$STAGE_DMG_DIR"
cp -R "$APP_BUNDLE" "$STAGE_DMG_DIR/"
ln -s /Applications "${STAGE_DMG_DIR}/Applications"

DMG_PATH="${OUTPUT_DIR}/ChatVideoCall-${VERSION}-macos-${ARCH}.dmg"
rm -f "$DMG_PATH"
hdiutil create -volname "Chat & Video Call" \
  -srcfolder "$STAGE_DMG_DIR" \
  -ov -format UDZO -imagekey zlib-level=9 \
  "$DMG_PATH"

if [[ -n "$SIGN_IDENTITY" ]]; then
  codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DMG_PATH"
fi

if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
  echo "==> [macOS] Submitting .dmg for Apple Notarization..."
  xcrun notarytool submit "$DMG_PATH" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG_PATH"
  xcrun stapler validate "$DMG_PATH"
elif [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
  echo "==> [macOS] Submitting .dmg for Apple Notarization (Apple ID)..."
  xcrun notarytool submit "$DMG_PATH" \
    --apple-id "$APPLE_ID" \
    --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD" \
    --wait
  xcrun stapler staple "$DMG_PATH"
  xcrun stapler validate "$DMG_PATH"
fi

bash "$VERIFY_SCRIPT" --platform macos --artifact "$DMG_PATH"
(
  cd "$OUTPUT_DIR"
  shasum -a 256 "$(basename "$DMG_PATH")" > "$(basename "$DMG_PATH").sha256"
)

echo "[PASS] macOS packaging complete: ${DMG_PATH}"
