# Danh Sách Kiểm Tra Triển Khai Production (`deployment-checklist.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Phiên bản áp dụng**: `0.1.0` (`GĐ1a` + `GĐ1b`), `0.2.0` (`GĐ2` `coturn` L4 SNI `5349`) & `0.3.0` (`GĐ3` `chat-sfu-node` SFU 3–16 trên VPS 4 GB, `SEC-G2-M01..M02`)
- **Hạ tầng đích**: 1 VPS 2 GB RAM / 2 vCPU (GĐ1–GĐ2, Peak RSS `≤ 1,400 MB`) → **1 VPS 4 GB RAM / 2–4 vCPU** (GĐ3 SFU, Peak RSS **`≤ 3,000 MB / 73.2%`** gồm `chat-sfu-node ≤ 650 MB` + `coturn ≤ 250 MB`) + PostgreSQL `18.7` + S3/R2 (hoặc MinIO local) + Nginx `1.30.7+`
- **Cập nhật lần cuối**: 2026-11-23

---

## 1. Pre-Flight Checklist (Trước Khi Triển Khai)

### 1.1. Cổng Kiểm Định Mã Nguồn & CI (Bắt buộc Xanh 100%)
- [ ] `cargo fmt --all -- --check` thoát `0`.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` thoát `0` *(0 cảnh báo, bao gồm `clippy.toml` sạch)*.
- [ ] `SQLX_OFFLINE=true cargo check --workspace --all-targets` thoát `0`.
- [ ] `cargo test --workspace --lib --bins --doc` (và `cargo test --workspace --tests` cùng Postgres `18.7` + MinIO) thoát `0`.
- [ ] `cargo audit` không có CVE nghiêm trọng chưa xử lý.
- [ ] `bash scripts/check-dependency-policy.sh` thoát `0` *(không lọt `sqflite`, `drift`, `dio`, `http`, `aws-sdk-s3`, `openssl`, `r2d2_sqlite`, `unbounded_channel`)*.
- [ ] `bash scripts/ci-cross-compile-5os.sh` thoát `0` trên đủ 5 target OS (`Windows`, `Linux`, `macOS`, `Android`, `iOS`).
- [ ] Phía Flutter: `flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/` sạch drift; `dart format --line-length=100 --output=none --set-exit-if-changed lib test`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter test --reporter expanded` thoát `0`.

### 1.2. Chuẩn Bị Hệ Điều Hành, Kernel & Mạng (VPS 2 GB RAM)
- [ ] Cài đặt cấu hình kernel `deploy/systemd/sysctl-vps-2gb.conf` vào `/etc/sysctl.d/99-chat-vps-2gb.conf` và chạy `sudo sysctl --system` (xác nhận `net.ipv4.tcp_congestion_control = bbr`, `net.core.somaxconn = 4096`).
- [ ] Giới hạn `journald` ≤ 500 MB tại `/etc/systemd/journald.conf.d/99-chat-vps-2gb.conf` (`SystemMaxUse=500M`, `MaxFileSec=7day`, `MaxRetentionSec=14day`, `Compress=yes`) và `sudo systemctl restart systemd-journald`.
- [ ] Tạo user hệ thống không đặc quyền `chat:chat` và thư mục `/var/lib/chat-server`, `/etc/chat-server`, `/var/backups/chat-server` (`chmod 700`).
- [ ] Kiểm tra tường lửa (`ufw`/Cloud Firewall): chỉ mở **`TCP 443`** (HTTPS/WSS + SNI `turn.<domain>`), **`UDP/TCP 3478`** (STUN/TURN `coturn` từ GĐ2) và **`UDP 40000:49999`** (chỉ mở khi bật `SFU_ENABLED=true` cho `chat-sfu-node` ở GĐ3 VPS 4 GB); **đóng hoàn toàn** cổng `5349` (`coturn` TLS chỉ nhận qua Nginx L4 nội bộ), `5432` (PostgreSQL), `8080` (Gateway nội bộ), `9091` (`/metrics` chỉ loopback hoặc WireGuard/mTLS) ra Internet công cộng.

### 1.3. Cơ Sở Dữ Liệu PostgreSQL `18.7` & Object Storage (S3 / Cloudflare R2)
- [ ] PostgreSQL `18.7` chạy ổn định với `PGDATA=/var/lib/postgresql/18/docker` (nếu dùng Docker Compose: volume mount `/var/lib/postgresql`, **KHÔNG** mount `/var/lib/postgresql/data`).
- [ ] Xác nhận tham số PostgreSQL khớp ngân sách VPS 2 GB: `shared_buffers=256MB`, `effective_cache_size=512MB`, `max_connections=25`, `work_mem=4MB`, `maintenance_work_mem=64MB`, `wal_compression=zstd`.
- [ ] Kiểm tra Object Storage S3/R2 (hoặc MinIO):
  - [ ] Bucket tồn tại (`S3_BUCKET`, mặc định `chat-media`).
  - [ ] Lifecycle Expiration Rule chỉ áp dụng cho prefix **`msg/`** sau **14 ngày** (`avatar/` **không** có TTL).
  - [ ] CORS cho phép `GET`, `PUT`, `HEAD` và expose `ETag`, `Content-Length`, `Content-Type`, `Content-Disposition`, `X-Content-Type-Options`.
  - [ ] Bucket / Edge Response Header Rule tự động chèn **`X-Content-Type-Options: nosniff`** cho phản hồi tải về (`GET`/`HEAD`).

### 1.4. Bí Mật, Biến Môi Trường & Backup Trước Phát Hành
- [ ] Tạo `/etc/chat-server/chat-gateway.env` (mode `0640`, `root:chat`) từ `.env.example`, thay toàn bộ giá trị `CHANGE_ME_*`:
  - [ ] Cặp khóa `JWT_ED25519_PRIVATE_KEY_PEM` và `JWT_ED25519_PUBLIC_KEY_PEM` (tạo bằng `openssl genpkey -algorithm Ed25519`).
  - [ ] `DATABASE_URL` với `DB_MAX_CONNECTIONS=20`.
  - [ ] `ARGON2_MAX_CONCURRENCY=2` (khóa trần 64 MB RAM cho Argon2id).
  - [ ] `ALLOW_PUBLIC_SIGNUP` (`false` nếu chỉ dùng mã mời, hoặc `true` kèm `user_blocks`).
  - [ ] `SERVER_TTL_DAYS=14`, `MAX_CALLS_PER_MIN=5`, `WS_CONN_SEND_CAP_BYTES=131072`, `WS_GLOBAL_SEND_CAP_BYTES=134217728`.
  - [ ] Nhóm biến GĐ2 `coturn` & Push (nếu bật GĐ2): `TURN_SHARED_SECRET` (khớp 100% với `static-auth-secret` của `coturn`), `TURN_DOMAIN=turn.<domain>`, `TURN_REALM=turn.<domain>`, `TURN_TTL_SECS=43200`, `TURN_MAX_BPS=3000000`, `APNS_*`, `FCM_*`, `PUSH_AUTH_BEARER`.
  - [ ] Nhóm biến GĐ3 `chat-sfu-node` & nâng cấp **VPS 4 GB RAM** (khi bật SFU): `DB_MAX_CONNECTIONS=25`, `ARGON2_MAX_CONCURRENCY=4`, `WS_GLOBAL_SEND_CAP_BYTES=268435456`, `SFU_ENABLED=true`, `SFU_SIGNALING_ENDPOINT=wss://chat.<domain>/v1/ws`, `SFU_ANNOUNCED_IP=<PUBLIC_IPV4>`, `SFU_WORKER_COUNT=2`, `SFU_MAX_ROOMS=10`, `SFU_MAX_PARTICIPANTS_PER_ROOM=16`, `SFU_JOIN_TOKEN_TTL_SECS=300`, `SFU_EMPTY_ROOM_TIMEOUT_SECS=60`, `SFU_UDP_PORT_MIN=40000`, `SFU_UDP_PORT_MAX=49999`, `SFU_SIGNING_SECRET`.
  - [ ] Nếu triển khai systemd trên VPS 4 GB có SFU nhúng: nới `MemoryHigh=1350M` / `MemoryMax=1600M` trên override systemd của `chat-gateway` (gồm `gateway ≤ 700 MB` + `sfu-node ≤ 650 MB`).
  - [ ] `BACKUP_ENCRYPTION_PASSPHRASE` đủ mạnh lưu riêng trong Password Manager / Vault ngoài VPS.
- [ ] Cấu hình chứng chỉ TLS SAN (`chat.<domain>` + `turn.<domain>`) và Certbot `--deploy-hook` **sao chép khóa an toàn cho `turnserver` + reload kép** `nginx` & `coturn`:
  ```bash
  sudo certbot certonly --standalone -d chat.<domain> -d turn.<domain> \
    --deploy-hook /etc/letsencrypt/renewal-hooks/deploy/reload-chat-edge.sh
  # Nội dung /etc/letsencrypt/renewal-hooks/deploy/reload-chat-edge.sh (chmod +x):
  # #!/usr/bin/env bash
  # set -euo pipefail
  # ln -sf /etc/letsencrypt/live/chat.<domain>/fullchain.pem /etc/nginx/certs/fullchain.pem
  # ln -sf /etc/letsencrypt/live/chat.<domain>/privkey.pem /etc/nginx/certs/privkey.pem
  # install -d -m 0750 -o root -g turnserver /etc/coturn/certs
  # install -m 0644 -o root -g turnserver /etc/letsencrypt/live/chat.<domain>/fullchain.pem /etc/coturn/certs/fullchain.pem
  # install -m 0640 -o root -g turnserver /etc/letsencrypt/live/chat.<domain>/privkey.pem /etc/coturn/certs/privkey.pem
  # systemctl reload nginx && systemctl reload coturn
  ```
- [ ] Kiểm tra `nginx -v` đạt **`>= 1.30.7`** và cấu hình hợp lệ với `sudo nginx -t`.
- [ ] **BẮT BUỘC (nếu nâng cấp hệ thống đang có dữ liệu)**: Chạy sao lưu Tầng 1 + Tầng 2 trước khi rollout:
  ```bash
  BACKUP_ENCRYPTION_PASSPHRASE=... ./deploy/backup/backup-persistent.sh
  ```

---

## 2. Rollout Steps (Quy Trình Đưa Bản Mới Lên Production)

### Bước 1 — Chuẩn bị Dịch vụ Nền (Local/CI Docker Compose hoặc Host)
- Nếu chạy bằng `deploy/docker-compose.yml` (Local/Staging):
  ```bash
  docker compose -f deploy/docker-compose.yml up -d postgres minio minio-init nginx
  docker compose -f deploy/docker-compose.yml ps
  ```
- Xác nhận `postgres` (`healthy`), `minio` (`healthy`), `minio-init` (`Exited (0)`), `nginx` (`healthy` & `nginx -t` sạch).

### Bước 2 — Chạy & Xác Minh Database Migrations (`000001`..`000003`)
- Chạy migration theo đúng thứ tự:
  1. `20261122000001_init_persistent_tier.sql`
  2. `20261122000002_init_retention_tier.sql`
  3. `20261122000003_init_ttl_messages_tier.sql`
- Xác minh trong PostgreSQL:
  - Bảng `system_metadata` có `global_timeline_epoch` (`>= 1`).
  - Bảng `audit_logs` đã có phân vùng tháng hiện tại + 2 tháng kế tiếp.
  - Bảng `messages` đã có phân vùng ngày `-1..+7` ngày UTC (`messages_YYYY_MM_DD`).

### Bước 3 — Cài Đặt / Cập Nhật Binary & Systemd Service
- Cài đặt binary release (`chat-gateway`, `chat-admin-cli`) vào `/usr/local/bin/` (quyền `0755`) và đơn vị systemd `deploy/systemd/chat-gateway.service` vào `/etc/systemd/system/chat-gateway.service`.
- Tải lại unit & khởi động (hoặc nâng cấp có drain `SIGTERM` 30s nếu đang chạy bản cũ):
  ```bash
  sudo systemctl daemon-reload
  sudo systemctl enable chat-gateway
  sudo systemctl restart chat-gateway
  ```
  *(Khi `restart`, systemd gửi `SIGTERM` để `chat-gateway` chuyển `/readyz` → `503`, phát `SERVER_DRAINING` với jitter 1–15s, hoàn tất `in-flight` commit trước `TimeoutStopSec=35` rồi mới khởi động tiến trình mới).*

### Bước 4 — Nạp Lại Nginx `1.30.7+` & Triển Khai `coturn` (GĐ2)
```bash
sudo cp deploy/nginx/nginx.conf /etc/nginx/nginx.conf
sudo nginx -t && sudo systemctl reload nginx
```
- **Triển khai `coturn` trên Host VPS**:
  1. Render `/etc/turnserver.conf` từ `deploy/coturn/turnserver.conf` (thay `CHANGE_ME_TURN_HMAC_SECRET` = `TURN_SHARED_SECRET`, `turn.example.com` = `TURN_REALM`, khóa `chmod 640 root:turnserver`) và kiểm tra đủ 13 dải `denied-peer-ip`.
  2. Chạy `sudo systemctl enable coturn && sudo systemctl restart coturn && sudo systemctl status coturn`.
- **Hoặc qua Docker Compose (Local/Staging)**:
  ```bash
  docker compose -f deploy/docker-compose.yml --profile turn up -d coturn nginx
  docker compose -f deploy/docker-compose.yml ps
  ```

---

## 3. Post-Deploy Smoke Tests (Kiểm Chứng Ngay Sau Phát Hành)

Thực hiện lần lượt và ghi nhận trạng thái `PASS` cho mọi mục dưới đây:

### 3.1. Kiểm tra Probes (`/healthz`, `/readyz`) & Cô Lập `/metrics`
1. **Liveness nội bộ & qua Nginx TLS**:
   ```bash
   curl -fsS http://127.0.0.1:8080/healthz
   curl -fsS https://chat.<domain>/healthz
   ```
   - Kỳ vọng: HTTP `200 OK`, độ trễ `< 50 ms`.
2. **Readiness**:
   ```bash
   curl -fsS http://127.0.0.1:8080/readyz
   curl -fsS https://chat.<domain>/readyz
   ```
   - Kỳ vọng: HTTP `200 OK` (DB pool `sqlx` kết nối tốt, `is_draining = false`).
3. **Xác minh Nginx chặn `/metrics` từ Internet (`ADR-008`)**:
   ```bash
   curl -s -o /dev/null -w "%{http_code}\n" https://chat.<domain>/metrics
   curl -s -o /dev/null -w "%{http_code}\n" https://chat.<domain>/metrics/
   ```
   - Kỳ vọng: Cả 2 trả về **`403`** *(hoặc **`404`**)* — tuyệt đối **KHÔNG** trả `200`.
4. **Xác minh `/metrics` nội bộ loopback hoạt động**:
   ```bash
   curl -fsS http://127.0.0.1:9091/metrics | head -n 20
   ```
   - Kỳ vọng: HTTP `200 OK` trả về định dạng OpenMetrics.

### 3.2. Kiểm tra Admin Socket & `chat-admin-cli`
- Xác nhận socket quản trị tồn tại với quyền `0660` tại `/run/chat-server/admin.sock`:
  ```bash
  ls -la /run/chat-server/admin.sock
  chat-admin-cli --socket /run/chat-server/admin.sock stats
  ```
- Kiểm tra hot-reload cấu hình không ngắt kết nối:
  ```bash
  chat-admin-cli --socket /run/chat-server/admin.sock reload-config
  # Hoặc: sudo systemctl reload chat-gateway (gửi SIGHUP)
  ```

### 3.3. Chạy Bộ Kiểm Tra Canary Tự Động (`scripts/synthetic-probe.sh`)
```bash
BASE_URL="https://chat.<domain>" \
CHECK_PUBLIC_METRICS_BLOCK="true" \
CANARY_IDENTIFIER="<canary_user>" \
CANARY_PASSWORD="<canary_pass>" \
bash scripts/synthetic-probe.sh
```
- Kỳ vọng: Xuất `[PASS] All synthetic probes succeeded ...` và exit code `0` (xác nhận `/healthz` `200`, `/readyz` `200`, `/metrics` bị chặn `403`/`404`, và `/api/v1/auth/login` trả `200` không lộ PII).
- Cài cron / systemd timer chạy `scripts/synthetic-probe.sh` định kỳ **mỗi 5 phút** kèm `ALERT_WEBHOOK_URL`.

### 3.4. Kiểm Tra `coturn` STUN/TURN 3478, TURN-TLS 443 (`turnutils_uclient`) & Chống SSRF (`denied-peer-ip`)
1. **Lấy ephemeral HMAC credential từ Gateway** (hoặc tính HMAC-SHA1 với `TURN_SHARED_SECRET`):
   ```bash
   curl -fsS -H "Authorization: Bearer <ACCESS_JWT>" https://chat.<domain>/api/v1/calls/ice-servers
   ```
2. **Kiểm tra STUN/TURN trên cổng `3478` (UDP & TCP)**:
   ```bash
   turnutils_stunclient -p 3478 turn.<domain>
   turnutils_uclient -v -u "<unix_exp>:<user_id>" -w "<credential>" -p 3478 turn.<domain>
   turnutils_uclient -t -v -u "<unix_exp>:<user_id>" -w "<credential>" -p 3478 turn.<domain>
   ```
   - Kỳ vọng: Cấp phát thành công `XOR-RELAYED-ADDRESS` (`total_loss=0`).
3. **Kiểm tra TURN-TLS qua L4 SNI cổng `443` (`turn.<domain>:443 -> :5348 -> coturn:5349`)**:
   ```bash
   turnutils_uclient -S -T -v -u "<unix_exp>:<user_id>" -w "<credential>" -p 443 turn.<domain>
   ```
   - Kỳ vọng: Bắt tay TLS trực tiếp với `coturn:5349` qua Nginx L4 SNI `turn.<domain>` (không giải mã TLS 2 lần) và relay thành công.
4. **Kiểm tra chặn SSRF (`denied-peer-ip`)**:
   ```bash
   # Thử trỏ peer về loopback / RFC1918 / metadata (127.0.0.1, 10.0.0.1, 169.254.169.254, ::1)
   turnutils_uclient -e 127.0.0.1 -u "<unix_exp>:<user_id>" -w "<credential>" -p 3478 turn.<domain>
   turnutils_uclient -e 169.254.169.254 -u "<unix_exp>:<user_id>" -w "<credential>" -p 3478 turn.<domain>
   ```
   - Kỳ vọng: `coturn` từ chối tạo permission/channel với mã lỗi **`403 Forbidden IP`** (0 gói tin lọt vào loopback/nội bộ).
5. **Kiểm tra Certbot Reload Kép (`nginx` + `coturn`)**:
   ```bash
   sudo certbot renew --dry-run
   # Xác nhận deploy-hook thực thi: systemctl reload nginx && systemctl reload coturn
   ```

### 3.5. Kiểm Tra Media Header, Zero-PII Logs & Ngân Sách RAM VPS 2 GB
- [ ] Kiểm tra phản hồi tải tệp từ R2/S3/MinIO có header `X-Content-Type-Options: nosniff` (và `Content-Disposition: attachment` cho tệp không phải ảnh whitelist).
- [ ] Kiểm tra `journalctl -u chat-gateway -n 50 --no-pager`: Log định dạng JSON hợp lệ, **0% PII** (không có password, JWT, refresh token, email thô hay nội dung tin nhắn).
- [ ] Kiểm tra RSS thực tế trên VPS 2 GB (`scripts/load-test/measure-vps-rss.sh` hoặc `ps` / `systemctl status chat-gateway coturn`):
  - `chat-gateway` RSS `≤ 420 MB` (nhàn rỗi thấp hơn nhiều).
  - `coturn` RSS **`≤ 150 MB`** (`mem_limit: 150m`).
  - Tổng Peak RSS toàn cụm trên VPS 2 GB **`≤ 1,400 MB (68.4%)`**.
- [ ] **Kiểm tra GĐ3 VPS 4 GB (`v0.3.0`, khi `SFU_ENABLED=true`) & `SEC-G2-M01`**:
  - Xác nhận Nginx từ chối `413` với body JSON `> 64 KiB` trên `/api/v1/auth/login` trong khi vẫn cho phép upload stream tới `26m` trên `/api/v1/media/{id}/upload-stream`.
  - Xác nhận `/readyz` trả `200 OK` (bao gồm sức khỏe worker SFU) và `/metrics` nội bộ xuất đủ `sfu_active_rooms`, `sfu_active_participants`.
  - Xác nhận RSS thực tế trên VPS 4 GB: `chat-gateway` `≤ 700 MB`, `chat-sfu-node` `≤ 650 MB`, `coturn` `≤ 250 MB`, PostgreSQL `≤ 850 MB`, tổng Peak RSS toàn hệ thống **`≤ 3,000 MB (73.2%)`**.
- [ ] Lưu lại thẻ phiên bản/commit hiện hành và xác nhận bản backup mới nhất đã sẵn sàng tại `/var/backups/chat-server/`.
