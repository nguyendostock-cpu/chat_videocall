# Kế Hoạch Phát Hành Giai Đoạn 1 (`release-plan.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Phiên bản phát hành**: `0.1.0` (GĐ1) → `0.2.0` (GĐ2 `coturn` L4 SNI) → `0.3.0` (**GĐ3 `chat-sfu-node` VPS 4 GB, Screen Share 5 OS, `UI-D1`, `SEC-G2-M01..M02`**)
- **Quy mô tính năng**: **23 US / 103 SP (GĐ1)** + **10 US / 62 SP (GĐ2)** + **5 US / 40 SP (GĐ3)**
- **Hạ tầng đích**: **1 VPS 2 GB RAM** (GĐ1–GĐ2, Peak RSS `≤ 1,400 MB / 68.4%`) → **1 VPS 4 GB RAM / 2–4 vCPU** (GĐ3 SFU, Peak RSS `≤ 3,000 MB / 73.2%`, gồm `chat-sfu-node ≤ 650 MB`, `coturn ≤ 250 MB`)
- **Chặng / Gói việc**: Chặng 3 (`WP-05` + `WP-17` + `WP-22` Release Readiness)
- **Cập nhật lần cuối**: 2026-11-23

---

## 1. Phạm Vi Phát Hành & Changelog (`v0.1.0` — `GĐ1a` + `GĐ1b`)

Phiên bản `0.1.0` bàn giao trọn vẹn nền tảng nhắn tin Local-First, đồng bộ bền vững theo `seq_id`/`timeline_epoch`, bảo mật không cửa sổ mù và chia sẻ Media qua S3/R2 Presigned URL qua 3 Sprint đầu (`GĐ1a` = 19 US / 85 SP, `GĐ1b` = 4 US / 18 SP; Tổng = **23 US / 103 SP**):

| Giai đoạn / Sprint | User Stories | SP | Thành phần & Năng lực Cốt lõi |
| :--- | :--- | :---: | :--- |
| **Sprint 1 (`GĐ1a` Đợt 1)** | `US-001`(5), `US-002`(3), `US-003`(3), `US-005`(3), `US-007`(5), `US-008`(5), `US-009`(5), `US-015`(5), `US-016`(5), `US-034`(3), `US-036`(5) | **49** | Monorepo Rust MSRV `1.94.0` + Flutter 5 OS; Ed25519 JWT (`EdDSA` only) + Rotating Refresh Token + `moka` `revoked_sessions` (0ms cửa sổ mù trên WS & HTTP); Argon2id `Semaphore(2)`; Zero-PII JSON logs (`Redacted<T>`); `core-sdk` SQLite WAL + `SqliteReadOnlyPool` + FTS5 `vi_norm` (`đ/Đ ↔ d`); Outbox UUIDv7 + Optimistic UI 0ms; CI cross-compile 5 OS. |
| **Sprint 2 (`GĐ1a` Đợt 2)** | `US-013`(5), `US-014`(5), `US-035`(5), `US-038`(5), `US-039`(5), `US-040`(5), `US-041`(3), `US-042`(5) | **36** | Batched Watermark Delta Sync (`zstd`, `JOIN LATERAL` ≤ 10 phòng); `SYNC_GAP_EXPIRED` (0 báo động giả cho phòng im lặng); `TIMELINE_EPOCH_RESET`; `governor` GCRA Rate Limiting; Daily Partition TTL GC (`DETACH CONCURRENTLY` + `DROP TABLE < 50 ms`); Slow-Consumer Cap (`64–128 KiB/conn`, Global Cap `128 MiB`); Graceful Shutdown (`SIGTERM` 30s drain + `SERVER_DRAINING` jitter); `/healthz`, `/readyz`, loopback `/metrics`; `chat-admin-cli` (`admin.sock`) + `SIGHUP` (`ArcSwap`); Backup & Restore Drill. |
| **Sprint 3 (`GĐ1b`)** | `US-004`(5), `US-010`(3), `US-011`(5), `US-012`(5) *(+ nền tảng `user_blocks` cho `G1-D3`)* | **18** | Chat nhóm RBAC (`OWNER`/`ADMIN`/`MEMBER`); Group Fanout ≤ 50 online + Self-Echo; Edit (24h) & Revoke kèm `message_tombstones` (90–180 ngày) + xóa FTS5 (`last_tombstone_id`, `last_edit_cursor_ms`, `removed_conversation_ids`); Media ≤ 25 MiB qua S3/R2 Presigned URL (`Atomic Quota Reservation` 100 MiB/ngày, Image Bomb Guard 2 chiều `≤ 8192×8192` ảnh / `≤ 1024×1024` thumbnail, `HEAD`+`Range 8 KB` Magic Bytes `infer`); `GET/POST/DELETE /api/v1/users/blocks`. |
| **Tổng `v0.1.0`** | **23 Stories** *(không tính SP của `US-006` hoàn thiện ở GĐ2)* | **103** | Sẵn sàng vận hành Production trên **1 VPS 2 GB RAM / 2 vCPU** (chưa bật `coturn` / `mediasoup-rs` SFU). |

---

## 2. Kiến Trúc Triển Khai & Ngân Sách Tài Nguyên VPS 2 GB RAM

Toàn bộ cấu phần Server chạy trên **1 VPS 2 GB RAM (2,048 MB) / 2 vCPU** với 1 địa chỉ IPv4 công cộng (`deploy/docker-compose.yml`, `deploy/nginx/nginx.conf`, `deploy/systemd/`):

| Thành phần | Phiên bản / Cấu hình | Ngân sách Peak RSS | Ràng buộc & Tệp cấu hình |
| :--- | :--- | :---: | :--- |
| **OS Linux + Kernel + Nginx** | Ubuntu 24.04 LTS, Nginx `1.30.7+` | **≤ 300 MB** | `deploy/systemd/sysctl-vps-2gb.conf` (`TCP BBR`, `fq`, `somaxconn=4096`, `tcp_rmem/wmem` giới hạn `4 MiB`); `journald` giới hạn `SystemMaxUse=500M`. |
| **`chat-gateway` (Rust Monolith)** | Binary `v0.1.0` (`chat-gateway` + `chat-sync-engine`) | **≤ 420 MB** | `deploy/systemd/chat-gateway.service` (`LimitNOFILE=65535`, `MemoryHigh=420M`, `MemoryMax=512M`); Argon2id `ARGON2_MAX_CONCURRENCY=2` (`64 MB`); Global WS Send Cap `128 MiB` (`64–128 KiB/conn`). |
| **PostgreSQL** | `18.7` (`postgres:18.7-alpine` hoặc host PG 18.7) | **≤ 450 MB** | `PGDATA=/var/lib/postgresql/18/docker` (mount `/var/lib/postgresql`), `shared_buffers=256MB`, `effective_cache_size=512MB`, `max_connections=25` (`DB_MAX_CONNECTIONS=20`), `work_mem=4MB`, `maintenance_work_mem=64MB`, `wal_compression=zstd`. |
| **`coturn` (Bật từ GĐ2)** | `coturn/coturn:4.6.3-alpine` (`deploy/coturn/turnserver.conf`) | **≤ 150 MB** | `mem_limit: 150m`; UDP/TCP `3478` + TLS nội bộ `5349` (SNI `turn.<domain>` từ Nginx `:443`); `use-auth-secret`, `max-bps=3000000`, `user-quota=12`, `total-quota=120`, chặn SSRF `denied-peer-ip`. |
| **Observability** | Loopback `/metrics` OpenMetrics | **≤ 80 MB** | Scrape từ ngoài qua WireGuard/mTLS tới `127.0.0.1:9091/metrics` (không chạy Prometheus/Grafana nặng trên VPS 2 GB). |
| **Tổng Peak RSS / Khoảng đệm** | — | **≤ 1,400 MB (68.4%)** | Tổng `300 + 420 + 450 + 150 + 80 = 1,400 MB`; còn **≥ 648 MB (31.6%)** cho OS Page Cache và tải đột biến. |

---

## 2.1. Nâng Cấp Ngân Sách Tài Nguyên VPS 4 GB cho Giai Đoạn 3 (`v0.3.0` — `chat-sfu-node` SFU)

Khi bật SFU gọi nhóm 3–16 người (`SFU_ENABLED=true`, `ADR-009`), hạ tầng nâng lên **1 VPS 4 GB RAM (4,096 MB) / 2–4 vCPU** phục vụ `≤ 5,000 WS`, `150–300 msg/s`, `30–50 P2P` và `5–10 phòng SFU`:

| Thành phần | Phiên bản / Cấu hình GĐ3 | Ngân sách Peak RSS | Ràng buộc & Biến môi trường (`VPS 4 GB`) |
| :--- | :--- | :---: | :--- |
| **OS Linux + Kernel + Nginx** | Ubuntu 24.04 LTS, Nginx `1.30.7+` | **≤ 400 MB** | Tách body limit `64k` (`/api/`) vs `26m` (`upload-stream`) theo `SEC-G2-M01`. |
| **`chat-gateway` + `chat-sync-engine`** | Modular Monolith Rust (`v0.3.0`) | **≤ 700 MB** | `DB_MAX_CONNECTIONS=25`, `ARGON2_MAX_CONCURRENCY=4` (`128 MB`), `WS_GLOBAL_SEND_CAP_BYTES=268435456` (`256 MiB`). |
| **`chat-sfu-node` (Pure-Rust SFU)** | Embedded crate (`#![forbid(unsafe_code)]`, `ADR-009`) | **≤ 650 MB** | `SFU_ENABLED=true`, `SFU_WORKER_COUNT=2`, `SFU_MAX_ROOMS=10`, `SFU_MAX_PARTICIPANTS_PER_ROOM=16`, `SFU_JOIN_TOKEN_TTL_SECS=300`, `SFU_EMPTY_ROOM_TIMEOUT_SECS=60`, mở `UDP 40000–49999`. |
| **`coturn`** | `coturn/coturn:4.6.3-alpine` | **≤ 250 MB** | UDP/TCP `3478` + TLS loopback `5349` sau Nginx L4 SNI; `denied-peer-ip` chống SSRF. |
| **PostgreSQL** | `18.7` | **≤ 850 MB** | Pool ứng dụng `DB_MAX_CONNECTIONS=25`; giữ `PGDATA=/var/lib/postgresql/18/docker`. |
| **Observability** | Loopback `/metrics` OpenMetrics | **≤ 150 MB** | Scrape qua WireGuard/mTLS tới `127.0.0.1:9091/metrics` (gồm metrics `sfu_*`). |
| **Tổng Peak RSS / Khoảng đệm (VPS 4 GB)** | — | **≤ 3,000 MB (73.2%)** | Tổng `400 + 700 + 650 + 250 + 850 + 150 = 3,000 MB`; còn **≥ 1,096 MB (26.8%)** headroom an toàn. |

---

## 3. Kế Hoạch & Thứ Tự Chạy PostgreSQL 18.7 Migrations

### 3.1. Yêu cầu Đường dẫn `PGDATA` (Bắt buộc cho PostgreSQL 18+)
- Trên PostgreSQL `18.7` (`deploy/docker-compose.yml`), thư mục mount volume **bắt buộc** là `/var/lib/postgresql` với biến môi trường:
  ```text
  PGDATA=/var/lib/postgresql/18/docker
  ```
- **Nghiêm cấm** mount volume trực tiếp vào `/var/lib/postgresql/data` (lỗi khởi động PG18+).

### 3.2. Thứ Tự Thực Thi 3 Migration Giai Đoạn 1 (`server/migrations/`)
Các tệp migration chạy tuần tự theo thứ tự từ `000001` → `000003` (qua `sqlx::migrate!` hoặc `sqlx migrate run`):

1. **`20261122000001_init_persistent_tier.sql`** — **Tầng 1: Bảng Trạng thái Bền vững (Không TTL — Backup hàng ngày)**:
   - Khởi tạo `system_metadata` và seed `'global_timeline_epoch' = '1'` (`ON CONFLICT DO NOTHING`).
   - Tạo `users` (kèm `uq_users_username_lower`, `uq_users_email_lower` cho `status <> 'DELETED'`), `user_devices`, `revoked_device_events` (cache thu hồi 15 phút nạp lại khi restart), `user_blocks`, `conversations` (`head_seq_id`, `min_retained_seq_id`, `timeline_epoch`), `conversation_members`, `conversation_invites`, `abuse_reports`, `media_objects` (ràng buộc `usage_scope IN ('MESSAGE', 'AVATAR')`, kích thước `≤ 25 MiB`, kích thước ảnh `≤ 8192×8192`), `user_media_quotas` (`≤ 100 MiB/ngày/user`), `password_reset_tokens`.
2. **`20261122000002_init_retention_tier.sql`** — **Tầng 2: Bảng Bảo lưu Trung hạn (90–180 ngày — Backup hàng ngày)**:
   - Tạo `message_tombstones` kèm `idx_message_tombstones_conv_id (conversation_id, id)` cho đồng bộ `last_tombstone_id`.
   - Tạo `audit_logs` phân vùng theo tháng (`PARTITION BY RANGE (created_at)`) và tự động tạo sẵn 3 phân vùng tháng hiện tại + 2 tháng kế tiếp (`audit_logs_YYYY_MM` UTC).
3. **`20261122000003_init_ttl_messages_tier.sql`** — **Tầng 3: Bảng Tin nhắn Phân vùng Ngày (TTL mặc định 14 ngày) & Idempotency**:
   - Tạo `message_idempotency` không phân vùng với `PRIMARY KEY (conversation_id, sender_id, client_msg_id)` (chống trùng xuyên ranh giới `00:00 UTC`).
   - Tạo `messages` phân vùng theo ngày (`PARTITION BY RANGE (created_at)`) với `PRIMARY KEY (conversation_id, timeline_epoch, seq_id, created_at)`, `idx_messages_conv_epoch_seq`, `idx_messages_conv_edited`, và tự động tạo sẵn phân vùng từ `hôm qua (-1)` đến `+7 ngày UTC` (`messages_YYYY_MM_DD`).

### 3.3. Quy Tắc Migration An Toàn cho Các Bản Nâng Cấp Tiếp Theo
- Tuân thủ nghiêm ngặt **Expand-and-Contract** (`database-design.md` §1.6):
  - Cột mới phải `NULLABLE` hoặc có hằng số `DEFAULT` (0 table rewrite).
  - Mọi chỉ mục mới trên bảng đang chạy dùng `CREATE INDEX CONCURRENTLY` (`-- no-transaction`).
  - Ràng buộc mới dùng `ADD CONSTRAINT ... NOT VALID` rồi mới `VALIDATE CONSTRAINT`.
  - Không xóa hoặc đổi tên cột đang được bản phát hành hiện hành sử dụng; tách sang bản phát hành kế tiếp sau khi hoàn tất drain.

---

## 4. Cấu Hình Object Storage S3 / Cloudflare R2 & Fallback (`G1-D2`, `HRK-G2-01`)

Mặc định Production dùng `STORAGE_BACKEND=s3` (Cloudflare R2 hoặc Object Storage tương thích S3; Local Dev/CI dùng MinIO trong `deploy/docker-compose.yml`).

### 4.1. Quy Ước Prefix & Lifecycle Policy (Bắt buộc phân tách `msg/` và `avatar/`)
| Prefix Object Key | Mục đích | Chính sách Lifecycle TTL | Ghi chú |
| :--- | :--- | :--- | :--- |
| `msg/YYYY-MM-DD/<id>` | Tệp đính kèm & thumbnail tin nhắn (`usage_scope = 'MESSAGE'`) | **Expire sau 14 ngày** (`--prefix "msg/" --expire-days 14`) | Khớp `SERVER_TTL_DAYS=14`. File upload mồ côi (`UPLOADING > 24h`) được TTL GC xóa qua `DeleteObject` (cả file chính & `thumbnail_object_key`). |
| `avatar/<owner>/<id>` | Ảnh đại diện người dùng/nhóm (`usage_scope = 'AVATAR'`) | **KHÔNG áp TTL / Không tự xóa** | Không bao giờ đưa prefix `avatar/` vào Lifecycle Expiration Rule. |

### 4.2. Cấu Hình CORS cho Presigned PUT / GET / HEAD
Cấu hình trên Cloudflare R2 / S3 / MinIO bucket (khớp `deploy/docker-compose.yml` `minio-init`):
- **AllowedOrigins**: `https://<CHAT_DOMAIN>` *(hoặc `*` trên môi trường dev/mobile native)*
- **AllowedMethods**: `GET`, `PUT`, `HEAD`
- **AllowedHeaders**: `*` *(để client gửi `Content-Type`, `Content-Length`, `x-amz-content-sha256`)*
- **ExposeHeaders**: `ETag`, `Content-Length`, `Content-Type`, `Content-Disposition`, `X-Content-Type-Options`
- **MaxAgeSeconds**: `3600`

### 4.3. Bucket / Edge Response Header Rule (`X-Content-Type-Options: nosniff`)
- **Bắt buộc** thiết lập **`X-Content-Type-Options: nosniff`** tại tầng **Bucket / Custom Domain Response Header Rule** (Cloudflare R2 Transform Rule / HTTP Response Header Modification Rule, hoặc Nginx proxy trước S3/MinIO) cho mọi phản hồi tải về (`GET`/`HEAD`).
- **Ràng buộc chữ ký SigV4 (`HRK-G2-01`)**: Endpoint `GET /api/v1/media/{id}/download-url` chỉ đưa `response-content-disposition` và `response-content-type` vào tham số ký SigV4 của `rusty-s3` — **KHÔNG** nhét `X-Content-Type-Options` vào chuỗi ký SigV4 để tránh lỗi `403 SignatureDoesNotMatch` trên S3/R2.
- Nếu chạy fallback `STORAGE_BACKEND=local_fs`: giới hạn dung lượng đĩa cục bộ `LOCAL_FS_MAX_DISK_PCT=50` (≤ 50% SSD), Early Eviction kích hoạt khi đĩa > 75% (giải phóng về ≤ 65%), stream ≤ 64 KiB/lần và tự trả header `X-Content-Type-Options: nosniff`.

---

## 5. Cấu Hình Tầng Mạng Nginx `1.30.7+` (L4 SNI + L7 Hardening)

Tham chiếu chính xác `deploy/nginx/nginx.conf`:
1. **Phiên bản tối thiểu**: **Nginx `1.30.7+`** *(vá CVE-2026-123640 và CVE-2026-120967)*.
2. **Tầng L4 (`stream` với `ngx_stream_ssl_preread_module` trên TCP `443`)**:
   - `chat.<domain>` (và `default`) → `127.0.0.1:8443` bật **`proxy_protocol on`** để bảo toàn IP thật của Client.
   - `turn.<domain>` → `127.0.0.1:5348` (server nội bộ `proxy_protocol` bóc header PROXY protocol) → `127.0.0.1:5349` trên host VPS hoặc `coturn:5349` trong Docker (`resolver 127.0.0.11 valid=10s ipv6=off;` + biến `$coturn_tls_upstream` để `nginx -t` luôn xanh khi `coturn` chưa chạy). Luồng TLS được chuyển thẳng **raw passthrough** không giải mã 2 lần.
3. **Tầng L7 (`127.0.0.1:8443 ssl proxy_protocol`, `http2 on`)**:
   - Khôi phục IP thật: `set_real_ip_from 127.0.0.1; real_ip_header proxy_protocol;`.
   - Bảo mật TLS & Headers: `TLSv1.3 TLSv1.2`, `ssl_session_tickets off`, `Strict-Transport-Security`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `server_tokens off`.
   - **Chặn cứng `/metrics`**: `location = /metrics` và `location ^~ /metrics/` trả **`403`** đối với toàn bộ lưu lượng từ Internet; scraper nội bộ chỉ truy cập `127.0.0.1:9091/metrics` qua WireGuard/mTLS.
   - **Giới hạn & Routing**:
     - `/healthz`, `/readyz`: proxy tới `127.0.0.1:8080` (`proxy_connect_timeout 2s`, `proxy_read_timeout 5s`).
     - `/v1/ws`: `limit_conn ws_per_ip 20` (HTTP `429` khi vượt 20 WS/IP), `proxy_buffering off`, `proxy_read_timeout 120s`.
     - `^/api/v1/media/[^/]+/upload-stream$`: `client_max_body_size 26m`, `proxy_request_buffering off` *(chỉ mở riêng tuyến streaming fallback ≤ 25 MiB theo `SEC-G2-M01`)*.
     - `/api/`: `client_max_body_size 64k`, `proxy_request_buffering off` *(siết cứng trần JSON REST API ≤ 64 KiB theo `SEC-G2-M01`)*.
     - Log Zero-PII: `log_format zero_pii` chỉ ghi `$request_method $uri` (không ghi `$request_uri` chứa query string hay header nhạy cảm).
4. **Certbot TLS Deploy Hook Reload Kép (`nginx` + `coturn`)**:
   - Cấp chứng chỉ SAN cho cả 2 tên miền trên cùng 1 IPv4:
     ```bash
     sudo certbot certonly --standalone -d chat.<domain> -d turn.<domain>
     ```
   - Mỗi lần gia hạn (`certbot renew --deploy-hook`), **bắt buộc** cập nhật symlink cho Nginx (`/etc/nginx/certs/{fullchain,privkey}.pem`), sao chép chứng chỉ & khóa cho `coturn` (`/etc/coturn/certs/{fullchain,privkey}.pem`, quyền `0640` nhóm `turnserver` / GID `65533` để tiến trình non-root đọc được) và **reload kép cả 2 dịch vụ**:
     ```bash
     ln -sf /etc/letsencrypt/live/chat.<domain>/fullchain.pem /etc/nginx/certs/fullchain.pem && \
     ln -sf /etc/letsencrypt/live/chat.<domain>/privkey.pem /etc/nginx/certs/privkey.pem && \
     install -d -m 0750 -o root -g turnserver /etc/coturn/certs && \
     install -m 0644 -o root -g turnserver /etc/letsencrypt/live/chat.<domain>/fullchain.pem /etc/coturn/certs/fullchain.pem && \
     install -m 0640 -o root -g turnserver /etc/letsencrypt/live/chat.<domain>/privkey.pem /etc/coturn/certs/privkey.pem && \
     systemctl reload nginx && systemctl reload coturn
     ```

---

## 5.1. Triển Khai `coturn` STUN / TURN-TLS (GĐ2 — `WP-17`)

Tham chiếu `deploy/coturn/turnserver.conf` và `deploy/docker-compose.yml` (`profiles: ["turn", "app"]`):
- **Cổng & Giao thức**: Mở công khai UDP/TCP `3478` (STUN/TURN) và chỉ lắng nghe nội bộ `5349` cho TURN-TLS sau Nginx L4 SNI `turn.<domain>:443` (không mở `5349` trực tiếp ra Internet).
- **Xác thực Ephemeral HMAC-SHA1 (`use-auth-secret`)**: Dùng chung `TURN_SHARED_SECRET` (TTL `43200s` mặc định, dải `3600..=86400`) với `chat-gateway` (`GET /api/v1/calls/ice-servers`); **tuyệt đối không** bật đồng thời `lt-cred-mech` vì xung đột với `use-auth-secret`.
- **Giới hạn tài nguyên VPS 2 GB (`≤ 150 MB` RAM)**: `mem_limit: 150m`, `max-bps=3000000`, `user-quota=12`, `total-quota=120`, `no-cli`, `no-multicast-peers`, `no-tlsv1`, `no-tlsv1_1`, `fingerprint`.
- **Chống SSRF (`denied-peer-ip`)**: Chặn toàn bộ dải nội bộ/đặc biệt (`0.0.0.0/8`, `10.0.0.0/8`, `100.64.0.0/10`, `127.0.0.0/8`, `169.254.0.0/16`, `172.16.0.0/12`, `192.168.0.0/16`, `224.0.0.0/4+`, `::1`, `fc00::/7`, `fe80::/10`).
- **Docker Compose Local/Staging**: Khởi động cùng stack qua `docker compose -f deploy/docker-compose.yml --profile turn up -d` (hoặc `--profile app up -d`); mặc định stack DB/MinIO/Nginx khởi động không lỗi ngay cả khi chưa pull image `coturn/coturn:4.6.3-alpine`.

---

## 5.2. Triển Khai `chat-sfu-node` Pure-Rust SFU (GĐ3 VPS 4 GB — `ADR-009`, `WP-22`)

Tham chiếu `server/sfu-node/`, `.env.example`, và `deploy/docker-compose.yml`:
- **Kiến trúc Zero-Decryption**: `chat-sfu-node` (`#![forbid(unsafe_code)]`, `0` OpenSSL, `0` Node.js) chạy nhúng trong `chat-gateway` sau trait `SfuMediaBackend`; mở `tokio::net::UdpSocket` trong dải **`UDP 40000–49999`** (bắt buộc mở tường lửa VPS 4 GB cho dải cổng này khi `SFU_ENABLED=true`, và cấu hình `SFU_ANNOUNCED_IP` là IPv4 công cộng của VPS).
- **Bảo mật & Chống cạn kiệt tài nguyên**: `CallJoinToken` ký Ed25519 (`Algorithm::EdDSA`, `SFU_JOIN_TOKEN_TTL_SECS` kẹp cứng `60..=300s`), giới hạn rate-limit `SfuTokenUser <= 20/phút/user`, khóa trần `SFU_MAX_ROOMS=10` & `SFU_MAX_PARTICIPANTS_PER_ROOM=16` (`3..=16`), tự thu hồi phòng trống `<= 1` người sau `SFU_EMPTY_ROOM_TIMEOUT_SECS=60`, và phát `ReconnectMedia` khi worker restart.

---

## 6. Cấu Hình Vận Hành Systemd (`chat-gateway.service`)

Tham chiếu `deploy/systemd/chat-gateway.service`:
- **Định danh & Sandbox**: Chạy dưới user/group không đặc quyền `chat:chat`, `WorkingDirectory=/var/lib/chat-server`, `EnvironmentFile=/etc/chat-server/chat-gateway.env`. Tạo sẵn `/run/chat-server` (`0750`) chứa Unix socket quản trị `/run/chat-server/admin.sock` (`0660`).
- **Giới hạn tài nguyên**: `LimitNOFILE=65535`, `MemoryHigh=420M`, `MemoryMax=512M`, `journald` giới hạn `SystemMaxUse=500M` (rotation 7 ngày, giữ tối đa 14 ngày).
- **Tắt máy mượt (`SIGTERM` — Grace Period 30s, `TimeoutStopSec=35`)**:
  1. `KillSignal=SIGTERM` đặt nguyên tử `is_draining = true` → `GET /readyz` lập tức trả `503 Service Unavailable`.
  2. Phát khung điều khiển `SERVER_DRAINING` (`jitter_min_ms=1000`, `jitter_max_ms=15000`, `deadline_ms=25000`) tới toàn bộ kết nối WebSocket đang mở để tránh bão reconnect *Thundering Herd*.
  3. Ngừng nhận tin mới nhưng hoàn tất `COMMIT` PostgreSQL và gửi `SendMessageAck` cho mọi tin nhắn `in-flight` (tối đa 30s trước ngưỡng cứng `TimeoutStopSec=35` của systemd).
  4. Flush JSON logs + OpenMetrics snapshot và đóng sạch `sqlx` connection pool rồi thoát mã `0`.
- **Nạp lại cấu hình nóng (`SIGHUP` — `ExecReload=/bin/kill -HUP $MAINPID`)**:
  - Cập nhật lock-free `ArcSwap<RuntimeConfig>` trong bộ nhớ (hoặc gọi `chat-admin-cli reload-config` qua `admin.sock`) cho phép đổi `SERVER_TTL_DAYS` (`7..=30`), `ALLOW_PUBLIC_SIGNUP`, ngưỡng rate limit/buffer mà **không ngắt kết nối WebSocket hiện hữu**.

---

## 7. Tài Liệu Liên Quan

- Danh sách kiểm tra trước, trong và sau phát hành: [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md)
- Quy trình hạ phiên bản & cứu hộ dữ liệu `TIMELINE_EPOCH_RESET`: [rollback-plan.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/rollback-plan.md)
