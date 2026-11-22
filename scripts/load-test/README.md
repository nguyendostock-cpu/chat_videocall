# VPS 2 GB Load & Peak RSS Benchmark Harness (`scripts/load-test/`)

Benchmarks the GĐ1–GĐ2 **1 VPS 2 GB RAM / 2 vCPU** target budget (`system-architecture.md` §2.2, `WP-05`):

- **Concurrent WebSockets**: `<= 2,000` authenticated `ClientHello -> ServerHello` sessions
- **Message Throughput**: `100–150 msg/s` (`SendMessageRequest -> SendMessageAck`, RTT `p50 / p95 / p99 / max`)
- **Total VPS Peak RSS**: `<= 1,400 MB (68.4% of 2 GB)`:
  - OS + Nginx (`1.30.7+`): `<= 300 MB`
  - PostgreSQL `18.7`: `<= 450 MB`
  - Rust `chat-gateway`: `<= 420 MB`
  - `coturn` (GĐ2+): `<= 150 MB`
  - Observability (`/metrics` internal scrape): `<= 80 MB`

## Files

- [`ws_load_harness.py`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py) — Zero-dependency Python 3 `asyncio` RFC 6455 WebSocket + Protobuf v3 (`ClientHello`/`ServerHello`, `SendMessageRequest`/`SendMessageAck`, `ErrorFrame`) + HTTP `/healthz` load harness.
- [`measure-vps-rss.sh`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/measure-vps-rss.sh) — Samples RSS across `chat-gateway`, `postgres`, `nginx`, and `coturn` and verifies the `<= 1,400 MB` budget + scrapes `127.0.0.1:9091/metrics`.

## Token Input Format (`--tokens-file`)

One JSON object per line (JSONL), e.g.:
```json
{"jwt":"eyJ...","device_id":"01900000-0000-7000-8000-000000000001","conversation_id":"01900000-0000-7000-8000-000000000099"}
```

## Quickstart

1. Run authenticated smoke check (50 WS connections, 5s) with a single JWT + room:
   ```bash
   python3 scripts/load-test/ws_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --ws-url ws://127.0.0.1:8080/v1/ws \
     --jwt "<ACCESS_JWT>" \
     --conversation-id "<CONVERSATION_UUID>" \
     --connections 50 --rate 25 --duration 5
   ```

2. Run full VPS 2 GB authenticated stress profile (2,000 WS connections, 150 msg/s for 60s) alongside RSS monitor:
   ```bash
   ./scripts/load-test/measure-vps-rss.sh 60 1400 &
   python3 scripts/load-test/ws_load_harness.py \
     --http-url https://127.0.0.1:8443 \
     --ws-url wss://127.0.0.1:8443/v1/ws \
     --insecure \
     --tokens-file /tmp/load-tokens.jsonl \
     --connections 2000 --rate 150 --duration 60
   ```

3. Legacy unauthenticated socket-only probe (explicit `--unauth-probe` flag required; exits non-zero otherwise):
   ```bash
   python3 scripts/load-test/ws_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --ws-url ws://127.0.0.1:8080/v1/ws \
     --unauth-probe --connections 50 --duration 5
   ```
