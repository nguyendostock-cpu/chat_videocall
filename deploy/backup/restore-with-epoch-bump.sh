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

if [[ ! -f "$ENC_ARCHIVE" ]]; then
  echo "[ERROR] Backup archive not found: ${ENC_ARCHIVE}" >&2
  exit 1
fi

CHECKSUM_FILE="${ENC_ARCHIVE}.sha256"
if [[ ! -f "$CHECKSUM_FILE" ]]; then
  echo "[ERROR] Checksum file missing: ${CHECKSUM_FILE}" >&2
  exit 1
fi

if [[ -z "$BACKUP_ENCRYPTION_PASSPHRASE" ]]; then
  echo "[ERROR] BACKUP_ENCRYPTION_PASSPHRASE must be set." >&2
  exit 1
fi

echo "[restore] Verifying SHA-256 checksum..."
(
  cd "$(dirname "$ENC_ARCHIVE")"
  sha256sum -c "$(basename "$CHECKSUM_FILE")"
)

RAW_DUMP="$(mktemp "/tmp/chat_restore_XXXXXX.dump")"
cleanup() {
  rm -f "$RAW_DUMP"
}
trap cleanup EXIT

echo "[restore] Decrypting backup archive..."
export CHAT_BACKUP_PASS="$BACKUP_ENCRYPTION_PASSPHRASE"
openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 \
  -in "$ENC_ARCHIVE" \
  -out "$RAW_DUMP" \
  -pass env:CHAT_BACKUP_PASS
unset CHAT_BACKUP_PASS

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

echo "[restore] Restoring database '${POSTGRES_DB}'..."
PG_RESTORE_ARGS=(
  --clean
  --if-exists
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
