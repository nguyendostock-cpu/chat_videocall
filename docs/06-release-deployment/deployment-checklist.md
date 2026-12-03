# Danh Sách Kiểm Tra Triển Khai Production & Store Compliance (`deployment-checklist.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Phiên bản áp dụng**: `0.1.0`..`0.3.0` → **`0.4.0` (GĐ4 + Wave 5–5.3 — 5-OS Packaging, Encrypted VFS, E2EE/SFrame/`CME1` Streaming Media `M1`–`M3`, Storage Consent/Dashboard `S-Phase 1–2`, Cụm `100k+`, QUIC `8444/udp`, `wal-archive-s3.sh`)**
- **Hạ tầng đích**: VPS 2 GB / 4 GB (Single-Node) hoặc **Cụm Stateless Gateway `100k+`** (`gateway-1`, `gateway-2`, PG18 + Read Replicas + WAL S3 `RPO ≤ 15m`, S3/R2, Nginx `1.30.7+`, `coturn`)
- **Cập nhật lần cuối**: 2026-11-27

---

## 1. Pre-Flight Checklist (CI, Supply Chain & Đóng Gói 5 OS)

### 1.1. Cổng Kiểm Định Mã Nguồn, Chuỗi Cung Ứng & Bảo Mật (`SEC-G2-L01..L03`)
- [ ] `cargo fmt --all -- --check` và `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` thoát `0`.
- [ ] `SQLX_OFFLINE=true cargo check --workspace --all-targets` và toàn bộ unit + Live PG18 integration tests (`phase1..phase4_*`) thoát `0`.
- [ ] Job **`cargo-audit`** trên `.github/workflows/ci.yml` xanh (`0` CVE nghiêm trọng, `0` `openssl`/`openssl-sys`/`native-tls`/`bundled-sqlcipher-vendored-openssl` trong `Cargo.lock`).
- [ ] 100% file `.github/workflows/*.yml` khai báo `permissions: contents: read` ở top-level và **ghim commit SHA 40 ký tự đầy đủ** cho mọi `uses:`.
- [ ] 100% container image trong `deploy/docker-compose.yml` và `deploy/ci/Dockerfile.flutter-sdk` **ghim `@sha256:...` digest**.
- [ ] `deploy/backup/*.sh` có **`0` lần xuất hiện `openssl enc`** (chỉ dùng `chat-admin-cli backup-seal/open` AEAD).
- [ ] `client/ios/NotificationServiceExtension/**` có **`0` tham chiếu SQLite hay WAL**; ghi tệp phẳng `NSEP` `0x01` `*.spool.enc` (`≤ 64 KiB`) trong App Group.
- [ ] `scripts/check-dependency-policy.{ps1,sh}` thoát `0`, trần `<= 400` dòng toàn kho, `0` tệp `utils`/`helpers`, `FRB_DRIFT = 0`, `CR = 0`.

### 1.2. Cổng Đóng Gói 5 OS & Store Compliance Checklist (`US-030`, `US-031`, `US-006`)
- [ ] **Ngưỡng kích thước (`scripts/packaging/verify-package-budgets.{sh,ps1}`)**:
  - [ ] Windows `.exe`/`.msi` **≤ 45 MB** (cài đè giữ nguyên DB `%LOCALAPPDATA%\ChatVideoCall\`, gỡ sạch binary & Firewall rule).
  - [ ] macOS single-arch `.dmg` **≤ 45 MB** (`codesign --options runtime`, Apple Notarization + `stapler validate`).
  - [ ] Ubuntu/Debian `.deb` **≤ 45 MB** (đủ `Depends:` gồm `libpipewire-0.3-0`, `xdg-desktop-portal`, `libsecret-1-0`).
  - [ ] Linux `AppImage` **≤ 75 MB** (`RPATH=$ORIGIN/lib` cho `libcore_sdk.so`, **0** file `libpipewire`/`libspa`/`libdbus`/`xdg-desktop-portal` trong AppDir).
  - [ ] Android `.apk` (`arm64-v8a`, `armeabi-v7a`) **≤ 35 MB / ABI** & multi-ABI `.aab` **≤ 65 MB** (`--split-per-abi --obfuscate --split-debug-info --tree-shake-icons`, R8 `isMinifyEnabled=true`).
  - [ ] iOS `.ipa` **≤ 35 MB** (`--obfuscate --split-debug-info --tree-shake-icons`).
- [ ] **Apple App Store / macOS Notarization Compliance (`US-006`, `US-031`, `US-033`)**:
  - [ ] Cung cấp **In-App Account Deletion** (`DELETE /api/v1/users/me`, Apple Guideline 5.1.1(v)) và **Report Abuse / User Block** (`POST /api/v1/reports`, `POST /api/v1/users/blocks`, Guideline 1.2).
  - [ ] PushKit tuân thủ *Unconditional Report-Then-End* (`PushKitCallBridge.swift`); iOS NSE `< 24 MB` RAM không mở SQLite WAL (`0` `0xdead10cc`).
  - [ ] Đủ Privacy Usage Descriptions (`NSMicrophoneUsageDescription`, `NSCameraUsageDescription`, `NSLocalNetworkUsageDescription` cho LAN QR Transfer) & Privacy Manifest.
- [ ] **Google Play Store Compliance (`US-006`, `US-031`)**:
  - [ ] Khai báo đúng `foregroundServiceType` (`phoneCall|microphone|camera` & `mediaProjection`), kiểm tra `canUseFullScreenIntent()`, và `MediaProjection` consent trước `startForeground`.
  - [ ] Data Safety form khớp thực tế: Remote Client Telemetry mặc định **`false` (opt-in)**, Zero-PII (`0` nội dung tin nhắn, email, IP thô).

---

## 2. Hạ Tầng Mạng, PostgreSQL 18 WAL S3 & Bí Mật Cụm (`US-043`..`US-045`)

- [ ] **Tường lửa Host / Cloud**: Mở **`TCP 443`** (HTTPS/WSS + TURN-TLS SNI), **`UDP/TCP 3478`** (STUN/TURN), **`UDP 8444`** (`quinn` QUIC cho `chat-gateway`, mới ở GĐ4), và **`UDP 40000:49999`** (khi `SFU_ENABLED=true`). Đóng hoàn toàn `5349`, `5432`, `8080`, `9091` (`/metrics`), `9100` (`ClusterBroker` TCP nội bộ) khỏi Internet.
- [ ] **Biến môi trường GĐ4 (`/etc/chat-server/chat-gateway.env`)**:
  - [ ] Cụm: `CLUSTER_ENABLED=true`, `CLUSTER_NODE_ID`, `CLUSTER_BROKER_LISTEN_ADDR=0.0.0.0:9100`, `CLUSTER_BROKER_PEERS`, `CLUSTER_SHARED_SECRET`.
  - [ ] Sharding & Geo-SFU: `SHARDING_ENABLED`, `DB_READ_REPLICA_URLS`, `SHARD_MAX_REPLICA_LAG_MS=2000`, `MEDIA_MULTI_REGION_ENABLED`, `MEDIA_LOCAL_REGION`, `TURN_IP_BINDING_ENABLED=true`.
  - [ ] QUIC & Telemetry: `QUIC_ENABLED=true`, `QUIC_LISTEN_ADDR=0.0.0.0:8444`, `QUIC_TLS_CERT_PATH`, `QUIC_TLS_KEY_PATH`, `TELEMETRY_ENABLED=true`.
- [ ] **PostgreSQL 18 WAL Archiving (`wal-archive-s3.sh`, `RPO ≤ 15m`)**:
  - [ ] Đặt `archive_mode = on`, `archive_timeout = 900`, `archive_command = '/opt/chat-server/deploy/backup/wal-archive-s3.sh archive %p %f'` trong `postgresql.conf`.
  - [ ] Cài cron/timer chạy `wal-archive-s3.sh check-rpo` mỗi 5 phút (kèm `ALERT_WEBHOOK_URL`) và `wal-archive-s3.sh prune` hàng ngày (`WAL_RETENTION_DAYS=7`).
- [ ] **Chạy sao lưu AEAD trước rollout**:
  ```bash
  BACKUP_ENCRYPTION_PASSPHRASE="..." ./deploy/backup/backup-persistent.sh
  ```

---

## 3. Quy Trình Rolling Deploy Cụm (`Availability ≥ 99.9%`)

1. **Xác nhận Docker Compose / Stack**:
   ```bash
   docker compose -f deploy/docker-compose.yml --profile cluster config -q
   docker compose -f deploy/docker-compose.yml up -d postgres minio minio-init nginx
   ```
2. **Chạy Migration PostgreSQL 18 (`000001`..`000006`)**:
   - Đảm bảo toàn bộ `000001`..`000006` chạy sạch (`Expand-and-Contract`, `0` downtime): `20261124000004_phase4_e2ee_telemetry_and_sharding.sql`, `20261127000005_wave52_media_thumbnail_sha256.sql` (`thumbnail_sha256_hex`, `idempotency_key`), `20261127000006_wave53_media_is_encrypted.sql` (`is_encrypted`, `chk_media_objects_encrypted_scope`, `chk_media_objects_size <= 26_230_784`), và xác nhận `e2ee_identity_keys`, `telemetry_client_events`, `media_regions` tồn tại.
3. **Rolling Update Từng Node (`gateway-1` → `gateway-2`)**:
   - Gửi `SIGTERM` tới `gateway-1` → xác nhận `/readyz` trả `503`, `SERVER_DRAINING` jitter `1–15s` đẩy client sang `gateway-2`, hoàn tất drain rồi cập nhật image/binary `gateway-1`.
   - Chờ `gateway-1` `/readyz` trả `200 OK` và `ClusterBroker` kết nối đủ peer, sau đó lặp lại cho `gateway-2`.

---

## 4. Post-Deploy Smoke Tests & Backup Drill (`v0.4.0`)

- [ ] **Probes & Isolation**: `GET /healthz == 200`, `GET /readyz == 200`, `https://chat.<domain>/metrics == 403`, `http://127.0.0.1:9091/metrics == 200`.
- [ ] **Synthetic Probe**: `BASE_URL="https://chat.<domain>" CHECK_PUBLIC_METRICS_BLOCK="true" bash scripts/synthetic-probe.sh` → `[PASS]`.
- [ ] **Cluster, QUIC, E2EE & Telemetry**:
  - [ ] `chat-admin-cli --socket /run/chat-server/admin.sock cluster-status` báo đủ peer `ClusterBroker` khỏe mạnh & `RegionMediaDirectory` active.
  - [ ] Kiểm tra cổng `8444/udp` mở cho `quinn` QUIC (`chat-v1-quic` ALPN) và fallback WSS `≤ 2s` khi chặn UDP.
  - [ ] Kiểm tra `POST /api/v1/telemetry/client-events` trả `202 Accepted` với mẫu JSON Zero-PII.
- [ ] **AEAD Backup & WAL RPO Drill**:
  - [ ] `deploy/backup/backup-persistent.sh` tạo `.dump.enc` + `.sha256` (`0` OpenSSL) và `deploy/backup/restore-with-epoch-bump.sh <file> --dry-run` thoát `0`.
  - [ ] `deploy/backup/wal-archive-s3.sh check-rpo` báo `lag <= 900s` (`RPO ≤ 15m`).
- [ ] **Zero-PII & Ngân sách RAM**: Log JSON chứa `0%` PII/khóa E2EE/passphrase; node RSS nằm trong ngưỡng ngân sách phần cứng mục tiêu.
