#!/usr/bin/env bash
set -euo pipefail

# =============================================================================
# Encrypted Backup Restore + Mandatory Timeline Epoch Bump (US-042 AC#2)
# Spec: docs/03-system-design/database-design.md (§1.5)
#       docs/03-system-design/architecture-decision-record.md (ADR-007)
#       docs/04-sprint-management/sprint-backlog.md (WP-05)
#
# CRITICAL INVARIANT:
#   Must run BEFORE reopening traffic to `chat-gateway` so every client sees
#   `server_epoch > client_epoch` (`TIMELINE_EPOCH_RESET`) after RPO > 0 restore.
#
# Usage:
#   BACKUP_ENCRYPTION_PASSPHRASE=... ./deploy/backup/restore-with-epoch-bump.sh <archive.dump.enc> [--dry-run]
# =============================================================================

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <backup.dump.enc> [--dry-run]" >&2
  exit 2
fi

ENC_ARCHIVE="$1"
DRY_RUN="false"
if [[ "${2:-}" == "--dry-run" ]]; then
  DRY_RUN="true"
fi

POSTGRES_USER="${POSTGRES_USER:-chat_app}"
POSTGRES_DB="${POSTGRES_DB:-chat_videocall}"
PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-5432}"
DOCKER_CONTAINER="${POSTGRES_CONTAINER:-}"
BACKUP_ENCRYPTION_PASSPHRASE="${BACKUP_ENCRYPTION_PASSPHRASE:-}"
ALERT_WEBHOOK_URL="${ALERT_WEBHOOK_URL:-}"

ALERT_SENT="false"
CURRENT_STAGE="init"
RAW_DUMP=""
if [[ "$DRY_RUN" == "true" ]]; then
  ALERT_SEVERITY="Sev-2"
else
  ALERT_SEVERITY="Sev-1"
fi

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
  unset CHAT_BACKUP_PASS || true
  if [[ "$ALERT_SENT" != "true" ]]; then
    ALERT_SENT="true"
    send_alert "$ALERT_SEVERITY" "Restore failed for db=${POSTGRES_DB} dry_run=${DRY_RUN} at stage=${CURRENT_STAGE} line=${line_no} exit=${exit_code}"
  fi
}

cleanup() {
  unset CHAT_BACKUP_PASS || true
  rm -f "${RAW_DUMP:-}"
}

trap cleanup EXIT
trap 'on_err $LINENO' ERR

CURRENT_STAGE="validate_inputs"
if [[ ! -f "$ENC_ARCHIVE" ]]; then
  fail_with_alert "$ALERT_SEVERITY" \
    "Restore failed for db=${POSTGRES_DB} at stage=archive_check (archive not found: $(basename "$ENC_ARCHIVE"))" \
    "Backup archive not found: ${ENC_ARCHIVE}"
fi

CHECKSUM_FILE="${ENC_ARCHIVE}.sha256"
if [[ ! -f "$CHECKSUM_FILE" ]]; then
  fail_with_alert "$ALERT_SEVERITY" \
    "Restore failed for db=${POSTGRES_DB} at stage=checksum_check (checksum file missing for $(basename "$ENC_ARCHIVE"))" \
    "Checksum file missing: ${CHECKSUM_FILE}"
fi

if [[ -z "$BACKUP_ENCRYPTION_PASSPHRASE" ]]; then
  fail_with_alert "$ALERT_SEVERITY" \
    "Restore aborted for db=${POSTGRES_DB} at stage=config_validation (missing encryption passphrase)" \
    "BACKUP_ENCRYPTION_PASSPHRASE must be set."
fi

CURRENT_STAGE="checksum_verify"
echo "[restore] Verifying SHA-256 checksum..."
(
  cd "$(dirname "$ENC_ARCHIVE")"
  sha256sum -c "$(basename "$CHECKSUM_FILE")"
)

RAW_DUMP="$(mktemp "/tmp/chat_restore.dump.XXXXXX")"

CURRENT_STAGE="decrypt"
echo "[restore] Decrypting backup archive..."
export CHAT_BACKUP_PASS="$BACKUP_ENCRYPTION_PASSPHRASE"
openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 \
  -in "$ENC_ARCHIVE" \
  -out "$RAW_DUMP" \
  -pass env:CHAT_BACKUP_PASS
unset CHAT_BACKUP_PASS

if [[ ! -s "$RAW_DUMP" ]]; then
  fail_with_alert "$ALERT_SEVERITY" \
    "Restore failed for db=${POSTGRES_DB} at stage=decrypt_empty_output (archive=$(basename "$ENC_ARCHIVE"))" \
    "Decrypted archive produced an empty dump."
fi

CURRENT_STAGE="archive_list"
echo "[restore] Verifying pg_restore archive table of contents..."
if [[ -n "$DOCKER_CONTAINER" ]]; then
  docker exec -i "$DOCKER_CONTAINER" pg_restore --list < "$RAW_DUMP" >/dev/null
else
  pg_restore --list "$RAW_DUMP" >/dev/null
fi

read -r -d '' EPOCH_BUMP_SQL <<'EOSQL' || true
BEGIN;
UPDATE system_metadata
   SET value = ((value::INT) + 1)::TEXT,
       updated_at = NOW()
 WHERE key = 'global_timeline_epoch';

UPDATE conversations
   SET timeline_epoch = timeline_epoch + 1,
       min_retained_seq_id = head_seq_id + 1,
       updated_at = NOW();
COMMIT;

SELECT key, value AS global_timeline_epoch
  FROM system_metadata
 WHERE key = 'global_timeline_epoch';

SELECT COUNT(*) AS conversations_count,
       COALESCE(MIN(timeline_epoch), 0) AS min_conv_epoch,
       COALESCE(MAX(timeline_epoch), 0) AS max_conv_epoch
  FROM conversations;
EOSQL

if [[ "$DRY_RUN" == "true" ]]; then
  echo "[restore][dry-run] Checksum, decryption, and pg_restore --list succeeded."
  echo "[restore][dry-run] Mandatory epoch-bump SQL (not executed):"
  printf '%s\n' "$EPOCH_BUMP_SQL"
  exit 0
fi

# Atomic clean of schema `public` before pg_restore avoids PostgreSQL 18
# `cannot drop inherited constraint` errors on child partitions (`messages_*`, `audit_logs_*`)
# triggered by `pg_restore --clean --if-exists`.
CURRENT_STAGE="schema_reset"
echo "[restore] Resetting schema 'public' atomically on '${POSTGRES_DB}'..."
read -r -d '' SCHEMA_RESET_SQL <<'EOSQL' || true
BEGIN;
DROP SCHEMA IF EXISTS public CASCADE;
CREATE SCHEMA public;
COMMIT;
EOSQL

if [[ -n "$DOCKER_CONTAINER" ]]; then
  printf '%s\n' "$SCHEMA_RESET_SQL" | docker exec -i "$DOCKER_CONTAINER" \
    psql -v ON_ERROR_STOP=1 --username="$POSTGRES_USER" --dbname="$POSTGRES_DB"
else
  PGPASSWORD="${PGPASSWORD:-${POSTGRES_PASSWORD:-}}" \
    psql -v ON_ERROR_STOP=1 --host="$PGHOST" --port="$PGPORT" \
      --username="$POSTGRES_USER" --dbname="$POSTGRES_DB" <<< "$SCHEMA_RESET_SQL"
fi

CURRENT_STAGE="pg_restore"
echo "[restore] Restoring database '${POSTGRES_DB}'..."
PG_RESTORE_ARGS=(
  --no-owner
  --no-privileges
  --single-transaction
  --username="$POSTGRES_USER"
  --dbname="$POSTGRES_DB"
)

if [[ -n "$DOCKER_CONTAINER" ]]; then
  docker exec -i "$DOCKER_CONTAINER" pg_restore "${PG_RESTORE_ARGS[@]}" < "$RAW_DUMP"
else
  PGPASSWORD="${PGPASSWORD:-${POSTGRES_PASSWORD:-}}" \
    pg_restore --host="$PGHOST" --port="$PGPORT" "${PG_RESTORE_ARGS[@]}" "$RAW_DUMP"
fi

CURRENT_STAGE="epoch_bump"
echo "[restore] Executing mandatory timeline_epoch + 1 bump (US-042 AC#2)..."
if [[ -n "$DOCKER_CONTAINER" ]]; then
  printf '%s\n' "$EPOCH_BUMP_SQL" | docker exec -i "$DOCKER_CONTAINER" \
    psql -v ON_ERROR_STOP=1 --username="$POSTGRES_USER" --dbname="$POSTGRES_DB"
else
  PGPASSWORD="${PGPASSWORD:-${POSTGRES_PASSWORD:-}}" \
    psql -v ON_ERROR_STOP=1 --host="$PGHOST" --port="$PGPORT" \
      --username="$POSTGRES_USER" --dbname="$POSTGRES_DB" <<< "$EPOCH_BUMP_SQL"
fi

echo "[restore] Completed restore + timeline_epoch bump. Safe to start chat-gateway."
