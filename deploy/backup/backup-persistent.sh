#!/usr/bin/env bash
set -euo pipefail

# =============================================================================
# Encrypted Backup for Tier 1 (Persistent State) & Tier 2 (Retention 90-180d)
# Spec: docs/03-system-design/database-design.md (§1.1, §1.5)
#       docs/03-system-design/architecture-decision-record.md (ADR-007, ADR-010)
#       docs/04-sprint-management/sprint-backlog.md (WP-05, WP-38, SEC-G2-L03)
#
# Policy:
#   - Backs up Tier 1 & Tier 2 tables ONLY (with full schema DDL + _sqlx_migrations).
#   - EXCLUDES Tier 3 ephemeral TTL data (`messages*`, `message_idempotency`).
#   - Encrypts archive with Pure-Rust Argon2id + ChaCha20-Poly1305 AEAD via
#     `chat-admin-cli backup-seal` and emits `.sha256` checksum.
#   - Dispatches Zero-PII Sev-2 alert to ALERT_WEBHOOK_URL on any failure while
#     preserving all previously verified valid backup archives.
# =============================================================================

BACKUP_DIR="${BACKUP_DIR:-/var/backups/chat-server}"
BACKUP_RETENTION_DAYS="${BACKUP_RETENTION_DAYS:-14}"
POSTGRES_USER="${POSTGRES_USER:-chat_app}"
POSTGRES_DB="${POSTGRES_DB:-chat_videocall}"
PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-5432}"
DOCKER_CONTAINER="${POSTGRES_CONTAINER:-}"
BACKUP_ENCRYPTION_PASSPHRASE="${BACKUP_ENCRYPTION_PASSPHRASE:-}"
CHAT_ADMIN_CLI_BIN="${CHAT_ADMIN_CLI_BIN:-chat-admin-cli}"
ALERT_WEBHOOK_URL="${ALERT_WEBHOOK_URL:-}"

ALERT_SENT="false"
CURRENT_STAGE="init"
BACKUP_COMPLETED="false"
RAW_DUMP=""
ENC_ARCHIVE=""
ENC_TMP=""
CHECKSUM_FILE=""
CHECKSUM_TMP=""

send_alert() {
  local severity="$1"
  local summary="$2"
  echo "[ALERT][${severity}] ${summary}" >&2
  if [[ -n "$ALERT_WEBHOOK_URL" ]]; then
    local sanitized payload
    sanitized="$(printf '%s' "$summary" | tr '\\"\n\r\t' '/'\''   ')"
    payload="$(printf '{"severity":"%s","service":"chat-gateway","message":"%s"}' \
      "$severity" "$sanitized")"
    if command -v curl >/dev/null 2>&1; then
      curl --silent --show-error --max-time 5 -X POST \
        -H "Content-Type: application/json" \
        -d "$payload" \
        "$ALERT_WEBHOOK_URL" >/dev/null || true
    elif command -v wget >/dev/null 2>&1; then
      wget -q -O /dev/null --timeout=5 --header="Content-Type: application/json" \
        --post-data="$payload" "$ALERT_WEBHOOK_URL" >/dev/null 2>&1 || true
    fi
  fi
}

fail_with_alert() {
  local severity="$1"
  local summary="$2"
  local err_msg="${3:-$summary}"
  echo "[ERROR] ${err_msg}" >&2
  if [[ "$ALERT_SENT" != "true" ]]; then
    ALERT_SENT="true"
    send_alert "$severity" "$summary"
  fi
  exit 1
}

on_err() {
  local exit_code=$?
  local line_no="${1:-unknown}"
  if [[ "$ALERT_SENT" != "true" ]]; then
    ALERT_SENT="true"
    send_alert "Sev-2" "Backup failed for db=${POSTGRES_DB} at stage=${CURRENT_STAGE} line=${line_no} exit=${exit_code}"
  fi
}

cleanup() {
  rm -f "${RAW_DUMP:-}" "${ENC_TMP:-}" "${CHECKSUM_TMP:-}"
  if [[ "${BACKUP_COMPLETED:-false}" != "true" ]]; then
    rm -f "${ENC_ARCHIVE:-}" "${CHECKSUM_FILE:-}"
  fi
}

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

trap cleanup EXIT
trap 'on_err $LINENO' ERR

if [[ -z "$BACKUP_ENCRYPTION_PASSPHRASE" ]]; then
  fail_with_alert "Sev-2" \
    "Backup aborted for db=${POSTGRES_DB} at stage=config_validation (missing encryption passphrase)" \
    "BACKUP_ENCRYPTION_PASSPHRASE must be set (refusing unencrypted backup)."
fi

ADMIN_CLI="$(resolve_admin_cli)" || fail_with_alert "Sev-2" \
  "Backup aborted for db=${POSTGRES_DB} at stage=cli_lookup (chat-admin-cli missing)" \
  "chat-admin-cli binary not found (set CHAT_ADMIN_CLI_BIN or install chat-admin-cli)."

CURRENT_STAGE="prepare_dir"
mkdir -p "$BACKUP_DIR"
chmod 700 "$BACKUP_DIR"

TIMESTAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BASE_NAME="chat_persistent_${TIMESTAMP}"
if [[ -e "${BACKUP_DIR}/${BASE_NAME}.dump.enc" ]]; then
  BASE_NAME="chat_persistent_${TIMESTAMP}_$$"
fi
RAW_DUMP="$(mktemp "${BACKUP_DIR}/${BASE_NAME}.dump.XXXXXX")"
ENC_ARCHIVE="${BACKUP_DIR}/${BASE_NAME}.dump.enc"
ENC_TMP="${ENC_ARCHIVE}.tmp.$$"
CHECKSUM_FILE="${ENC_ARCHIVE}.sha256"
CHECKSUM_TMP="${CHECKSUM_FILE}.tmp.$$"

# Dump full schema + Tier 1 & Tier 2 data while excluding Tier 3 ephemeral message rows
PG_DUMP_ARGS=(
  --format=custom
  --compress=6
  --no-owner
  --no-privileges
  --exclude-table-data="messages*"
  --exclude-table-data="message_idempotency"
  --username="$POSTGRES_USER"
  --dbname="$POSTGRES_DB"
)

CURRENT_STAGE="pg_dump"
echo "[backup] Dumping Tier 1 & Tier 2 tables (excluding Tier 3 messages* & message_idempotency)..."
if [[ -n "$DOCKER_CONTAINER" ]]; then
  docker exec -i "$DOCKER_CONTAINER" pg_dump "${PG_DUMP_ARGS[@]}" > "$RAW_DUMP"
else
  PGPASSWORD="${PGPASSWORD:-${POSTGRES_PASSWORD:-}}" \
    pg_dump --host="$PGHOST" --port="$PGPORT" "${PG_DUMP_ARGS[@]}" > "$RAW_DUMP"
fi

if [[ ! -s "$RAW_DUMP" ]]; then
  fail_with_alert "Sev-2" \
    "Backup failed for db=${POSTGRES_DB} at stage=pg_dump_empty_output" \
    "pg_dump produced an empty file."
fi

CURRENT_STAGE="aead_seal"
echo "[backup] Sealing archive with AEAD (Argon2id + ChaCha20-Poly1305) -> ${ENC_ARCHIVE}"
BACKUP_ENCRYPTION_PASSPHRASE="$BACKUP_ENCRYPTION_PASSPHRASE" \
  "$ADMIN_CLI" backup-seal \
    --input "$RAW_DUMP" \
    --output "$ENC_TMP" \
    --passphrase-env BACKUP_ENCRYPTION_PASSPHRASE
chmod 600 "$ENC_TMP"
mv "$ENC_TMP" "$ENC_ARCHIVE"

CURRENT_STAGE="checksum_generate"
(
  cd "$BACKUP_DIR"
  sha256sum "$(basename "$ENC_ARCHIVE")" > "$(basename "$CHECKSUM_TMP")"
)
chmod 600 "$CHECKSUM_TMP"
mv "$CHECKSUM_TMP" "$CHECKSUM_FILE"

CURRENT_STAGE="checksum_verify"
echo "[backup] Verifying checksum..."
(
  cd "$BACKUP_DIR"
  sha256sum -c "$(basename "$CHECKSUM_FILE")"
)

BACKUP_COMPLETED="true"

CURRENT_STAGE="retention_prune"
if [[ "$BACKUP_RETENTION_DAYS" =~ ^[0-9]+$ ]] && [[ "$BACKUP_RETENTION_DAYS" -gt 0 ]]; then
  find "$BACKUP_DIR" -maxdepth 1 -type f \
    \( -name 'chat_persistent_*.dump.enc' -o -name 'chat_persistent_*.dump.enc.sha256' \) \
    -mtime +"$BACKUP_RETENTION_DAYS" -delete
fi

echo "[backup] Completed AEAD sealed backup: ${ENC_ARCHIVE}"
