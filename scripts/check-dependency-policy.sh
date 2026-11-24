#!/usr/bin/env bash
set -euo pipefail

# CI Dependency, Sizing & Architectural Boundary Policy Guard
# Enforces docs/03-system-design/tech-stack-decision.md §4.1 & coding-standards.md §1–§3.

CHECK_ARCHITECTURE=1
for arg in "$@"; do
  case "$arg" in
    --skip-arch)
      CHECK_ARCHITECTURE=0
      ;;
    *)
      echo "Usage: $0 [--skip-arch]" >&2
      exit 2
      ;;
  esac
done

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FAILED=0

fail() {
  echo "[POLICY VIOLATION] $1" >&2
  FAILED=1
}

is_excluded_production_file() {
  local rel="$1"
  [[ "$rel" =~ ^proto/src/generated/ ]] && return 0
  [[ "$rel" =~ ^core-sdk/src/frb_generated(\..+)?\.rs$ ]] && return 0
  [[ "$rel" =~ ^client/lib/src/rust/ ]] && return 0
  [[ "$rel" =~ ^client/test/ ]] && return 0
  [[ "$rel" =~ (^|/)target/ ]] && return 0
  [[ "$rel" =~ (^|/)tests/ ]] && return 0
  [[ "$rel" =~ (^|/)tests\.rs$ ]] && return 0
  [[ "$rel" =~ _tests\.rs$ ]] && return 0
  [[ "$rel" =~ _test\.dart$ ]] && return 0
  return 1
}

has_inline_rust_test_module() {
  local file="$1"
  awk '
    {
      line = $0
      sub(/^[[:space:]]+/, "", line)
      sub(/[[:space:]]+$/, "", line)

      if (line ~ /^#\[cfg\([[:space:]]*test[[:space:]]*\)\]([[:space:]]*|.*[^A-Za-z0-9_])mod[[:space:]]+[A-Za-z0-9_]+[[:space:]]*\{/) {
        found = 1
        exit 0
      }

      if (pending_brace) {
        if (line == "" || line ~ /^\/\//) {
          next
        }
        if (line ~ /^\{/) {
          found = 1
          exit 0
        }
        pending_brace = 0
      }

      if (line ~ /^#\[cfg\([[:space:]]*test[[:space:]]*\)\]/) {
        pending_cfg = 1
        next
      }

      if (pending_cfg) {
        if (line == "" || line ~ /^\/\// || line ~ /^#\[/) {
          next
        }
        if (line ~ /^(pub(\([^)]*\))?[[:space:]]+)?mod[[:space:]]+[A-Za-z0-9_]+[[:space:]]*\{/) {
          found = 1
          exit 0
        }
        if (line ~ /^(pub(\([^)]*\))?[[:space:]]+)?mod[[:space:]]+[A-Za-z0-9_]+$/) {
          pending_cfg = 0
          pending_brace = 1
          next
        }
        pending_cfg = 0
      }
    }
    END {
      exit (found ? 0 : 1)
    }
  ' "$file"
}

find_cross_module_internal_imports() {
  local file="$1"
  local current_mod="$2"
  awk -v mod_a="$current_mod" '
    function check_stmt(stmt,    rest, mod_b, after) {
      rest = stmt
      while (match(rest, /crate::modules::[A-Za-z0-9_]+::/)) {
        mod_b = substr(rest, RSTART + 16, RLENGTH - 18)
        after = substr(rest, RSTART + RLENGTH)
        if (mod_b != mod_a) {
          if (after ~ /^(repo|handlers)($|[^A-Za-z0-9_])/ ||
              after ~ /^\{([^}]*[^A-Za-z0-9_])?(repo|handlers)($|[^A-Za-z0-9_])/) {
            print mod_b
          }
        }
        rest = after
      }
    }
    {
      line = $0
      sub(/\/\/.*$/, "", line)
      if (in_group) {
        buf = buf " " line
        if (index(line, "}") > 0 || index(line, ";") > 0) {
          check_stmt(buf)
          buf = ""
          in_group = 0
        }
        next
      }
      if (line ~ /crate::modules::[A-Za-z0-9_]+::/) {
        if (index(line, "{") > 0 && index(line, "}") == 0) {
          buf = line
          in_group = 1
        } else {
          check_stmt(line)
        }
      }
    }
    END {
      if (in_group && buf != "") {
        check_stmt(buf)
      }
    }
  ' "$file"
}

normalize_rel_path() {
  local base_dir="$1"
  local rel_target="$2"
  local combined
  if [[ -n "$base_dir" && "$base_dir" != "." ]]; then
    combined="${base_dir}/${rel_target}"
  else
    combined="$rel_target"
  fi

  local -a raw_parts=()
  local -a stack=()
  local seg
  IFS='/' read -r -a raw_parts <<< "$combined"
  for seg in "${raw_parts[@]}"; do
    if [[ -z "$seg" || "$seg" == "." ]]; then
      continue
    elif [[ "$seg" == ".." ]]; then
      if [[ ${#stack[@]} -gt 0 ]]; then
        unset 'stack[${#stack[@]}-1]'
      fi
    else
      stack+=("$seg")
    fi
  done

  local IFS='/'
  echo "${stack[*]:-}"
}

fsd_layer_rank() {
  case "$1" in
    shared)   echo 1 ;;
    entities) echo 2 ;;
    features) echo 3 ;;
    widgets)  echo 4 ;;
    pages)    echo 5 ;;
    app)      echo 6 ;;
    *)        echo 0 ;;
  esac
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

mapfile -t CARGO_TOMLS < <(
  find "$ROOT_DIR" -maxdepth 3 \
    \( -type d \( -name target -o -name .git -o -name .dart_tool -o -name build -o -name node_modules \) -prune \) \
    -o \( -type f -name "Cargo.toml" -print \)
)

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

for toml in "${CARGO_TOMLS[@]}"; do
  if grep -Eq "bundled-sqlcipher-vendored-openssl" "$toml"; then
    fail "Forbidden OpenSSL SQLCipher feature 'bundled-sqlcipher-vendored-openssl' found in ${toml#$ROOT_DIR/} (ADR-010)"
  fi
done

echo "==> Checking Rust sources for unbounded_channel and unauthorized unsafe_code..."
RUST_SEARCH_DIRS=()
for d in server core-sdk proto; do
  if [[ -d "$ROOT_DIR/$d" ]]; then
    RUST_SEARCH_DIRS+=("$ROOT_DIR/$d")
  fi
done

ALL_RUST_FILES=()
if [[ ${#RUST_SEARCH_DIRS[@]} -gt 0 ]]; then
  while IFS= read -r -d '' rs_file; do
    ALL_RUST_FILES+=("$rs_file")
    rel="${rs_file#$ROOT_DIR/}"
    if grep -Eq "unbounded_channel[[:space:]]*\(" "$rs_file"; then
      fail "Forbidden unbounded_channel() usage found in ${rel}"
    fi
    if [[ "$rel" =~ ^core-sdk/src/frb_generated(\..+)?\.rs$ || "$rel" == "core-sdk/src/storage/fts_vi.rs" || "$rel" == "core-sdk/src/storage/encrypted_vfs.rs" ]]; then
      continue
    fi
    if [[ "$rel" == "core-sdk/src/lib.rs" ]]; then
      if ! awk '
        { content = content "\n" $0 }
        END {
          allow_count = 0
          rest = content
          while (match(rest, /#!?\[allow\([^]]*unsafe_code/)) {
            allow_count++
            rest = substr(rest, RSTART + RLENGTH)
          }
          wrapped_count = 0
          rest = content
          while (match(rest, /#\[allow\([^]]*unsafe_code[^]]*\][[:space:]]*mod[[:space:]]+frb_generated[[:space:]]*;/)) {
            wrapped_count++
            rest = substr(rest, RSTART + RLENGTH)
          }
          has_unsafe = (content ~ /(^|[^A-Za-z0-9_])unsafe[[:space:]]*(\{|fn[[:space:]]|impl[[:space:]]|trait[[:space:]]|extern[[:space:]])/)
          if (allow_count > 1 || allow_count != wrapped_count || has_unsafe) {
            exit 1
          }
          exit 0
        }
      ' "$rs_file"; then
        fail "core-sdk/src/lib.rs may only contain a single #[allow(..., unsafe_code, ...)] wrapping mod frb_generated; and 0 unsafe blocks/items"
      fi
      continue
    fi
    if grep -Eq "#!?\[allow\([^]]*unsafe_code" "$rs_file"; then
      fail "Unauthorized #[allow(unsafe_code)] outside core-sdk/src/storage/{fts_vi,encrypted_vfs}.rs in ${rel}"
    fi
  done < <(
    find "${RUST_SEARCH_DIRS[@]}" \
      \( -type d \( -name target -o -name .git -o -name build \) -prune \) \
      -o \( -type f -name "*.rs" -print0 \)
  )
fi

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

CLIENT_LIB_DART_FILES=()
if [[ -d "$ROOT_DIR/client/lib" ]]; then
  while IFS= read -r -d '' dart_file; do
    CLIENT_LIB_DART_FILES+=("$dart_file")
    rel="${dart_file#$ROOT_DIR/}"
    for pkg in "${FORBIDDEN_DART_PACKAGES[@]}"; do
      if grep -Eq "import[[:space:]]+['\"]package:${pkg}/" "$dart_file"; then
        fail "Forbidden Dart import 'package:${pkg}/' found in ${rel}"
      fi
    done
  done < <(find "$ROOT_DIR/client/lib" -type f -name "*.dart" -print0)
fi

if [[ "$CHECK_ARCHITECTURE" -eq 0 ]]; then
  echo "==> Skipping architecture & sizing checks (--skip-arch)."
else
  echo "==> [Arch 1/5] Checking <= 400-line ceiling on production Rust & Dart files..."
  for rs_file in ${ALL_RUST_FILES[@]+"${ALL_RUST_FILES[@]}"}; do
    rel="${rs_file#$ROOT_DIR/}"
    if is_excluded_production_file "$rel"; then
      continue
    fi
    line_count="$(awk 'END { print NR + 0 }' "$rs_file")"
    if [[ "$line_count" -gt 400 ]]; then
      fail "Production file exceeds 400-line limit (${line_count} > 400): ${rel}"
    fi
  done
  for dart_file in ${CLIENT_LIB_DART_FILES[@]+"${CLIENT_LIB_DART_FILES[@]}"}; do
    rel="${dart_file#$ROOT_DIR/}"
    if is_excluded_production_file "$rel"; then
      continue
    fi
    line_count="$(awk 'END { print NR + 0 }' "$dart_file")"
    if [[ "$line_count" -gt 400 ]]; then
      fail "Production file exceeds 400-line limit (${line_count} > 400): ${rel}"
    fi
  done

  echo "==> [Arch 2/5] Checking Rust production files for inline #[cfg(test)] mod tests { ... }..."
  for rs_file in ${ALL_RUST_FILES[@]+"${ALL_RUST_FILES[@]}"}; do
    rel="${rs_file#$ROOT_DIR/}"
    if is_excluded_production_file "$rel"; then
      continue
    fi
    if has_inline_rust_test_module "$rs_file"; then
      fail "Inline #[cfg(test)] mod { ... } block forbidden in production file (split into tests.rs or *_tests.rs): ${rel}"
    fi
  done

  echo "==> [Arch 3/5] Checking Anti-Junk-Drawer filenames (utils/helpers/util/helper)..."
  CLIENT_TEST_DART_FILES=()
  if [[ -d "$ROOT_DIR/client/test" ]]; then
    while IFS= read -r -d '' test_dart; do
      CLIENT_TEST_DART_FILES+=("$test_dart")
    done < <(find "$ROOT_DIR/client/test" -type f -name "*.dart" -print0)
  fi
  for f in ${ALL_RUST_FILES[@]+"${ALL_RUST_FILES[@]}"} ${CLIENT_LIB_DART_FILES[@]+"${CLIENT_LIB_DART_FILES[@]}"} ${CLIENT_TEST_DART_FILES[@]+"${CLIENT_TEST_DART_FILES[@]}"}; do
    rel="${f#$ROOT_DIR/}"
    if [[ "$rel" =~ ^proto/src/generated/ || "$rel" =~ ^core-sdk/src/frb_generated(\..+)?\.rs$ || "$rel" =~ ^client/lib/src/rust/ ]]; then
      continue
    fi
    base="$(basename "$f")"
    base_lower="$(printf '%s' "$base" | tr '[:upper:]' '[:lower:]')"
    case "$base_lower" in
      utils.rs|helpers.rs|util.rs|helper.rs|utils.dart|helpers.dart|util.dart|helper.dart)
        fail "Forbidden junk-drawer filename '${base}' found at ${rel}"
        ;;
    esac
  done

  echo "==> [Arch 4/5] Checking Backend module encapsulation & SQL isolation (server/)..."
  if [[ -d "$ROOT_DIR/server/gateway/src/modules" ]]; then
    while IFS= read -r -d '' mf; do
      rel="${mf#$ROOT_DIR/}"
      if [[ "$rel" =~ ^server/gateway/src/modules/([^/]+)/ ]]; then
        mod_a="${BASH_REMATCH[1]}"
        while IFS= read -r mod_b; do
          [[ -z "$mod_b" ]] && continue
          fail "Cross-module internal import of 'crate::modules::${mod_b}::(repo|handlers)' inside '${rel}'; use crate::modules::${mod_b} public facade"
        done < <(find_cross_module_internal_imports "$mf" "$mod_a")
      fi
    done < <(find "$ROOT_DIR/server/gateway/src/modules" -type f -name "*.rs" -print0)
  fi

  if [[ -d "$ROOT_DIR/server" ]]; then
    while IFS= read -r -d '' sf; do
      rel="${sf#$ROOT_DIR/}"
      if [[ "$rel" =~ (^|/)(handlers|domain)(\.rs|/.*\.rs)$ ]]; then
        if awk '
          {
            line = $0
            sub(/\/\/.*$/, "", line)
            if (line ~ /(^|[^A-Za-z0-9_])sqlx::query/) {
              found = 1
              exit 0
            }
          }
          END { exit (found ? 0 : 1) }
        ' "$sf"; then
          fail "Forbidden sqlx::query usage outside repo.rs/repo/ in ${rel}"
        fi
      fi
    done < <(
      find "$ROOT_DIR/server" \
        \( -type d \( -name target -o -name .git -o -name build \) -prune \) \
        -o \( -type f -name "*.rs" -print0 \)
    )
  fi

  echo "==> [Arch 5/5] Checking Flutter FSD 6-layer unidirectional boundaries (client/lib/)..."
  for dart_file in ${CLIENT_LIB_DART_FILES[@]+"${CLIENT_LIB_DART_FILES[@]}"}; do
    rel="${dart_file#$ROOT_DIR/}"
    sub="${rel#client/lib/}"

    if [[ "$sub" =~ ^src/rust/ ]]; then
      continue
    fi

    src_layer=""
    src_rank=0
    src_slice=""

    if [[ "$sub" != "main.dart" ]]; then
      IFS='/' read -r -a segments <<< "$sub"
      if [[ ${#segments[@]} -lt 2 ]]; then
        fail "Dart file outside 6 FSD layers (app/pages/widgets/features/entities/shared): ${rel}"
      else
        cand_rank="$(fsd_layer_rank "${segments[0]}")"
        if [[ "$cand_rank" -eq 0 ]]; then
          fail "Dart file outside 6 FSD layers (app/pages/widgets/features/entities/shared): ${rel}"
        else
          src_layer="${segments[0]}"
          src_rank="$cand_rank"
          if [[ "$src_layer" == "features" && ${#segments[@]} -ge 3 ]]; then
            src_slice="${segments[1]}"
          fi
        fi
      fi
    fi

    if [[ "$sub" == */* ]]; then
      sub_dir="${sub%/*}"
    else
      sub_dir="."
    fi

    while IFS= read -r uri; do
      [[ -z "$uri" ]] && continue
      target_sub=""
      if [[ "$uri" == package:chat_client/* ]]; then
        target_sub="${uri#package:chat_client/}"
      elif [[ "$uri" != *:* ]]; then
        target_sub="$(normalize_rel_path "$sub_dir" "$uri")"
      else
        continue
      fi

      if [[ "$target_sub" =~ ^src/rust/ && ! "$sub" =~ ^shared/sdk/ ]]; then
        fail "Forbidden direct import of FRB bindings ('${uri}') outside client/lib/shared/sdk/** in ${rel}"
      fi

      if [[ "$src_rank" -gt 0 ]]; then
        IFS='/' read -r -a target_segments <<< "$target_sub"
        if [[ ${#target_segments[@]} -ge 2 ]]; then
          target_layer="${target_segments[0]}"
          target_rank="$(fsd_layer_rank "$target_layer")"
          if [[ "$target_rank" -gt 0 && "$src_rank" -lt "$target_rank" ]]; then
            fail "FSD upward layer import violation: '${src_layer}' (${src_rank}) cannot import '${target_layer}' (${target_rank}) via '${uri}' in ${rel}"
          fi
          if [[ "$src_layer" == "features" && "$target_layer" == "features" && -n "$src_slice" && ${#target_segments[@]} -ge 3 ]]; then
            target_slice="${target_segments[1]}"
            if [[ "$target_slice" != "$src_slice" ]]; then
              fail "FSD cross-slice import violation: 'features/${src_slice}' cannot import 'features/${target_slice}' via '${uri}' in ${rel}"
            fi
          fi
        fi
      fi
    done < <(awk '
      {
        line = $0
        sub(/\/\/.*$/, "", line)
        if (match(line, /^[[:space:]]*(import|export)[[:space:]]+[\047"][^\047"]+[\047"]/)) {
          seg = substr(line, RSTART, RLENGTH)
          sub(/^[[:space:]]*(import|export)[[:space:]]+[\047"]/, "", seg)
          sub(/[\047"]$/, "", seg)
          print seg
        }
      }
    ' "$dart_file")
  done
fi

if [[ "$FAILED" -ne 0 ]]; then
  echo "Dependency & architecture policy check FAILED." >&2
  exit 1
fi

echo "Dependency & architecture policy check PASSED (0 violations)."
