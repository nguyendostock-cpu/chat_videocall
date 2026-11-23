# VPS 2 GB Load & Peak RSS Benchmark Harness (`scripts/load-test/`)

Benchmarks the GĐ1–GĐ2 **1 VPS 2 GB RAM / 2 vCPU** target budget (`system-architecture.md` §2.2, `WP-05`, `WP-20`):

- **Concurrent WebSockets**: `<= 2,000` authenticated `ClientHello -> ServerHello` sessions
- **Message Throughput**: `100–150 msg/s` (`SendMessageRequest -> SendMessageAck`, RTT `p50 / p95 / p99 / max`)
- **Concurrent 1-1 P2P Calls (GĐ2)**: `30` active 1-1 calls (`60` users across `DIRECT` rooms exchanging `CallInvite -> CallRinging -> CallAnswer -> CallIceCandidate -> CallMediaStateUpdate -> CallHangup`) + `GET /api/v1/calls/ice-servers` + real STUN/TURN `:3478` & L4 TLS SNI `turn.<domain>` -> `coturn:5349` + `denied-peer-ip` SSRF rejection (`403 Forbidden` for `127.0.0.1` / `10.0.0.1`)
- **Total VPS Peak RSS**: `<= 1,400 MB (68.4% of 2 GB)`:
  - OS + Nginx (`1.30.7+`): `<= 300 MB`
  - PostgreSQL `18.7`: `<= 450 MB`
  - Rust `chat-gateway`: `<= 420 MB`
  - `coturn` (GĐ2+): `<= 150 MB`
  - Observability (`/metrics` internal scrape): `<= 80 MB`

## Files

- [`ws_load_harness.py`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py) — Phase 1 zero-dependency Python 3 `asyncio` RFC 6455 WebSocket + Protobuf v3 (`ClientHello`/`ServerHello`, `SendMessageRequest`/`SendMessageAck`, `ErrorFrame`) + HTTP `/healthz` load harness.
- [`phase2_call_load_harness.py`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) — Phase 2 zero-dependency Python 3 `asyncio` combined load & TURN/L4-SNI/SSRF harness (`2,000` WS + `150 msg/s` + `30` 1-1 P2P calls + live `coturn` UDP/TCP `:3478` & Nginx L4 TLS SNI `:9443 -> coturn:5349` + `denied-peer-ip` verification).
- [`measure-vps-rss.sh`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/measure-vps-rss.sh) — Samples RSS across `chat-gateway`, `postgres`, `nginx`, and `coturn` and verifies the `<= 1,400 MB` budget + scrapes `127.0.0.1:9091/metrics`.

## Token Input Format (`--tokens-file`)

Generated via `cargo run --release -p chat-gateway --example ws_auth_tokens -- seed --count 2000 --out /tmp/load-tokens.jsonl` (one JSON object per line):
```json
{"user_id":"01900000-0000-7000-8000-000000000000","device_id":"01900000-0000-7000-8000-000000000001","conversation_id":"01900000-0000-7000-8000-000000000099","access_token":"eyJ..."}
```

## Quickstart

1. **Phase 1 — Authenticated WS + Chat Smoke Check** (`50` WS connections, `5s`):
   ```bash
   python3 scripts/load-test/ws_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --ws-url ws://127.0.0.1:8080/v1/ws \
     --jwt "<ACCESS_JWT>" \
     --conversation-id "<CONVERSATION_UUID>" \
     --connections 50 --rate 25 --duration 5
   ```

2. **Phase 1 — Full 2,000 WS @ 150 msg/s Stress Profile**:
   ```bash
   ./scripts/load-test/measure-vps-rss.sh 60 1400 &
   python3 scripts/load-test/ws_load_harness.py \
     --http-url https://127.0.0.1:8443 \
     --ws-url wss://127.0.0.1:8443/v1/ws \
     --insecure \
     --tokens-file /tmp/load-tokens.jsonl \
     --connections 2000 --rate 150 --duration 60
   ```

3. **Phase 2 — Combined 2,000 WS + 150 msg/s + 30 Concurrent 1-1 P2P Calls + Live `coturn` (`:3478` & L4 TLS SNI `:9443`) + SSRF `denied-peer-ip` Check**:
   ```bash
   # Ensure coturn & nginx are running (`docker compose -f deploy/docker-compose.yml --profile turn up -d`)
   # and chat-gateway is started with TURN_SHARED_SECRET, TURN_DOMAIN=turn.example.com, TURN_REALM=turn.example.com.
   python3 scripts/load-test/phase2_call_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --ws-url ws://127.0.0.1:8080/v1/ws \
     --tokens-file /tmp/load-tokens.jsonl \
     --connections 2000 --rate 150 --calls 30 --duration 25 \
     --turn-host 127.0.0.1 --turn-port 3478 \
     --turns-host 127.0.0.1 --turns-port 9443 --turns-sni turn.example.com \
     --insecure
   ```

4. **Phase 2 — Standalone STUN/TURN + L4 TLS SNI + SSRF `denied-peer-ip` Probe (`--turn-only`)**:
   ```bash
   python3 scripts/load-test/phase2_call_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --tokens-file /tmp/load-tokens.jsonl \
     --turn-host 127.0.0.1 --turn-port 3478 \
     --turns-host 127.0.0.1 --turns-port 9443 --turns-sni turn.example.com \
     --insecure --turn-only
   ```

5. **Legacy Unauthenticated Socket-Only Probe** (`--unauth-probe` required):
   ```bash
   python3 scripts/load-test/ws_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --ws-url ws://127.0.0.1:8080/v1/ws \
     --unauth-probe --connections 50 --duration 5
   ```
