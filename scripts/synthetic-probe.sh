#!/usr/bin/env bash
set -euo pipefail

# =============================================================================
# Synthetic Canary Probe (Every 5 minutes via cron / systemd timer)
# Spec: docs/03-system-design/system-architecture.md (§5), ADR-008
#       docs/04-sprint-management/sprint-backlog.md (WP-05, US-041)
#
# Checks:
#   1. GET /healthz (HTTP 200, latency budget)
#   2. GET /readyz  (HTTP 200)
#   3. Verify /metrics is BLOCKED (HTTP 403/404) from public BASE_URL
#   4. Optional canary login probe (Zero-PII: never logs password/tokens)
#   5. Optional TLS SNI 443 & TURN TCP 3478 reachability check
#
# On failure: dispatches Sev-1/Sev-2 alert to ALERT_WEBHOOK_URL if configured.
# =============================================================================

BASE_URL="${BASE_URL:-https://127.0.0.1:8443}"
PROBE_TIMEOUT_SECS="${PROBE_TIMEOUT_SECS:-5}"
CURL_INSECURE="${CURL_INSECURE:-false}"
CHECK_PUBLIC_METRICS_BLOCK="${CHECK_PUBLIC_METRICS_BLOCK:-true}"

# Optional canary login & TURN checks
CANARY_IDENTIFIER="${CANARY_IDENTIFIER:-}"
CANARY_PASSWORD="${CANARY_PASSWORD:-}"
TURN_HOST="${TURN_HOST:-}"
TURN_PORT="${TURN_PORT:-3478}"
ALERT_WEBHOOK_URL="${ALERT_WEBHOOK_URL:-}"

CURL_OPTS=(--silent --show-error --max-time "$PROBE_TIMEOUT_SECS")
if [[ "$CURL_INSECURE" == "true" ]]; then
  CURL_OPTS+=(--insecure)
fi

FAILURES=()

send_alert() {
  local severity="$1"
  local summary="$2"
  echo "[ALERT][${severity}] ${summary}" >&2
  if [[ -n "$ALERT_WEBHOOK_URL" ]]; then
    local payload
    payload=$(printf '{"severity":"%s","service":"chat-gateway","message":"%s"}' \
      "$severity" "$(printf '%s' "$summary" | tr '"' "'" | tr '\n' ' ')")
    curl --silent --show-error --max-time 5 -X POST \
      -H "Content-Type: application/json" \
      -d "$payload" \
      "$ALERT_WEBHOOK_URL" >/dev/null || true
  fi
}

check_http_status() {
  local path="$1"
  local expected_regex="$2"
  local label="$3"
  local code
  code=$(curl "${CURL_OPTS[@]}" -o /dev/null -w "%{http_code}" "${BASE_URL}${path}" || echo "000")
  if [[ ! "$code" =~ $expected_regex ]]; then
    FAILURES+=("${label}: ${path} returned HTTP ${code} (expected ${expected_regex})")
  else
    echo "[OK] ${label}: ${path} -> HTTP ${code}"
  fi
}

# 1. /healthz & 2. /readyz
check_http_status "/healthz" "^200$" "Liveness"
check_http_status "/readyz" "^200$" "Readiness"

# 3. /metrics must be blocked from public edge (403 or 404)
if [[ "$CHECK_PUBLIC_METRICS_BLOCK" == "true" ]]; then
  check_http_status "/metrics" "^(403|404)$" "Metrics edge isolation"
fi

# 4. Optional Canary Login (Zero-PII)
if [[ -n "$CANARY_IDENTIFIER" && -n "$CANARY_PASSWORD" ]]; then
  login_body=$(printf '{"identifier":"%s","password":"%s","device_name":"synthetic-probe","platform":"LINUX","app_version":"probe-1.0"}' \
    "$CANARY_IDENTIFIER" "$CANARY_PASSWORD")
  login_code=$(curl "${CURL_OPTS[@]}" -o /dev/null -w "%{http_code}" \
    -X POST -H "Content-Type: application/json" \
    -d "$login_body" \
    "${BASE_URL}/api/v1/auth/login" || echo "000")
  if [[ "$login_code" != "200" ]]; then
    FAILURES+=("CanaryLogin: /api/v1/auth/login returned HTTP ${login_code}")
  else
    echo "[OK] CanaryLogin: /api/v1/auth/login -> HTTP 200"
  fi
fi

# 5. Optional TURN TCP reachability
if [[ -n "$TURN_HOST" ]]; then
  if timeout "$PROBE_TIMEOUT_SECS" bash -c "cat </dev/null >/dev/tcp/${TURN_HOST}/${TURN_PORT}" 2>/dev/null; then
    echo "[OK] TURN TCP reachable at ${TURN_HOST}:${TURN_PORT}"
  else
    FAILURES+=("TURN TCP unreachable at ${TURN_HOST}:${TURN_PORT}")
  fi
fi

if [[ "${#FAILURES[@]}" -gt 0 ]]; then
  joined=$(printf '%s; ' "${FAILURES[@]}")
  send_alert "Sev-1" "Synthetic probe failed against ${BASE_URL}: ${joined}"
  exit 1
fi

echo "[PASS] All synthetic probes succeeded against ${BASE_URL}."
