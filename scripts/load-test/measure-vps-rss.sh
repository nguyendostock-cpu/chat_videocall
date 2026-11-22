#!/usr/bin/env bash
set -euo pipefail

# =============================================================================
# VPS 2 GB Peak RSS & OpenMetrics Budget Monitor
# Spec: docs/03-system-design/system-architecture.md (§1, §2.2)
#       docs/04-sprint-management/sprint-backlog.md (WP-05, WP-11)
#
# Usage:
#   ./scripts/load-test/measure-vps-rss.sh [duration_secs=30] [max_rss_mb=1400]
# =============================================================================

DURATION_SECS="${1:-30}"
MAX_RSS_MB="${2:-1400}"
METRICS_URL="${METRICS_URL:-http://127.0.0.1:9091/metrics}"

rss_mb_for_pattern() {
  local pattern="$1"
  local kb
  kb=$(ps -eo rss,comm,args 2>/dev/null \
    | awk -v pat="$pattern" 'tolower($0) ~ tolower(pat) && $0 !~ /awk|measure-vps-rss/ { sum += $1 } END { print sum + 0 }')
  echo $(( (kb + 1023) / 1024 ))
}

peak_total_mb=0
end_ts=$(( $(date +%s) + DURATION_SECS ))

echo "[rss-monitor] Sampling every 2s for ${DURATION_SECS}s (budget <= ${MAX_RSS_MB} MB)..."
while [[ "$(date +%s)" -le "$end_ts" ]]; do
  gw_mb=$(rss_mb_for_pattern "chat-gateway")
  pg_mb=$(rss_mb_for_pattern "postgres")
  nx_mb=$(rss_mb_for_pattern "nginx")
  ct_mb=$(rss_mb_for_pattern "coturn|turnserver")
  total_mb=$(( gw_mb + pg_mb + nx_mb + ct_mb ))
  if [[ "$total_mb" -gt "$peak_total_mb" ]]; then
    peak_total_mb="$total_mb"
  fi
  printf '[sample] chat-gateway=%dMB postgres=%dMB nginx=%dMB coturn=%dMB total=%dMB (peak=%dMB)\n' \
    "$gw_mb" "$pg_mb" "$nx_mb" "$ct_mb" "$total_mb" "$peak_total_mb"
  sleep 2
done

if curl --silent --show-error --max-time 3 "$METRICS_URL" >/tmp/chat_metrics_snapshot.txt 2>/dev/null; then
  echo "[metrics] Snapshot from ${METRICS_URL}:"
  grep -E '^(active_ws_connections|global_ws_send_buffer_bytes|slow_consumer_drops_total)' /tmp/chat_metrics_snapshot.txt || true
  rm -f /tmp/chat_metrics_snapshot.txt
fi

if [[ "$peak_total_mb" -gt "$MAX_RSS_MB" ]]; then
  echo "[FAIL] Peak RSS ${peak_total_mb} MB exceeded budget ${MAX_RSS_MB} MB!" >&2
  exit 1
fi

echo "[PASS] Peak RSS ${peak_total_mb} MB within <= ${MAX_RSS_MB} MB budget."
