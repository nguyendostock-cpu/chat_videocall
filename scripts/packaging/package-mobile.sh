#!/usr/bin/env bash
set -euo pipefail

# Packages Mobile release builds (US-031, ADR-010):
#   - Android: split-per-abi (.apk <= 35 MB/ABI + multi-ABI .aab <= 65 MB), obfuscated + tree-shaken icons
#   - iOS: signed .ipa when IOS_CODESIGN_ENABLED=true, or unsigned/ad-hoc .ipa (<= 35 MB, $0 mode),
#          verifying 0 SQLite/WAL in NSE

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLIENT_DIR="${ROOT_DIR}/client"
TARGET="all"
VERSION="${VERSION:-0.4.0}"
OUTPUT_DIR="${OUTPUT_DIR:-${ROOT_DIR}/dist/packages/mobile}"
SYMBOLS_DIR="${SYMBOLS_DIR:-${ROOT_DIR}/dist/symbols/mobile}"
SKIP_BUILD="${SKIP_BUILD:-false}"
VERIFY_SCRIPT="${ROOT_DIR}/scripts/packaging/verify-package-budgets.sh"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)     TARGET="${2:?}"; shift 2 ;;
    --version)    VERSION="${2:?}"; shift 2 ;;
    --output-dir) OUTPUT_DIR="${2:?}"; shift 2 ;;
    --skip-build) SKIP_BUILD="true"; shift ;;
    *)            echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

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

write_sha256() {
  local artifact="$1"
  local dir
  dir="$(dirname "$artifact")"
  local base
  base="$(basename "$artifact")"
  (
    cd "$dir"
    if command -v sha256sum >/dev/null 2>&1; then
      sha256sum "$base" > "${base}.sha256"
    else
      shasum -a 256 "$base" > "${base}.sha256"
    fi
  )
}

run_with_retry() {
  local max_attempts=3
  local attempt=1
  local delay=15
  while true; do
    if "$@"; then
      return 0
    fi
    if [[ "$attempt" -ge "$max_attempts" ]]; then
      echo "[FAIL] Command failed after ${max_attempts} attempts: $*" >&2
      return 1
    fi
    echo "[WARN] Attempt ${attempt}/${max_attempts} failed; retrying in ${delay}s..." >&2
    sleep "$delay"
    attempt=$((attempt + 1))
    delay=$((delay * 2))
  done
}

mkdir -p "${OUTPUT_DIR}/android" "${OUTPUT_DIR}/ios" "${SYMBOLS_DIR}/android" "${SYMBOLS_DIR}/ios"

build_android() {
  local jni_dir="${CLIENT_DIR}/android/app/src/main/jniLibs"
  mkdir -p "${jni_dir}/arm64-v8a" "${jni_dir}/armeabi-v7a"

  if [[ "$SKIP_BUILD" != "true" ]]; then
    echo "==> [Android] Building core-sdk for arm64-v8a & armeabi-v7a..."
    (
      cd "$ROOT_DIR"
      cargo build -p core-sdk --release --target aarch64-linux-android
      cargo build -p core-sdk --release --target armv7-linux-androideabi
    )

    cp -f "${ROOT_DIR}/target/aarch64-linux-android/release/libcore_sdk.so" \
      "${jni_dir}/arm64-v8a/libcore_sdk.so"
    cp -f "${ROOT_DIR}/target/armv7-linux-androideabi/release/libcore_sdk.so" \
      "${jni_dir}/armeabi-v7a/libcore_sdk.so"

    if command -v llvm-strip >/dev/null 2>&1; then
      llvm-strip --strip-unneeded "${jni_dir}/arm64-v8a/libcore_sdk.so"
      llvm-strip --strip-unneeded "${jni_dir}/armeabi-v7a/libcore_sdk.so"
    fi

    echo "==> [Android] Building split-per-abi APK & AAB (obfuscated + tree-shake-icons)..."
    (
      cd "$CLIENT_DIR"
      flutter pub get
      run_with_retry flutter build apk --release \
        --split-per-abi \
        --target-platform android-arm,android-arm64 \
        --obfuscate \
        --split-debug-info="${SYMBOLS_DIR}/android" \
        --tree-shake-icons \
        --dart-define="CHAT_SERVER_URL=${SERVER_URL}" \
        --dart-define="CHAT_WS_URL=${WS_URL}" \
        --dart-define="CHAT_APP_VERSION=${VERSION}"
      run_with_retry flutter build appbundle --release \
        --target-platform android-arm,android-arm64 \
        --obfuscate \
        --split-debug-info="${SYMBOLS_DIR}/android" \
        --tree-shake-icons \
        --dart-define="CHAT_SERVER_URL=${SERVER_URL}" \
        --dart-define="CHAT_WS_URL=${WS_URL}" \
        --dart-define="CHAT_APP_VERSION=${VERSION}"
    )
  fi

  local apk_dir="${CLIENT_DIR}/build/app/outputs/flutter-apk"
  local aab_file="${CLIENT_DIR}/build/app/outputs/bundle/release/app-release.aab"
  local checked=0

  for abi in arm64-v8a armeabi-v7a; do
    local apk="${apk_dir}/app-${abi}-release.apk"
    if [[ -f "$apk" ]]; then
      local dest="${OUTPUT_DIR}/android/ChatVideoCall-${VERSION}-android-${abi}.apk"
      cp -f "$apk" "$dest"
      bash "$VERIFY_SCRIPT" --platform android --artifact "$dest"
      write_sha256 "$dest"
      checked=$((checked + 1))
    fi
  done

  if [[ -f "$aab_file" ]]; then
    local aab_dest="${OUTPUT_DIR}/android/ChatVideoCall-${VERSION}-android-release.aab"
    cp -f "$aab_file" "$aab_dest"
    bash "$VERIFY_SCRIPT" --platform android-aab --artifact "$aab_dest"
    write_sha256 "$aab_dest"
    checked=$((checked + 1))
  fi

  if [[ "$checked" -eq 0 ]]; then
    echo "[FAIL] No Android APK/AAB outputs found under ${CLIENT_DIR}/build/app/outputs" >&2
    exit 1
  fi
}

build_ios() {
  local nse_dir="${CLIENT_DIR}/ios/NotificationServiceExtension"
  if grep -RniE 'sqlite|wal' "$nse_dir" >/dev/null 2>&1; then
    echo "[FAIL] Forbidden SQLite/WAL reference detected in ${nse_dir}" >&2
    exit 1
  fi

  local codesign_enabled="${IOS_CODESIGN_ENABLED:-false}"

  if [[ "$SKIP_BUILD" != "true" ]]; then
    bash "${ROOT_DIR}/scripts/packaging/prepare-apple-scaffold.sh" --platform ios

    export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-15.0}"
    export CMAKE_OSX_DEPLOYMENT_TARGET="${CMAKE_OSX_DEPLOYMENT_TARGET:-15.0}"
    if command -v xcrun >/dev/null 2>&1; then
      export SDKROOT="$(xcrun --sdk iphoneos --show-sdk-path)"
    fi

    echo "==> [iOS] Building core-sdk (aarch64-apple-ios, iOS >= ${IPHONEOS_DEPLOYMENT_TARGET})..."
    (
      cd "$ROOT_DIR"
      cargo build -p core-sdk --release --target aarch64-apple-ios
    )

    if [[ "$codesign_enabled" == "true" ]]; then
      echo "==> [iOS] Building signed .ipa (obfuscated + tree-shake-icons)..."
      (
        cd "$CLIENT_DIR"
        flutter pub get
        flutter build ipa --release \
          --obfuscate \
          --split-debug-info="${SYMBOLS_DIR}/ios" \
          --tree-shake-icons \
          --export-options-plist=ios/ExportOptions.plist \
          --dart-define="CHAT_SERVER_URL=${SERVER_URL}" \
          --dart-define="CHAT_WS_URL=${WS_URL}" \
          --dart-define="CHAT_APP_VERSION=${VERSION}"
      )
    else
      echo "==> [iOS] Building unsigned/ad-hoc .ipa for \$0 sideload testing..."
      (
        cd "$CLIENT_DIR"
        flutter pub get
        flutter build ios --release --no-codesign \
          --obfuscate \
          --split-debug-info="${SYMBOLS_DIR}/ios" \
          --tree-shake-icons \
          --dart-define="CHAT_SERVER_URL=${SERVER_URL}" \
          --dart-define="CHAT_WS_URL=${WS_URL}" \
          --dart-define="CHAT_APP_VERSION=${VERSION}"
      )
    fi
  fi

  if [[ "$codesign_enabled" == "true" ]]; then
    local ipa_path
    ipa_path="$(find "${CLIENT_DIR}/build/ios/ipa" -maxdepth 1 -name '*.ipa' | head -n 1 || true)"
    if [[ -z "$ipa_path" || ! -f "$ipa_path" ]]; then
      echo "[FAIL] Built iOS .ipa not found under ${CLIENT_DIR}/build/ios/ipa" >&2
      exit 1
    fi
    local dest="${OUTPUT_DIR}/ios/ChatVideoCall-${VERSION}-ios.ipa"
    cp -f "$ipa_path" "$dest"
    bash "$VERIFY_SCRIPT" --platform ios --artifact "$dest"
    write_sha256 "$dest"
  else
    local app_path
    app_path="$(find "${CLIENT_DIR}/build/ios/iphoneos" -maxdepth 1 -name '*.app' | head -n 1 || true)"
    if [[ -z "$app_path" || ! -d "$app_path" ]]; then
      echo "[FAIL] Built iOS .app bundle not found under ${CLIENT_DIR}/build/ios/iphoneos" >&2
      exit 1
    fi
    if [[ -f "${app_path}/Runner" ]]; then
      strip -x "${app_path}/Runner" || true
    fi
    codesign --force --deep --sign - "$app_path" || true

    local stage_ipa_dir
    stage_ipa_dir="$(mktemp -d)"
    mkdir -p "${stage_ipa_dir}/Payload"
    cp -R "$app_path" "${stage_ipa_dir}/Payload/"
    local dest="${OUTPUT_DIR}/ios/ChatVideoCall-${VERSION}-ios-unsigned.ipa"
    rm -f "$dest"
    (
      cd "$stage_ipa_dir"
      zip -qry "$dest" Payload
    )
    rm -rf "$stage_ipa_dir"
    bash "$VERIFY_SCRIPT" --platform ios --artifact "$dest"
    write_sha256 "$dest"
  fi
}

case "$TARGET" in
  android) build_android ;;
  ios)     build_ios ;;
  all)     build_android; build_ios ;;
  *)       echo "Unsupported --target: ${TARGET}" >&2; exit 2 ;;
esac

echo "[PASS] Mobile packaging verification complete for target=${TARGET}."
