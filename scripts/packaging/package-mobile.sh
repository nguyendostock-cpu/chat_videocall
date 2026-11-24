#!/usr/bin/env bash
set -euo pipefail

# Packages Mobile release builds (US-031, ADR-010):
#   - Android: split-per-abi (.apk <= 35 MB/ABI + .aab <= 35 MB), obfuscated + tree-shaken icons
#   - iOS: .ipa (<= 35 MB), obfuscated + tree-shaken icons, verifies 0 SQLite/WAL in NSE

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLIENT_DIR="${ROOT_DIR}/client"
TARGET="all"
OUTPUT_DIR="${OUTPUT_DIR:-${ROOT_DIR}/dist/packages/mobile}"
SYMBOLS_DIR="${SYMBOLS_DIR:-${ROOT_DIR}/dist/symbols/mobile}"
SKIP_BUILD="${SKIP_BUILD:-false}"
VERIFY_SCRIPT="${ROOT_DIR}/scripts/packaging/verify-package-budgets.sh"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)     TARGET="${2:?}"; shift 2 ;;
    --output-dir) OUTPUT_DIR="${2:?}"; shift 2 ;;
    --skip-build) SKIP_BUILD="true"; shift ;;
    *)            echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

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
      flutter build apk --release \
        --split-per-abi \
        --obfuscate \
        --split-debug-info="${SYMBOLS_DIR}/android" \
        --tree-shake-icons
      flutter build appbundle --release \
        --obfuscate \
        --split-debug-info="${SYMBOLS_DIR}/android" \
        --tree-shake-icons
    )
  fi

  local apk_dir="${CLIENT_DIR}/build/app/outputs/flutter-apk"
  local aab_file="${CLIENT_DIR}/build/app/outputs/bundle/release/app-release.aab"
  local checked=0

  for abi in arm64-v8a armeabi-v7a; do
    local apk="${apk_dir}/app-${abi}-release.apk"
    if [[ -f "$apk" ]]; then
      cp -f "$apk" "${OUTPUT_DIR}/android/"
      bash "$VERIFY_SCRIPT" --platform android --artifact "${OUTPUT_DIR}/android/$(basename "$apk")"
      checked=$((checked + 1))
    fi
  done

  if [[ -f "$aab_file" ]]; then
    cp -f "$aab_file" "${OUTPUT_DIR}/android/"
    bash "$VERIFY_SCRIPT" --platform android --artifact "${OUTPUT_DIR}/android/app-release.aab"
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

  if [[ "$SKIP_BUILD" != "true" ]]; then
    echo "==> [iOS] Building core-sdk (aarch64-apple-ios)..."
    (
      cd "$ROOT_DIR"
      cargo build -p core-sdk --release --target aarch64-apple-ios
    )
    if [[ -f "${ROOT_DIR}/target/aarch64-apple-ios/release/libcore_sdk.a" ]]; then
      strip -x "${ROOT_DIR}/target/aarch64-apple-ios/release/libcore_sdk.a" || true
    fi

    echo "==> [iOS] Building .ipa (obfuscated + tree-shake-icons)..."
    (
      cd "$CLIENT_DIR"
      flutter pub get
      flutter build ipa --release \
        --obfuscate \
        --split-debug-info="${SYMBOLS_DIR}/ios" \
        --tree-shake-icons \
        --export-options-plist=ios/ExportOptions.plist
    )
  fi

  local ipa_path
  ipa_path="$(find "${CLIENT_DIR}/build/ios/ipa" -maxdepth 1 -name '*.ipa' | head -n 1 || true)"
  if [[ -z "$ipa_path" || ! -f "$ipa_path" ]]; then
    echo "[FAIL] Built iOS .ipa not found under ${CLIENT_DIR}/build/ios/ipa" >&2
    exit 1
  fi
  cp -f "$ipa_path" "${OUTPUT_DIR}/ios/"
  bash "$VERIFY_SCRIPT" --platform ios --artifact "${OUTPUT_DIR}/ios/$(basename "$ipa_path")"
}

case "$TARGET" in
  android) build_android ;;
  ios)     build_ios ;;
  all)     build_android; build_ios ;;
  *)       echo "Unsupported --target: ${TARGET}" >&2; exit 2 ;;
esac

echo "[PASS] Mobile packaging verification complete for target=${TARGET}."
