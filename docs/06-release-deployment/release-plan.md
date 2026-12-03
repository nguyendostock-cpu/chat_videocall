# Kế Hoạch Phát Hành Đa Nền Tảng & Cụm Production (`release-plan.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Phiên bản phát hành**: `0.1.0` (GĐ1) → `0.2.0` (GĐ2) → `0.3.0` (GĐ3) → **`0.4.0` (GĐ4 + Wave 5–5.3 — 5-OS Packaging, Encrypted SQLite VFS, E2EE/SFrame/CME1 Streaming Media (`M1`–`M3`), Storage Consent/Dashboard (`S-Phase 1–2`), Cụm `100k+`, `wal-archive-s3.sh`, `quinn` QUIC)**
- **Tổng quy mô hoàn thiện**: **45/45 Stories / 258 SP** (GĐ1 `103` + GĐ2 `62` + GĐ3 `40` + GĐ4 `53 SP`) + Wave 5–5.3 (`5.1A`, `M1`–`M3`, `S-Phase 1–2`)
- **Hạ tầng đích**: 1 VPS 2 GB (GĐ1–GĐ2 `≤ 1,400 MB`) → 1 VPS 4 GB (GĐ3 SFU `≤ 3,000 MB`) → **Cụm Stateless Gateway Nodes `100k+` (`2+` nodes, `ClusterBroker` TCP Pub/Sub, `ShardRouter` + Read Replicas, Geo-SFU/TURN `≤ 30s` failover, QUIC `8444/udp`)**
- **Cập nhật lần cuối**: 2026-11-27

---

## 1. Phạm Vi Phát Hành Theo Giai Đoạn (`v0.1.0` → `v0.4.0`)

| Phiên bản | Phạm vi Stories / SP | Năng lực cốt lõi đã nghiệm thu |
| :--- | :--- | :--- |
| **`v0.1.0` (GĐ1)** | `23 US / 103 SP` | Modular Monolith Rust (`chat-gateway`, `chat-sync-engine`), PG18 daily partitions + TTL GC `< 50 ms`, Ed25519 JWT + `moka` `revoked_sessions`, `core-sdk` SQLite WAL + FTS5 `vi_norm` (`đ/Đ ↔ d`), S3/R2 Presigned URL. |
| **`v0.2.0` (GĐ2)** | `10 US / 62 SP` | Cuộc gọi 1-1 P2P WebRTC (Glare, Opus DTX/FEC/RED, Audio-first Fallback), `coturn` UDP/TCP `3478` & TURN-TLS `443` L4 SNI, `US-006` Store Safety (`POST /reports`, `DELETE /users/me`), 5-OS PushKit/CallKit/Android 14+ FGS/Wayland bridges. |
| **`v0.3.0` (GĐ3)** | `5 US / 40 SP` | `chat-sfu-node` Pure-Rust Zero-Decryption SFU (3–16 người, VPS 4 GB), Make-Before-Break P2P → SFU, VP9/AV1 SVC, Screen Share 5 OS, `UI-D1` Adaptive UI, `SEC-G2-M01` (`64k/26m`) & `SEC-G2-M02`. |
| **`v0.4.0` (GĐ4)** | **`7 US / 53 SP` + `CLOSE_PRODUCER` + `SEC-G2-L01..L03`** | Bộ cài ký số 5 OS (`≤ 35/45/75 MB`), Low-Disk `< 50 MB` LRU evict (`US-030..031`); Pure-Rust Encrypting SQLite VFS (`ChaCha20` + `HKDF` + `.keymeta`) & LAN QR `60%` resumable (`US-032`); E2EE `X3DH`/`Double Ratchet`/`Sender Keys`, SFrame SFU & iOS NSE `< 24 MB` append-only spool (`US-033`); `ClusterBroker` (`10k–25k WS/node`, `P95 ≤ 200 ms`), `SingleflightCoalescer` `500 → 1`, Telemetry Zero-PII (`US-043`); `ShardRouter`/Read Replicas + `wal-archive-s3.sh` (`RPO ≤ 15m`) + Geo-SFU `≤ 30s` failover (`US-044`); `quinn` QUIC `8444/udp` + WSS fallback `≤ 2s` + Mars Smart Heartbeat `45s..300s` (`US-045`); `CLOSE_PRODUCER` (`LOW-G3-P3-01`) & đóng dứt điểm `SEC-G2-L01..L03`. |

---

## 2. Ma Trận Đóng Gói & Kiểm Soát Ngưỡng 5 Hệ Điều Hành (`US-030`, `US-031`, `v0.4.0`)

Mọi gói phát hành được xây dựng tự động qua `.github/workflows/release-5os.yml` và `scripts/packaging/*`, bắt buộc vượt qua `scripts/packaging/verify-package-budgets.{sh,ps1}`:

| Nền tảng | Định dạng & Ký số | Trần cứng | Script & Cấu hình sở hữu | Bất biến kỹ thuật bắt buộc |
| :--- | :--- | :---: | :--- | :--- |
| **Windows x64** | `.exe` (Inno) / `.msi` (WiX v4), Authenticode | **≤ 45 MB** | `scripts/packaging/package-windows.ps1`, `client/windows/installer/{chat-client.iss,chat-client.wxs}` | Tách `.pdb` khỏi gói cài; tạo/gỡ Windows Firewall rule sạch; gỡ cài đặt sạch binary nhưng **giữ nguyên DB `%LOCALAPPDATA%\ChatVideoCall\` khi cài đè**. |
| **macOS** | Single-arch `.dmg` (`arm64` / `x86_64`), Hardened Runtime + Apple Notarization | **≤ 45 MB** | `scripts/packaging/package-macos.sh`, `client/macos/Runner/Release.entitlements`, `client/macos/ExportOptions.plist` | Không phát hành fat universal binary; strip Mach-O (`strip -x`); `codesign --options runtime` + `notarytool submit` + `stapler staple`. |
| **Linux `.deb`** | Ubuntu 22.04/24.04 & Debian 12 `.deb` (`xz`) | **≤ 45 MB** | `scripts/packaging/package-linux-deb.sh`, `client/linux/packaging/debian/{control.in,postinst,prerm}` | Khai báo đủ `Depends:` (`libgtk-3-0`, `libsecret-1-0`, `libpipewire-0.3-0`, `xdg-desktop-portal`); `RPATH=$ORIGIN/lib`. |
| **Linux `AppImage`** | Portable `AppImage` build trên Ubuntu `22.04` (`glibc 2.35`) | **≤ 75 MB** | `scripts/packaging/package-linux-appimage.sh`, `client/linux/packaging/{AppRun,com.chatvideocall.client.desktop}` | Gắn `RPATH=$ORIGIN/lib` cho `libcore_sdk.so`; **CẤM TUYỆT ĐỐI bundle `libpipewire`, `libspa`, `libdbus`, `xdg-desktop-portal`**. |
| **Android** | `--split-per-abi` (`arm64-v8a`, `armeabi-v7a`) `.apk` & `.aab` | **`.apk ≤ 35 MB / ABI` & `.aab ≤ 65 MB`** | `scripts/packaging/package-mobile.sh`, `client/android/app/{build.gradle.kts,proguard-rules.pro}` | Bắt buộc `--obfuscate --split-debug-info --tree-shake-icons` + R8 `isMinifyEnabled=true` + `isShrinkResources=true`; cấm universal APK. |
| **iOS** | `.ipa` (App Store / TestFlight) + `NotificationServiceExtension` | **≤ 35 MB** | `scripts/packaging/package-mobile.sh`, `client/ios/ExportOptions.plist`, `client/ios/NotificationServiceExtension/**` | NSE Swift thuần `CryptoKit` + `Security` Keychain Access Group, RAM `< 24 MB`, ghi `NSEP 0x01` `*.spool.enc` trong App Group (`0` SQLite/WAL). |

---

## 3. Kiến Trúc Cụm Stateless `100k+`, QUIC & Rolling Deploy (`≥ 99.9%`)

### 3.1. Topology Cụm Đa Node (`deploy/docker-compose.yml --profile cluster`)
- **Container Digest Pinning (`SEC-G2-L01`)**: 100% image nền (`postgres:18.7-alpine`, `pgsty/silo:latest`, `pgsty/mc:latest`, `nginx:1.30.7-alpine`, `coturn/coturn:4.6.3-alpine`, `ghcr.io/cirruslabs/flutter`) được ghim bất biến bằng `@sha256:...`.
- **Stateless Gateway Nodes (`gateway-1`, `gateway-2`)**:
  - Kết nối `ClusterBroker` TCP Pub/Sub nội bộ (cổng `9100`, bảo vệ bằng `CLUSTER_SHARED_SECRET`), định tuyến tin nhắn, sự kiện thu hồi phiên `FORCE_LOGOUT` và signaling liên node với **`P95 ≤ 200 ms`** (`10,000–25,000 WS/node`).
  - `SingleflightCoalescer` gộp **`500` yêu cầu mở phòng nóng đồng thời → `1` truy vấn PostgreSQL**.
  - `ShardRouter` định tuyến theo `conversation_id` kết hợp `ReadReplicaSelector` (healthcheck + fallback Primary khi lag `> SHARD_MAX_REPLICA_LAG_MS`).
  - `RegionMediaDirectory` ưu tiên cụm SFU/TURN Edge độ trễ thấp nhất (`CPU/core ≤ 70%`, setup `P95 ≤ 2.0 s`), tự động **failover sang vùng dự phòng trong `≤ 30s`**.
- **Truyền tải `quinn` QUIC (`8444/udp`) & Smart Heartbeat (`US-045`)**:
  - Gateway mở cổng **`8444/udp`** (`QUIC_ENABLED=true`, ALPN `chat-v1-quic`, idle timeout `330s`); Client tự động fallback mượt sang WSS/TLS 1.3 (`:443`) trong **`≤ 2,000 ms`** nếu mạng chặn UDP và điều chỉnh Mars Smart Heartbeat `45s..300s` (hạ về `30s` khi đổi mạng).

### 3.2. Rolling Deploy Không Gián Đoạn (`Availability ≥ 99.9%`, `US-043`)
1. Rút từng node (`gateway-1` trước, `gateway-2` sau): gửi `SIGTERM` → `/readyz` lập tức trả `503` để load balancer ngừng định tuyến kết nối mới.
2. Node gửi khung `SERVER_DRAINING` kèm jitter ngẫu nhiên `1–15s` để Client chuyển kết nối mượt sang node khỏe (`gateway-2`) mà không gây bão *Thundering Herd*, hoàn tất mọi `in-flight COMMIT` trước `TimeoutStopSec=35`.
3. Nâng cấp binary/container `gateway-1`, chờ `GET /readyz == 200`, sau đó lặp lại quy trình tương tự cho `gateway-2`.

---

## 4. Kế Hoạch Migration PostgreSQL 18 (`000001`..`000006`) & Sao Lưu `RPO ≤ 15m`

### 4.1. Migration Giai Đoạn 4 & Wave 5.2–5.3 (`000004`..`000006`)
- Tuân thủ **Expand-and-Contract** (`0` table lock / `0` downtime):
  - `20261124000004_phase4_e2ee_telemetry_and_sharding.sql`: bổ sung bảng E2EE (`e2ee_identity_keys`, `e2ee_signed_prekeys`, `e2ee_one_time_prekeys`, `e2ee_sender_key_distributions`, `conversation_e2ee_state`), Remote Telemetry Zero-PII (`telemetry_client_events` phân vùng theo tháng, TTL `30..90` ngày), và siêu dữ liệu Sharding / `media_regions`.
  - `20261127000005_wave52_media_thumbnail_sha256.sql` (`Wave 5.2 M2`): thêm `thumbnail_sha256_hex`, `idempotency_key` và chỉ mục duy nhất `uq_media_objects_uploader_idempotency` chống trừ lặp quota (kèm khối `-- ROLLBACK`).
  - `20261127000006_wave53_media_is_encrypted.sql` (`Wave 5.3 M3`): thêm cột `is_encrypted BOOLEAN NOT NULL DEFAULT FALSE`, ràng buộc `chk_media_objects_encrypted_scope` (cấm `AVATAR` dùng `is_encrypted`), và mở rộng `chk_media_objects_size` lên `26_230_784 B` khi `is_encrypted = TRUE` (kèm khối `-- ROLLBACK`).
- Giữ nguyên ràng buộc PG18 `PGDATA=/var/lib/postgresql/18/docker` với volume mount `/var/lib/postgresql`.

### 4.2. WAL Archiving `RPO ≤ 15m` & AEAD Backup (`0` OpenSSL, `SEC-G2-L03`)
- **Continuous WAL Archiving (`deploy/backup/wal-archive-s3.sh`)**: Kích hoạt `archive_mode = on`, `archive_timeout = 900` (`15 phút`) trên PostgreSQL 18; nén `zstd`/`gzip`, niêm phong AEAD bằng `chat-admin-cli backup-seal`, đẩy lên S3/R2 (`wal/<db>/`) kèm `.sha256` và dọn sau `WAL_RETENTION_DAYS=7` (giữ chi phí lưu trữ **`< 10%`** so với lưu vĩnh viễn). Giám sát liên tục bằng `wal-archive-s3.sh check-rpo`.
- **Persistent AEAD Backup (`deploy/backup/backup-persistent.sh`)**: Loại bỏ **100%** `openssl enc`; sử dụng **`chat-admin-cli backup-seal` / `backup-open`** (Pure-Rust `Argon2id` + `ChaCha20-Poly1305` AEAD) cho Tầng 1 & Tầng 2 kèm `.sha256` và cảnh báo Zero-PII qua `ALERT_WEBHOOK_URL`.

---

## 5. Tài Liệu Liên Quan

- Danh sách kiểm tra triển khai & Store Compliance 5 OS: [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md)
- Quy trình rollback cụm, WAL PITR & `TIMELINE_EPOCH_RESET`: [rollback-plan.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/rollback-plan.md)
