#!/usr/bin/env bash
set -euo pipefail

# CI Dependency & Architectural Boundary Policy Guard
# Enforces docs/03-system-design/tech-stack-decision.md §4.1 & coding-standards.md §3.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FAILED=0

fail() {
  echo "[POLICY VIOLATION] $1" >&2
  FAILED=1
}

echo "==> Checking Rust Cargo.toml & Cargo.lock for forbidden crates..."
FORBIDDEN_RUST_CRATES=(
  "r2d2"
  "r2d2_sqlite"
  "aws-sdk-s3"
  "aws-config"
  "openssl"
  "openssl-sys"
  "native-tls"
  "diesel"
  "sea-orm"
  "actix-web"
  "async-std"
  "smol"
  "surf"
  "ureq"
  "isahc"
)

mapfile -t CARGO_TOMLS < <(find "$ROOT_DIR" -maxdepth 3 -name "Cargo.toml" -not -path "*/target/*")

for crate in "${FORBIDDEN_RUST_CRATES[@]}"; do
  for toml in "${CARGO_TOMLS[@]}"; do
    if grep -Eq "^[[:space:]]*${crate}[[:space:]]*=" "$toml"; then
      fail "Forbidden Rust crate '${crate}' found in ${toml#$ROOT_DIR/}"
    fi
  done
  if [[ -f "$ROOT_DIR/Cargo.lock" ]]; then
    if grep -Eq "^name = \"${crate}\"$" "$ROOT_DIR/Cargo.lock"; then
      fail "Forbidden Rust crate '${crate}' resolved in Cargo.lock"
    fi
  fi
done

echo "==> Checking Rust sources for unbounded_channel and unauthorized unsafe_code..."
while IFS= read -r -d '' rs_file; do
  rel="${rs_file#$ROOT_DIR/}"
  if grep -Eq "unbounded_channel[[:space:]]*\(" "$rs_file"; then
    fail "Forbidden unbounded_channel() usage found in ${rel}"
  fi
  if [[ "$rel" != "core-sdk/src/storage/fts_vi.rs" ]]; then
    if grep -Eq "#!?\[allow\([^]]*unsafe_code" "$rs_file"; then
      fail "Unauthorized #[allow(unsafe_code)] outside core-sdk/src/storage/fts_vi.rs in ${rel}"
    fi
  fi
done < <(find "$ROOT_DIR/server" "$ROOT_DIR/core-sdk" "$ROOT_DIR/proto" -type f -name "*.rs" -print0 2>/dev/null)

echo "==> Checking Flutter pubspec.yaml & client/lib/ for forbidden Dart packages..."
FORBIDDEN_DART_PACKAGES=(
  "sqflite"
  "drift"
  "hive"
  "isar"
  "objectbox"
  "dio"
  "http"
  "web_socket_channel"
  "get"
  "flutter_bloc"
  "bloc"
  "provider"
  "mobx"
  "signals"
  "freezed"
  "json_serializable"
  "injectable"
)

PUBSPEC="$ROOT_DIR/client/pubspec.yaml"
if [[ -f "$PUBSPEC" ]]; then
  for pkg in "${FORBIDDEN_DART_PACKAGES[@]}"; do
    if grep -Eq "^[[:space:]]+${pkg}[[:space:]]*:" "$PUBSPEC"; then
      fail "Forbidden Dart package '${pkg}' declared in client/pubspec.yaml"
    fi
  done
else
  fail "Missing client/pubspec.yaml"
fi

if [[ -d "$ROOT_DIR/client/lib" ]]; then
  while IFS= read -r -d '' dart_file; do
    rel="${dart_file#$ROOT_DIR/}"
    for pkg in "${FORBIDDEN_DART_PACKAGES[@]}"; do
      if grep -Eq "import[[:space:]]+['\"]package:${pkg}/" "$dart_file"; then
        fail "Forbidden Dart import 'package:${pkg}/' found in ${rel}"
      fi
    done
  done < <(find "$ROOT_DIR/client/lib" -type f -name "*.dart" -print0)
fi

if [[ "$FAILED" -ne 0 ]]; then
  echo "Dependency policy check FAILED." >&2
  exit 1
fi

echo "Dependency policy check PASSED (0 violations)."
