#!/usr/bin/env bash
set -euo pipefail

# Bootstraps Xcode project scaffolds (Runner.xcodeproj, CocoaPods, storyboards/xibs)
# for macOS or iOS when absent from VCS, while preserving custom Swift sources,
# NotificationServiceExtension, entitlements, Info.plist usage descriptions, and
# ExportOptions.plist ($0-cert ad-hoc/unsigned CI mode by default).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLIENT_DIR="${ROOT_DIR}/client"
PLATFORM=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --platform) PLATFORM="${2:?}"; shift 2 ;;
    *)          echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

case "$PLATFORM" in
  macos|ios) ;;
  *) echo "Usage: $0 --platform <macos|ios>" >&2; exit 2 ;;
esac

PLAT_DIR="${CLIENT_DIR}/${PLATFORM}"
if [[ -d "${PLAT_DIR}/Runner.xcodeproj" ]]; then
  echo "==> [${PLATFORM}] Runner.xcodeproj already present; ensuring CocoaPods..."
  (
    cd "$CLIENT_DIR"
    flutter pub get
  )
  if [[ -f "${PLAT_DIR}/Podfile" ]]; then
    (
      cd "$PLAT_DIR"
      pod install
    )
  fi
  exit 0
fi

if [[ ! -d "$PLAT_DIR" ]]; then
  echo "[FAIL] Missing platform directory: ${PLAT_DIR}" >&2
  exit 1
fi

BACKUP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$BACKUP_DIR"
}
trap cleanup EXIT

echo "==> [${PLATFORM}] Backing up custom native files before flutter create..."
cp -R "${PLAT_DIR}" "${BACKUP_DIR}/${PLATFORM}"

echo "==> [${PLATFORM}] Generating Xcode scaffold via flutter create..."
(
  cd "$CLIENT_DIR"
  flutter create . \
    --platforms="$PLATFORM" \
    --org com.chatvideocall \
    --project-name chat_client >/dev/null
  flutter pub get
)

echo "==> [${PLATFORM}] Restoring custom Swift sources, entitlements, and ExportOptions.plist..."
mkdir -p "${PLAT_DIR}/Runner"
if [[ -d "${BACKUP_DIR}/${PLATFORM}/Runner" ]]; then
  find "${BACKUP_DIR}/${PLATFORM}/Runner" -maxdepth 1 -type f \
    \( -name '*.swift' -o -name '*.entitlements' \) \
    -exec cp -f {} "${PLAT_DIR}/Runner/" \;
fi

if [[ -f "${BACKUP_DIR}/${PLATFORM}/ExportOptions.plist" ]]; then
  cp -f "${BACKUP_DIR}/${PLATFORM}/ExportOptions.plist" "${PLAT_DIR}/ExportOptions.plist"
fi

if [[ "$PLATFORM" == "ios" && -d "${BACKUP_DIR}/ios/NotificationServiceExtension" ]]; then
  rm -rf "${PLAT_DIR}/NotificationServiceExtension"
  cp -R "${BACKUP_DIR}/ios/NotificationServiceExtension" "${PLAT_DIR}/NotificationServiceExtension"
fi

# Merge custom Info.plist keys without overwriting template launch/nib keys
SRC_PLIST="${BACKUP_DIR}/${PLATFORM}/Runner/Info.plist"
DST_PLIST="${PLAT_DIR}/Runner/Info.plist"
if [[ -f "$SRC_PLIST" && -f "$DST_PLIST" && -x /usr/libexec/PlistBuddy ]]; then
  merge_plist_string() {
    local key="$1"
    local val
    if val="$(/usr/libexec/PlistBuddy -c "Print :${key}" "$SRC_PLIST" 2>/dev/null)"; then
      /usr/libexec/PlistBuddy -c "Delete :${key}" "$DST_PLIST" >/dev/null 2>&1 || true
      /usr/libexec/PlistBuddy -c "Add :${key} string ${val}" "$DST_PLIST"
    fi
  }

  for str_key in \
    CFBundleDisplayName \
    NSMicrophoneUsageDescription \
    NSCameraUsageDescription \
    NSLocalNetworkUsageDescription \
    LSApplicationCategoryType; do
    merge_plist_string "$str_key"
  done

  if [[ "$PLATFORM" == "ios" ]]; then
    if /usr/libexec/PlistBuddy -c "Print :UIBackgroundModes" "$SRC_PLIST" >/dev/null 2>&1; then
      /usr/libexec/PlistBuddy -c "Delete :UIBackgroundModes" "$DST_PLIST" >/dev/null 2>&1 || true
      /usr/libexec/PlistBuddy -c "Add :UIBackgroundModes array" "$DST_PLIST"
      idx=0
      while mode="$(/usr/libexec/PlistBuddy -c "Print :UIBackgroundModes:${idx}" "$SRC_PLIST" 2>/dev/null)"; do
        /usr/libexec/PlistBuddy -c "Add :UIBackgroundModes:${idx} string ${mode}" "$DST_PLIST"
        idx=$((idx + 1))
      done
    fi
    # Custom AppDelegate.swift uses classic FlutterAppDelegate lifecycle directly.
    if ! grep -q "FlutterImplicitEngineDelegate" "${PLAT_DIR}/Runner/AppDelegate.swift" 2>/dev/null; then
      /usr/libexec/PlistBuddy -c "Delete :UIApplicationSceneManifest" "$DST_PLIST" >/dev/null 2>&1 || true
      rm -f "${PLAT_DIR}/Runner/SceneDelegate.swift"
    fi
  fi
fi

# Refresh Generated.xcconfig/Flutter-Generated.xcconfig and Podfile after Pub get
(
  cd "$CLIENT_DIR"
  flutter pub get
)

if [[ -f "${PLAT_DIR}/Podfile" ]]; then
  if [[ "$PLATFORM" == "macos" ]]; then
    sed -i '' -E "s/^#?[[:space:]]*platform :osx,.*/platform :osx, '13.0'/" "${PLAT_DIR}/Podfile"
  else
    sed -i '' -E "s/^#?[[:space:]]*platform :ios,.*/platform :ios, '15.0'/" "${PLAT_DIR}/Podfile"
  fi
fi

# Patch Xcode project targets, Swift source files, deployment target, and linker flags
ruby - "$PLAT_DIR" "$PLATFORM" <<'RUBY'
require 'xcodeproj'

plat_dir, platform = ARGV
proj_path = File.join(plat_dir, 'Runner.xcodeproj')
project = Xcodeproj::Project.open(proj_path)

runner_target = project.targets.find { |t| t.name == 'Runner' }
raise 'Runner target not found in Runner.xcodeproj' unless runner_target

runner_group = project.main_group.children.find { |g| g.display_name == 'Runner' } || project.main_group

# Prune compile sources whose file was removed (e.g. template SceneDelegate.swift on iOS)
runner_target.source_build_phase.files.to_a.each do |bf|
  ref = bf.file_ref
  next unless ref
  base = File.basename(ref.path.to_s)
  next unless base.end_with?('.swift')
  candidate = File.join(plat_dir, 'Runner', base)
  real = begin
    ref.real_path.to_s
  rescue StandardError
    ''
  end
  next if File.exist?(candidate) || (!real.empty? && File.exist?(real))
  runner_target.source_build_phase.remove_build_file(bf)
  ref.remove_from_project
end

runner_group.files.to_a.each do |ref|
  base = File.basename(ref.path.to_s)
  if base == 'SceneDelegate.swift' && !File.exist?(File.join(plat_dir, 'Runner', base))
    ref.remove_from_project
  end
end

# Ensure all custom Runner/*.swift files are registered in compile sources
existing_basenames = runner_target.source_build_phase.files.filter_map do |bf|
  bf.file_ref&.path&.then { |p| File.basename(p) }
end

Dir.glob(File.join(plat_dir, 'Runner', '*.swift')).sort.each do |swift_abs|
  base = File.basename(swift_abs)
  next if existing_basenames.include?(base)
  file_ref = runner_group.files.find { |f| File.basename(f.path.to_s) == base } || runner_group.new_file(base)
  runner_target.source_build_phase.add_file_reference(file_ref, true)
end

runner_target.build_configurations.each do |cfg|
  bs = cfg.build_settings
  bs['PRODUCT_BUNDLE_IDENTIFIER'] = 'com.chatvideocall.client'
  bs['SWIFT_VERSION'] = '5.0'

  if platform == 'macos'
    bs['MACOSX_DEPLOYMENT_TARGET'] = '13.0'
    ldflags = Array(bs['OTHER_LDFLAGS']).map(&:to_s).reject(&:empty?)
    ldflags.unshift('$(inherited)') unless ldflags.include?('$(inherited)')
    ldflags << '-Wl,-rpath,@executable_path/../Frameworks' unless ldflags.include?('-Wl,-rpath,@executable_path/../Frameworks')
    bs['OTHER_LDFLAGS'] = ldflags

    if ENV.fetch('MACOS_CODESIGN_IDENTITY', '').strip.empty?
      bs['CODE_SIGN_STYLE'] = 'Manual'
      bs['CODE_SIGN_IDENTITY'] = '-'
      bs['DEVELOPMENT_TEAM'] = ''
      bs['CODE_SIGN_ENTITLEMENTS'] = ''
    else
      bs['CODE_SIGN_ENTITLEMENTS'] = 'Runner/Release.entitlements' if cfg.name == 'Release'
    end
  else
    bs['IPHONEOS_DEPLOYMENT_TARGET'] = '15.0'
    bs['SWIFT_OBJC_BRIDGING_HEADER'] ||= 'Runner/Runner-Bridging-Header.h'

    ldflags = Array(bs['OTHER_LDFLAGS']).map(&:to_s).reject(&:empty?)
    ldflags.unshift('$(inherited)') unless ldflags.include?('$(inherited)')
    required_flags = [
      '-force_load',
      '$(SRCROOT)/../../target/aarch64-apple-ios/release/libcore_sdk.a',
      '-lc++',
      '-framework', 'CallKit',
      '-framework', 'PushKit',
      '-framework', 'AVFoundation',
      '-framework', 'AudioToolbox',
      '-framework', 'CoreMedia',
      '-framework', 'CoreVideo',
      '-framework', 'ReplayKit',
      '-framework', 'Security',
      '-framework', 'UniformTypeIdentifiers',
      '-framework', 'UserNotifications',
      '-framework', 'PhotosUI',
      '-framework', 'ImageIO',
      '-framework', 'CoreFoundation',
      '-framework', 'SystemConfiguration'
    ]
    required_flags.each_with_index do |flag, idx|
      if flag == '-force_load' || flag == '-framework'
        next_val = required_flags[idx + 1]
        unless ldflags.each_cons(2).any? { |a, b| a == flag && b == next_val }
          ldflags << flag << next_val
        end
      elsif flag == '-lc++'
        ldflags << flag unless ldflags.include?(flag)
      end
    end
    bs['OTHER_LDFLAGS'] = ldflags

    if ENV.fetch('IOS_CODESIGN_ENABLED', 'false') != 'true'
      bs['CODE_SIGN_STYLE'] = 'Manual'
      bs['CODE_SIGN_IDENTITY'] = ''
      bs['CODE_SIGNING_ALLOWED'] = 'NO'
      bs['CODE_SIGNING_REQUIRED'] = 'NO'
      bs['DEVELOPMENT_TEAM'] = ''
      bs['CODE_SIGN_ENTITLEMENTS'] = ''
    end
  end
end

project.build_configurations.each do |cfg|
  if platform == 'macos'
    cfg.build_settings['MACOSX_DEPLOYMENT_TARGET'] = '13.0'
  else
    cfg.build_settings['IPHONEOS_DEPLOYMENT_TARGET'] = '15.0'
  end
end

project.save
RUBY

if [[ -f "${PLAT_DIR}/Podfile" ]]; then
  echo "==> [${PLATFORM}] Running pod install..."
  (
    cd "$PLAT_DIR"
    pod install --repo-update || (sleep 10 && pod install)
  )
fi

echo "[PASS] ${PLATFORM} Xcode scaffold ready."
