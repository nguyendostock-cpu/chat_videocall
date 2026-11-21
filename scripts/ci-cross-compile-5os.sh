#!/usr/bin/env bash
set -euo pipefail

# Cross-compile gate for core-sdk across all 5 target OSes (coding-standards.md §8.2, G1-D4).
# Usage:
#   bash scripts/ci-cross-compile-5os.sh                        # checks all 5 targets
#   bash scripts/ci-cross-compile-5os.sh x86_64-unknown-linux-gnu aarch64-linux-android

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ "$#" -gt 0 ]]; then
  TARGETS=("$@")
else
  TARGETS=(
    "x86_64-pc-windows-msvc"
    "x86_64-unknown-linux-gnu"
    "aarch64-apple-darwin"
    "aarch64-linux-android"
    "aarch64-apple-ios"
  )
fi

for target in "${TARGETS[@]}"; do
  echo "==> [5-OS Gate] Checking core-sdk for target: ${target}"
  rustup target add "$target" >/dev/null 2>&1 || true
  cargo check -p core-sdk --target "$target"
done

echo "5-OS cross-compile check PASSED for targets: ${TARGETS[*]}"
