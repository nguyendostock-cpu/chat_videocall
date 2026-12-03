#!/usr/bin/env bash
set -euo pipefail

# Enforces Phase 4 5-OS package size budgets (US-030, US-031, ADR-010) and Linux
# AppImage host-ABI exclusion policy (no libpipewire/libspa/libdbus/xdg-desktop-portal).

BUDGET_DESKTOP_BYTES=47185920   # 45 MiB (Windows .msi/.exe, macOS .dmg, Linux .deb)
BUDGET_APPIMAGE_BYTES=78643200  # 75 MiB (Linux AppImage)
BUDGET_MOBILE_BYTES=36700160    # 35 MiB (Android per-ABI .apk, iOS .ipa)
BUDGET_ANDROID_AAB_BYTES=68157440 # 65 MiB (multi-ABI Android App Bundle: arm64-v8a + armeabi-v7a)

PLATFORM="all"
ARTIFACT=""
DIST_DIR="dist/packages"
APPDIR=""

usage() {
  cat <<'EOF'
Usage: verify-package-budgets.sh [OPTIONS]
  --platform <windows|macos|linux-deb|linux-appimage|android|android-aab|ios|all>
  --artifact <path>     Single package file to validate
  --dist-dir <dir>      Directory scanned when --platform all (default: dist/packages)
  --appdir <dir>        Optional Linux AppDir to scan for forbidden host ABI libs
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --platform) PLATFORM="${2:?}"; shift 2 ;;
    --artifact) ARTIFACT="${2:?}"; shift 2 ;;
    --dist-dir) DIST_DIR="${2:?}"; shift 2 ;;
    --appdir)   APPDIR="${2:?}"; shift 2 ;;
    -h|--help)  usage; exit 0 ;;
    *)          echo "Unknown option: $1" >&2; usage; exit 2 ;;
  esac
done

file_size_bytes() {
  local path="$1"
  if stat -c '%s' "$path" >/dev/null 2>&1; then
    stat -c '%s' "$path"
  else
    stat -f '%z' "$path"
  fi
}

check_budget() {
  local label="$1"
  local path="$2"
  local limit_bytes="$3"
  local limit_mb="$4"

  if [[ ! -f "$path" ]]; then
    echo "[FAIL] Missing package artifact for ${label}: ${path}" >&2
    return 1
  fi

  local size_bytes
  size_bytes="$(file_size_bytes "$path")"
  local size_mb
  size_mb="$(awk -v b="$size_bytes" 'BEGIN { printf "%.2f", b / 1048576.0 }')"

  if [[ "$size_bytes" -gt "$limit_bytes" ]]; then
    echo "[FAIL] ${label}: ${path} is ${size_mb} MiB (${size_bytes} B) > ${limit_mb} MiB (${limit_bytes} B)" >&2
    return 1
  fi
  echo "[PASS] ${label}: ${path} = ${size_mb} MiB (${size_bytes} B) <= ${limit_mb} MiB"
  return 0
}

check_appimage_abi_isolation() {
  local scan_dir="$1"
  if [[ ! -d "$scan_dir" ]]; then
    echo "[FAIL] AppDir not found for ABI scan: ${scan_dir}" >&2
    return 1
  fi

  local forbidden_hits
  forbidden_hits="$(
    find "$scan_dir" \( -type f -o -type l \) \
      \( -iname '*libpipewire*' -o -iname '*libspa*' -o -iname '*libdbus*' -o -iname '*xdg-desktop-portal*' \) \
      -print || true
  )"
  if [[ -n "$forbidden_hits" ]]; then
    echo "[FAIL] Forbidden host ABI libraries bundled in AppDir:" >&2
    printf '%s\n' "$forbidden_hits" >&2
    return 1
  fi
  echo "[PASS] AppImage ABI isolation: 0 libpipewire/libspa/libdbus/xdg-desktop-portal libs in ${scan_dir}"
  return 0
}

if [[ -n "$APPDIR" ]]; then
  check_appimage_abi_isolation "$APPDIR"
fi

if [[ -n "$ARTIFACT" ]]; then
  case "$PLATFORM" in
    windows)        check_budget "Windows" "$ARTIFACT" "$BUDGET_DESKTOP_BYTES" "45" ;;
    macos)          check_budget "macOS" "$ARTIFACT" "$BUDGET_DESKTOP_BYTES" "45" ;;
    linux-deb)      check_budget "Linux .deb" "$ARTIFACT" "$BUDGET_DESKTOP_BYTES" "45" ;;
    linux-appimage) check_budget "Linux AppImage" "$ARTIFACT" "$BUDGET_APPIMAGE_BYTES" "75" ;;
    android)
      if [[ "$ARTIFACT" == *universal*.apk ]]; then
        echo "[FAIL] Universal APK forbidden (must use --split-per-abi): ${ARTIFACT}" >&2
        exit 1
      elif [[ "$ARTIFACT" == *.aab ]]; then
        check_budget "Android multi-ABI AAB" "$ARTIFACT" "$BUDGET_ANDROID_AAB_BYTES" "65"
      else
        check_budget "Android per-ABI" "$ARTIFACT" "$BUDGET_MOBILE_BYTES" "35"
      fi
      ;;
    android-aab)    check_budget "Android multi-ABI AAB" "$ARTIFACT" "$BUDGET_ANDROID_AAB_BYTES" "65" ;;
    ios)            check_budget "iOS .ipa" "$ARTIFACT" "$BUDGET_MOBILE_BYTES" "35" ;;
    *)
      echo "Specify concrete --platform with --artifact (got: ${PLATFORM})" >&2
      exit 2
      ;;
  esac
  exit 0
fi

if [[ ! -d "$DIST_DIR" ]]; then
  echo "[FAIL] Dist directory does not exist: ${DIST_DIR}" >&2
  exit 1
fi

FOUND=0
FAILED=0

while IFS= read -r -d '' file; do
  FOUND=$((FOUND + 1))
  case "$file" in
    *.msi|*.exe)
      check_budget "Windows" "$file" "$BUDGET_DESKTOP_BYTES" "45" || FAILED=1 ;;
    *.dmg)
      check_budget "macOS" "$file" "$BUDGET_DESKTOP_BYTES" "45" || FAILED=1 ;;
    *.deb)
      check_budget "Linux .deb" "$file" "$BUDGET_DESKTOP_BYTES" "45" || FAILED=1 ;;
    *.AppImage)
      check_budget "Linux AppImage" "$file" "$BUDGET_APPIMAGE_BYTES" "75" || FAILED=1 ;;
    *universal*.apk)
      echo "[FAIL] Universal APK forbidden (must use --split-per-abi): ${file}" >&2
      FAILED=1 ;;
    *.apk)
      check_budget "Android per-ABI" "$file" "$BUDGET_MOBILE_BYTES" "35" || FAILED=1 ;;
    *.aab)
      check_budget "Android multi-ABI AAB" "$file" "$BUDGET_ANDROID_AAB_BYTES" "65" || FAILED=1 ;;
    *.ipa)
      check_budget "iOS .ipa" "$file" "$BUDGET_MOBILE_BYTES" "35" || FAILED=1 ;;
  esac
done < <(find "$DIST_DIR" -maxdepth 3 -type f \( -name '*.msi' -o -name '*.exe' -o -name '*.dmg' -o -name '*.deb' -o -name '*.AppImage' -o -name '*.apk' -o -name '*.aab' -o -name '*.ipa' \) -print0)

if [[ "$FOUND" -eq 0 ]]; then
  echo "[FAIL] No package artifacts found under ${DIST_DIR}" >&2
  exit 1
fi

if [[ "$FAILED" -ne 0 ]]; then
  exit 1
fi

echo "[PASS] Verified ${FOUND} package artifact(s) within 5-OS size budgets."
