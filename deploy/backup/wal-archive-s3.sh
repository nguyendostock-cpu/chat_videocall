#!/usr/bin/env bash
set -euo pipefail

# =============================================================================
# PostgreSQL 18 Continuous WAL Archiving to S3 / Cloudflare R2 / MinIO
# Target: RPO <= 15 minutes (US-044 AC#1, WAL_ARCHIVE_INTERVAL_SECS=900)
# AEAD Sealing: uses Pure-Rust `chat-admin-cli backup-seal` (SEC-G2-L03).
#
# PostgreSQL 18 postgresql.conf settings:
#   archive_mode = on
#   archive_timeout = 900
#   archive_command = '/opt/chat-server/deploy/backup/wal-archive-s3.sh archive %p %f'
#
# Usage:
#   wal-archive-s3.sh archive <wal_file_path> <wal_file_name>
#   wal-archive-s3.sh check-rpo
#   wal-archive-s3.sh prune
# =============================================================================

POSTGRES_DB="${POSTGRES_DB:-chat_videocall}"
WAL_S3_BUCKET="${WAL_S3_BUCKET:-${S3_BUCKET:-chat-media}}"
WAL_S3_PREFIX="${WAL_S3_PREFIX:-wal/${POSTGRES_DB}}"
S3_ENDPOINT="${S3_ENDPOINT:-}"
MC_ALIAS="${MC_ALIAS:-local}"
WAL_STATE_DIR="${WAL_STATE_DIR:-/var/lib/chat-server}"
WAL_LAST_TS_FILE="${WAL_STATE_DIR}/wal_last_archive_ts"
MAX_RPO_SECS="${WAL_ARCHIVE_INTERVAL_SECS:-900}"
WAL_RETENTION_DAYS="${WAL_RETENTION_DAYS:-7}"
WAL_ENCRYPT="${WAL_ENCRYPT:-true}"
BACKUP_ENCRYPTION_PASSPHRASE="${BACKUP_ENCRYPTION_PASSPHRASE:-}"
CHAT_ADMIN_CLI_BIN="${CHAT_ADMIN_CLI_BIN:-chat-admin-cli}"
ALERT_WEBHOOK_URL="${ALERT_WEBHOOK_URL:-}"

TMP_DIR=""
ALERT_SENT="false"
CURRENT_STAGE="init"

send_alert() {
  local severity="$1"
  local summary="$2"
  echo "[ALERT][${severity}] ${summary}" >&2
  if [[ -n "$ALERT_WEBHOOK_URL" ]]; then
    local sanitized payload
    sanitized="$(printf '%s' "$summary" | tr '\\"\n\r\t' '/'\''   ')"
    payload="$(printf '{"severity":"%s","service":"wal-archive-s3","message":"%s"}' \
      "$severity" "$sanitized")"
    if command -v curl >/dev/null 2>&1; then
      curl --silent --show-error --max-time 5 -X POST \
        -H "Content-Type: application/json" \
        -d "$payload" "$ALERT_WEBHOOK_URL" >/dev/null || true
    elif command -v wget >/dev/null 2>&1; then
      wget -q -O /dev/null --timeout=5 --header="Content-Type: application/json" \
        --post-data="$payload" "$ALERT_WEBHOOK_URL" >/dev/null 2>&1 || true
    fi
  fi
}

cleanup() {
  if [[ -n "$TMP_DIR" && -d "$TMP_DIR" ]]; then
    rm -rf "$TMP_DIR"
  fi
}

on_err() {
  local exit_code=$?
  local line_no="${1:-unknown}"
  if [[ "$ALERT_SENT" != "true" ]]; then
    ALERT_SENT="true"
    send_alert "Sev-2" "WAL archive failed for db=${POSTGRES_DB} stage=${CURRENT_STAGE} line=${line_no} exit=${exit_code}"
  fi
}

trap cleanup EXIT
trap 'on_err $LINENO' ERR

resolve_admin_cli() {
  if command -v "$CHAT_ADMIN_CLI_BIN" >/dev/null 2>&1; then
    command -v "$CHAT_ADMIN_CLI_BIN"
    return 0
  fi
  for cand in /usr/local/bin/chat-admin-cli ./target/release/chat-admin-cli ./target/debug/chat-admin-cli; do
    if [[ -x "$cand" ]]; then
      printf '%s\n' "$cand"
      return 0
    fi
  done
  return 1
}

upload_to_s3() {
  local local_file="$1"
  local object_key="$2"
  if command -v aws >/dev/null 2>&1; then
    local endpoint_args=()
    if [[ -n "$S3_ENDPOINT" ]]; then
      endpoint_args=(--endpoint-url "$S3_ENDPOINT")
    fi
    aws "${endpoint_args[@]}" s3 cp --only-show-errors "$local_file" "s3://${WAL_S3_BUCKET}/${object_key}"
    return 0
  fi
  if command -v mc >/dev/null 2>&1; then
    mc cp --quiet "$local_file" "${MC_ALIAS}/${WAL_S3_BUCKET}/${object_key}"
    return 0
  fi
  echo "[ERROR] Neither 'aws' CLI nor 'mc' (MinIO client) is available for S3 upload." >&2
  return 1
}

archive_wal_segment() {
  local wal_path="$1"
  local wal_name="$2"

  if [[ ! -f "$wal_path" ]]; then
    echo "[ERROR] WAL segment does not exist: ${wal_path}" >&2
    exit 1
  fi

  TMP_DIR="$(mktemp -d "/tmp/wal_archive.XXXXXX")"
  local compressed_file="${TMP_DIR}/${wal_name}.comp"
  local upload_file=""
  local ext="gz"

  CURRENT_STAGE="compress"
  if command -v zstd >/dev/null 2>&1; then
    zstd -q -T1 -c "$wal_path" > "$compressed_file"
    ext="zst"
  else
    gzip -c "$wal_path" > "$compressed_file"
    ext="gz"
  fi

  local remote_name="${wal_name}.${ext}"
  upload_file="$compressed_file"

  if [[ "$WAL_ENCRYPT" == "true" ]]; then
    CURRENT_STAGE="aead_seal"
    if [[ -z "$BACKUP_ENCRYPTION_PASSPHRASE" ]]; then
      echo "[ERROR] WAL_ENCRYPT=true requires BACKUP_ENCRYPTION_PASSPHRASE." >&2
      exit 1
    fi
    local cli_bin
    cli_bin="$(resolve_admin_cli)" || {
      echo "[ERROR] chat-admin-cli not found for AEAD WAL sealing." >&2
      exit 1
    }
    local sealed_file="${TMP_DIR}/${wal_name}.${ext}.enc"
    BACKUP_ENCRYPTION_PASSPHRASE="$BACKUP_ENCRYPTION_PASSPHRASE" \
      "$cli_bin" backup-seal \
        --input "$compressed_file" \
        --output "$sealed_file" \
        --passphrase-env BACKUP_ENCRYPTION_PASSPHRASE >/dev/null
    upload_file="$sealed_file"
    remote_name="${wal_name}.${ext}.enc"
  fi

  CURRENT_STAGE="checksum"
  local sha_file="${upload_file}.sha256"
  (
    cd "$TMP_DIR"
    sha256sum "$(basename "$upload_file")" > "$(basename "$sha_file")"
  )

  CURRENT_STAGE="upload_s3"
  upload_to_s3 "$upload_file" "${WAL_S3_PREFIX}/${remote_name}"
  upload_to_s3 "$sha_file" "${WAL_S3_PREFIX}/${remote_name}.sha256"

  CURRENT_STAGE="record_rpo_ts"
  mkdir -p "$WAL_STATE_DIR"
  date -u +%s > "$WAL_LAST_TS_FILE"
  echo "[wal-archive] Archived ${wal_name} -> s3://${WAL_S3_BUCKET}/${WAL_S3_PREFIX}/${remote_name}"
}

check_rpo_slo() {
  CURRENT_STAGE="check_rpo"
  if [[ ! -f "$WAL_LAST_TS_FILE" ]]; then
    send_alert "Sev-1" "No WAL archive timestamp recorded for db=${POSTGRES_DB} (RPO target <= ${MAX_RPO_SECS}s)"
    exit 1
  fi
  local last_ts now_ts lag_secs
  last_ts="$(tr -d '[:space:]' < "$WAL_LAST_TS_FILE")"
  now_ts="$(date -u +%s)"
  lag_secs=$((now_ts - last_ts))

  if [[ "$lag_secs" -gt "$MAX_RPO_SECS" ]]; then
    send_alert "Sev-1" "WAL archive RPO SLO breached for db=${POSTGRES_DB}: lag=${lag_secs}s > ${MAX_RPO_SECS}s"
    exit 1
  fi
  echo "[PASS] WAL archive RPO healthy: lag=${lag_secs}s <= ${MAX_RPO_SECS}s (<= 15m)"
}

prune_old_wal() {
  CURRENT_STAGE="prune"
  if command -v mc >/dev/null 2>&1; then
    mc rm --recursive --force --older-than "${WAL_RETENTION_DAYS}d" "${MC_ALIAS}/${WAL_S3_BUCKET}/${WAL_S3_PREFIX}/" || true
  elif command -v aws >/dev/null 2>&1; then
    echo "[wal-archive] Configure S3/R2 Lifecycle expiration (${WAL_RETENTION_DAYS}d) on prefix ${WAL_S3_PREFIX}/ (<10% storage cost)."
  fi
}

CMD="${1:-}"
case "$CMD" in
  archive)
    if [[ $# -lt 3 ]]; then
      echo "Usage: $0 archive <wal_path> <wal_name>" >&2
      exit 2
    fi
    archive_wal_segment "$2" "$3"
    ;;
  check-rpo)
    check_rpo_slo
    ;;
  prune)
    prune_old_wal
    ;;
  *)
    echo "Usage: $0 {archive <wal_path> <wal_name>|check-rpo|prune}" >&2
    exit 2
    ;;
esac
