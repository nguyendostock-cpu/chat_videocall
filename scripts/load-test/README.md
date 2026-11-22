# VPS 2 GB Load & Peak RSS Benchmark Harness (`scripts/load-test/`)

Benchmarks the GĐ1–GĐ2 **1 VPS 2 GB RAM / 2 vCPU** target budget (`system-architecture.md` §2.2, `WP-05`):

- **Concurrent WebSockets**: `<= 2,000` online connections
- **Message Throughput**: `100–150 msg/s`
- **Total VPS Peak RSS**: `<= 1,400 MB (68.4% of 2 GB)`:
  - OS + Nginx (`1.30.7+`): `<= 300 MB`
  - PostgreSQL `18.7`: `<= 450 MB`
  - Rust `chat-gateway`: `<= 420 MB`
  - `coturn` (GĐ2+): `<= 150 MB`
  - Observability (`/metrics` internal scrape): `<= 80 MB`

## Files

- [`ws_load_harness.py`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py) — Zero-dependency Python 3 `asyncio` RFC 6455 WebSocket + HTTP `/healthz` load harness.
- [`measure-vps-rss.sh`](file:///D:/Project/Idea/chat_videocall/scripts/load-test/measure-vps-rss.sh) — Samples RSS across `chat-gateway`, `postgres`, `nginx`, and `coturn` and verifies the `<= 1,400 MB` budget + scrapes `127.0.0.1:9091/metrics`.

## Quickstart

1. Run smoke check (50 WS connections, 5s):
   ```bash
   python3 scripts/load-test/ws_load_harness.py \
     --http-url http://127.0.0.1:8080 \
     --ws-url ws://127.0.0.1:8080/v1/ws \
     --connections 50 --duration 5
   ```

2. Run full VPS 2 GB stress profile (2,000 WS connections, 150 frames/s for 60s) alongside RSS monitor:
   ```bash
   ./scripts/load-test/measure-vps-rss.sh 60 1400 &
   python3 scripts/load-test/ws_load_harness.py \
     --http-url https://127.0.0.1:8443 \
     --ws-url wss://127.0.0.1:8443/v1/ws \
     --insecure \
     --connections 2000 --rate 150 --duration 60
   ```
