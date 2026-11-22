#!/usr/bin/env bash
set -euo pipefail

# =============================================================================
# Encrypted Backup for Tier 1 (Persistent State) & Tier 2 (Retention 90-180d)
# Spec: docs/03-system-design/database-design.md (§1.1, §1.5)
#       docs/03-system-design/architecture-decision-record.md (ADR-007)
#       docs/04-sprint-management/sprint-backlog.md (WP-05, US-042)
#
# Policy:
#   - Backs up Tier 1 & Tier 2 tables ONLY (with full schema DDL + _sqlx_migrations).
#   - EXCLUDES Tier 3 ephemeral TTL data (`messages*`, `message_idempotency`).
#   - Encrypts archive with AES-256-CBC (PBKDF2) and emits `.sha256` checksum.
# =============================================================================

BACKUP_DIR="${BACKUP_DIR:-/var/backups/chat-server}"
BACKUP_RETENTION_DAYS="${BACKUP_RETENTION_DAYS:-14}"
POSTGRES_USER="${POSTGRES_USER:-chat_app}"
POSTGRES_DB="${POSTGRES_DB:-chat_videocall}"
PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-5432}"
DOCKER_CONTAINER="${POSTGRES_CONTAINER:-}"
BACKUP_ENCRYPTION_PASSPHRASE="${BACKUP_ENCRYPTION_PASSPHRASE:-}"

if [[ -z "$BACKUP_ENCRYPTION_PASSPHRASE" ]]; then
  echo "[ERROR] BACKUP_ENCRYPTION_PASSPHRASE must be set (refusing unencrypted backup)." >&2
  exit 1
fi

mkdir -p "$BACKUP_DIR"
chmod 700 "$BACKUP_DIR"

TIMESTAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BASE_NAME="chat_persistent_${TIMESTAMP}"
RAW_DUMP="$(mktemp "${BACKUP_DIR}/${BASE_NAME}.XXXXXX.dump")"
ENC_ARCHIVE="${BACKUP_DIR}/${BASE_NAME}.dump.enc"
CHECKSUM_FILE="${ENC_ARCHIVE}.sha256"

cleanup() {
  rm -f "$RAW_DUMP"
}
trap cleanup EXIT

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

echo "[backup] Dumping Tier 1 & Tier 2 tables (excluding Tier 3 messages* & message_idempotency)..."
if [[ -n "$DOCKER_CONTAINER" ]]; then
  docker exec -i "$DOCKER_CONTAINER" pg_dump "${PG_DUMP_ARGS[@]}" > "$RAW_DUMP"
else
  PGPASSWORD="${PGPASSWORD:-${POSTGRES_PASSWORD:-}}" \
    pg_dump --host="$PGHOST" --port="$PGPORT" "${PG_DUMP_ARGS[@]}" > "$RAW_DUMP"
fi

if [[ ! -s "$RAW_DUMP" ]]; then
  echo "[ERROR] pg_dump produced an empty file." >&2
  exit 1
fi

echo "[backup] Encrypting archive -> ${ENC_ARCHIVE}"
export CHAT_BACKUP_PASS="$BACKUP_ENCRYPTION_PASSPHRASE"
openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt \
  -in "$RAW_DUMP" \
  -out "$ENC_ARCHIVE" \
  -pass env:CHAT_BACKUP_PASS
unset CHAT_BACKUP_PASS
chmod 600 "$ENC_ARCHIVE"

(
  cd "$BACKUP_DIR"
  sha256sum "$(basename "$ENC_ARCHIVE")" > "$(basename "$CHECKSUM_FILE")"
)
chmod 600 "$CHECKSUM_FILE"

echo "[backup] Verifying checksum..."
(
  cd "$BACKUP_DIR"
  sha256sum -c "$(basename "$CHECKSUM_FILE")"
)

if [[ "$BACKUP_RETENTION_DAYS" =~ ^[0-9]+$ ]] && [[ "$BACKUP_RETENTION_DAYS" -gt 0 ]]; then
  find "$BACKUP_DIR" -maxdepth 1 -type f \
    \( -name 'chat_persistent_*.dump.enc' -o -name 'chat_persistent_*.dump.enc.sha256' \) \
    -mtime +"$BACKUP_RETENTION_DAYS" -delete
fi

echo "[backup] Completed: ${ENC_ARCHIVE}"
