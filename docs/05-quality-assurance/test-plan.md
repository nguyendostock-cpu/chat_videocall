# Kế Hoạch Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 1 (`test-plan.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Giai đoạn kiểm định**: **Giai đoạn 1 (`GĐ1a` + `GĐ1b`)** — MVP Core Chat Siêu nhẹ, Local-First & Vận hành Day-1 (`23 User Stories / 103 SP` + `user_blocks` `G1-D3`)
- **Gói công việc**: `WP-11` — Kiểm định Độc lập Toàn diện GĐ1 (QA, Load, Security, Concurrency & Benchmark)
- **Vai trò thực hiện**: `agile-qa` (`qa-wp11` — Senior QA Automation & AppSec Engineer)
- **Baseline mã nguồn**: Commit `e2ecf54` (hoàn tất Wave 1 → Wave 2 → Wave 2.5 Refactor → Wave 3)
- **Ngày lập**: 2026-11-22

---

## 1. Mục Tiêu Kiểm Định (Verification Objectives)

Đánh giá **độc lập, thực nghiệm và không khoan nhượng** toàn bộ bàn giao kỹ thuật của Giai đoạn 1 trước cổng phản biện `WP-12` (`Gate 3 — Phase 1`), đảm bảo:
1. **Truy vết 100% Acceptance Criteria (AC)**: Kiểm chứng 1-1 toàn bộ **23 User Stories GĐ1** (`US-001`..`US-005`, `US-007`..`US-016`, `US-034`..`US-036`, `US-038`..`US-042`) cùng 3 quyết định chốt cổng (`G1-D2` TTL 14 ngày + S3 Presign, `G1-D3` `ALLOW_PUBLIC_SIGNUP` + `user_blocks`, `G1-D4` 5-OS CI Compile Gate).
2. **Đủ 5 Trụ cột Kỹ thuật & Phi chức năng (NFR)**:
   - **Trụ 1**: Phân tích tĩnh (`rustfmt`, `clippy -D warnings` kèm `cognitive_complexity <= 15` & `too_many_lines <= 60`), `SQLX_OFFLINE=true`, kiến trúc VSA/FSD 5 cổng (`<= 400` dòng/file, cấm `utils/helpers`, tách test khỏi file sản xuất), CI 5 OS & kiểm toán phụ thuộc (`Cargo.lock`).
   - **Trụ 2**: Đồng thời SQLite WAL (`Single-Writer` + `Reader Pool`, `SQLITE_BUSY = 0`) & Benchmark thực tế FTS5 `vi_norm` trên **100.000 tin nhắn tiếng Việt** (`đ/Đ ↔ d`, truy vấn toàn ký tự đặc biệt `"*** --- ???"` trả `Ok(vec![])`, đo P50/P95/P99 & Cold-start).
   - **Trụ 3**: Toàn vẹn đồng bộ & dữ liệu (`client_msg_id` xuyên nửa đêm `00:00 UTC`, phòng im lặng > 30 ngày sau `DROP PARTITION` `< 50 ms` trả `UP_TO_DATE`, catch-up offline `edited_messages` + `removed_conversation_ids` + `RevocationTombstone` xóa sạch FTS5 sau TTL, diễn tập backup mã hóa & khôi phục tăng `timeline_epoch` + `TIMELINE_EPOCH_RESET` + `chk_messages_marker_seq`).
   - **Trụ 4**: Bảo mật & Zero-PII (thu hồi thiết bị chặn tức thì cả WS `ForceLogout <= 3s` lẫn HTTP `401 SESSION_REVOKED`, Argon2id `Semaphore(2)` dưới tải login flood, Slow-Consumer cap, 50 request song song `presign-upload` Atomic Quota `<= 100 MiB/ngày`, chống Image Bomb `> 8192×8192` & Thumbnail `> 1024×1024` 2 chiều + Magic Bytes HTML-in-PNG, Zero-PII JSON logs `0%` PII, Nginx chặn `/metrics` công khai `403`/`404`).
   - **Trụ 5**: Đo tải WebSocket thực tế (`ws_load_harness.py` + luồng E2E có xác thực), đo RSS (`chat-gateway`, `postgres`, `nginx`), kiểm chứng `Graceful Shutdown` `0%` mất tin đã ACK, và kiểm chứng Flutter/FRB v2 (`codegen diff = 0`, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter test` kèm E2E slice).
3. **Tính trung thực số liệu**: Mọi con số trong báo cáo đều trích xuất từ lệnh chạy thực tế sau lần chỉnh sửa test cuối cùng; nêu rõ bối cảnh môi trường đo (Windows 11 + Docker Desktop so với Linux VPS 2 GB chuẩn sản xuất), tuyệt đối không suy diễn hay giả lập kết quả PASS.

---

## 2. Phạm Vi Kiểm Định (In-Scope & Out-of-Scope)

### 2.1. Trong phạm vi Giai đoạn 1 (`In-Scope`)

| Nhóm Nghiệp vụ / Kỹ thuật | Danh sách User Stories / Ràng buộc | Thành phần Hệ thống Kiểm chứng |
| :--- | :--- | :--- |
| **Auth, Phiên Đa Thiết Bị & Khối Chặn Day-1** | `US-001`, `US-002`, `US-003`, `US-004`, `US-005`, `G1-D3` (`ALLOW_PUBLIC_SIGNUP`, `user_blocks`) | `server/gateway/src/modules/{auth,users,conversations,blocks}`, `server/common`, `core-sdk` |
| **Lõi Client Rust, SQLite WAL/FTS5 & Cầu nối FRB** | `US-007`, `US-016`, `G1-D4` (5-OS CI Gate) | `core-sdk/src/{api,storage}`, `client/lib/src/rust`, `.github/workflows/ci.yml`, `scripts/ci-cross-compile-5os.*` |
| **Đồng bộ Nhị phân, Chat 1-1/Nhóm, Sửa/Thu hồi & Media** | `US-008`, `US-009`, `US-010`, `US-011`, `US-012`, `US-013`, `US-014`, `US-015`, `G1-D2` (TTL 14d + S3 Presign) | `proto/chat/v1/chat.proto`, `server/sync-engine`, `server/gateway/src/{ws,ws_dispatch,modules/media}`, `core-sdk/src/{sync,media}` |
| **Bảo mật Cạnh, Argon2id Cap, Rate Limit & Zero-PII** | `US-034`, `US-035`, `US-036` | `deploy/nginx/nginx.conf`, `server/gateway/src/{middleware,audit}`, `server/migrations` |
| **Vận hành Day-1: TTL GC, Backpressure, Drain, Metrics & Backup** | `US-038`, `US-039`, `US-040`, `US-041`, `US-042` | `server/sync-engine/src/ttl_gc`, `server/gateway/src/{app,admin_socket}`, `server/admin-cli`, `deploy/backup/*.sh`, `scripts/synthetic-probe.sh` |
| **Giao diện Flutter FSD 6 Tầng** | UI GĐ1 (Auth, Chat List, Room Virtualized List, Outbox/Retry, Search FTS5, Media, Devices,Epoch/Gap Markers) | `client/lib/{app,pages,widgets,features,entities,shared}`, `client/test/**` |

### 2.2. Ngoài phạm vi Giai đoạn 1 (`Out-of-Scope` — thuộc GĐ2–GĐ4)
- Gọi Thoại/Video 1-1 P2P, STUN/`coturn` TURN-TLS 443 L4 SNI thực chiến, PushKit/CallKit iOS, Android 14+ FGS/Telecom, Báo cáo vi phạm & Xóa tài khoản Store (`US-006`, `US-017`..`US-024`, `US-037` — **GĐ2**).
- Gọi Nhóm 3–16 người qua SFU & Chia sẻ màn hình 5 OS (`US-025`..`US-029` — **GĐ3**).
- Đóng gói thương mại `.msi/.dmg/.deb/AppImage/.apk/.ipa`, SQLCipher/E2EE & Scale ngang cụm NATS/Telemetry (`US-030`..`US-033`, `US-043`..`US-045` — **GĐ4**).

---

## 3. Chiến Lược & Mô Hình Tháp Kiểm Thử (Test Pyramid)

```mermaid
flowchart TD
    E2E["Tầng 4 — E2E, Load & Operational Drills<br/>(Flutter E2E Riverpod Flow, Live WS Load Harness, Nginx Edge TLS, PG18 Backup/Restore Drill)"]
    INT["Tầng 3 — Hermetic Live Integration & Security Slice Tests<br/>(Live PostgreSQL 18.7 + MinIO S3 + Binary WS: Auth, RBAC, Sync, Quota Race, Image Bomb, Drain)"]
    BENCH["Tầng 2 — Concurrency & Performance Benchmarks<br/>(SQLite 5.000 Batched Writes + 4 Readers 0 SQLITE_BUSY, FTS5 100k Tiếng Việt Cold-Start & P95)"]
    STATIC["Tầng 1 — Static Analysis, Architecture Gates & Unit Tests<br/>(rustfmt, strict clippy, SQLX_OFFLINE, 5-Gate VSA/FSD Policy, FRB Codegen Diff, Unit & Doc Tests)"]

    STATIC --> BENCH --> INT --> E2E
```

### Nguyên tắc Thiết kế Bộ Test Bổ Sung (`WP-11`)
- **Tách theo từng lát cắt độc lập (Slice-based Test Files)**: Mọi file test viết mới đặt tại `server/gateway/tests/`, `server/sync-engine/tests/`, `core-sdk/tests/`, `client/test/integration/` đều tuân thủ trần **`<= 400` dòng/file**, hàm Rust **`<= 60` dòng**, **`Cognitive Complexity <= 15`**, và không đặt tên `utils.*`/`helpers.*`.
- **Kiểm thử hộp đen trên dịch vụ thật (Hermetic Live Services)**: Không dùng mock DB cho các bất biến PostgreSQL 18 (Partition Pruning, `DETACH PARTITION`, `INSERT ... ON CONFLICT WHERE used_bytes <= 104857600`, `pg_dump`/`pg_restore`) hay S3 (`Range: bytes=0-8191` Magic Bytes trên MinIO/Silo thật).
- **Không sửa code sản xuất**: QA giữ độc lập tuyệt đối với nhóm phát triển; mọi lỗi phát hiện trên code/script sản xuất được lập hồ sơ tái lập đầy đủ tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md).

---

## 4. Môi Trường & Hạ Tầng Thực Thi Kiểm Định

| Thành phần | Phiên bản / Cấu hình Thực Tế | Địa chỉ / Thông số Kết nối |
| :--- | :--- | :--- |
| **Host OS** | Windows 11 (x86_64) + WSL2 / Docker Desktop | Workspace `D:\Project\Idea\chat_videocall` |
| **Rust Toolchain (Host)** | `rustc` / `clippy` `1.94.0` (`edition = "2024"`, MSRV `1.85`) | Offline cache `CARGO_NET_OFFLINE=true`, target `x86_64-pc-windows-msvc` |
| **Linux & Flutter Container** | `chat-flutter-sdk:local` (Ubuntu Linux x86_64 + Flutter `3.41.5` / Dart `3.11.3` + `flutter_rust_bridge_codegen` `2.12.0`) | Target `x86_64-unknown-linux-gnu` |
| **PostgreSQL Live** | `postgres:18.7-alpine` (`chat-videocall-postgres-1`) | `127.0.0.1:15432` (`DB=chat_videocall`, `TEST_REQUIRE_LIVE_DB=1`) |
| **S3-Compatible Object Storage** | `pgsty/silo:latest` MinIO-compatible (`chat-videocall-minio-1`) | `http://127.0.0.1:9000` (`bucket=chat-media`, SigV4 path-style) |
| **Edge Reverse Proxy** | `nginx:1.30.7-alpine` (`chat-videocall-nginx-1`) | L4 TLS SNI `127.0.0.1:9443` → L7 PROXY protocol `127.0.0.1:8443` |

---

## 5. Tiêu Chí Đầu Vào & Đầu Ra (Entry / Exit Criteria)

### 5.1. Entry Criteria *(Đã thỏa mãn)*
- Hoàn tất toàn bộ `WP-01`..`WP-10` (Wave 1, Wave 2, Wave 2.5 Refactor, Wave 3) tại commit `e2ecf54`.
- Toàn bộ tài liệu thiết kế chuẩn (`coding-standards.md`, `system-architecture.md`, `database-design.md`, `api-design.md`) và các container hạ tầng (`postgres`, `minio`, `nginx`) hoạt động khỏe mạnh.

### 5.2. Exit Criteria (`WP-11` — Cổng Kiểm Định GĐ1)
- Thực thi trọn vẹn **5 Trụ cột Kiểm chứng** với dữ liệu chạy thật sau lần chỉnh sửa test cuối cùng.
- Xuất bản đầy đủ 5 tài liệu chuẩn QA trong `docs/05-quality-assurance/`.
- **Điều kiện đạt `[PASS - ĐẠT DoD]`**: `0` lỗi mở ở mức **Critical (`Sev-1`)** hoặc **Major (`Sev-2`)**, `100%` AC của 23 User Stories GĐ1 vượt qua kiểm thử tự động/diễn tập thực tế, `0` cảnh báo Clippy/Flutter Analyze, `0` vi phạm kiến trúc VSA/FSD. Nếu tồn tại bất kỳ lỗi `Critical`/`Major` hoặc vi phạm AC trên code/script sản xuất → bắt buộc trả phán quyết **`[FAIL - CẦN SỬA LỖI]`**.

---

# Phần II — Kế Hoạch Kiểm Định Độc Lập Toàn Diện Giai Đoạn 2 (`WP-20` / Wave 4B)

- **Giai đoạn kiểm định**: **Giai đoạn 2 (`GĐ2`)** — Gọi 1-1 P2P Audio/Video, STUN/`coturn` TURN-TLS 443 L4 SNI, Trải nghiệm OS Native 5 Nền tảng, Tối ưu Pin Di động & Store Safety (`10 User Stories / 52 SP`: `US-006`, `US-017`..`US-024`, `US-037`)
- **Gói công việc**: `WP-20` (Wave 4B) — Kiểm định Độc lập Toàn diện GĐ2 & Load Test VPS 2 GB (`qa-wp20` / `agile-qa`)
- **Đầu vào kiểm toán bảo mật**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-19` / Wave 4A đã đạt **`[SECURITY PASS]`**, `0` Critical/High)
- **Ngày cập nhật**: 2026-11-23

## 6. Mục Tiêu Kiểm Định Giai Đoạn 2 (`WP-20`)

Thực thi kiểm định **hộp đen + hộp trắng độc lập, dựa trên số liệu đo thực tế** trên toàn bộ hệ thống sau khi hợp nhất Giai đoạn 2 (`WP-13`..`WP-19`), bao phủ **4 Nhóm Kiểm Chứng Bắt Buộc**:
1. **Nhóm 1 — Phân tích Tĩnh, Kiến trúc, Khóa Hợp đồng & Cross-Compile 5 OS**:
   - Kiểm chứng `0` thay đổi trái phép trên 5 nhóm tệp khóa cứng (`proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`).
   - Kiểm chứng `cargo fmt --check`, Strict Clippy (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`), `SQLX_OFFLINE=true cargo check`, 5 cổng kiến trúc VSA/FSD (`check-dependency-policy.{ps1,sh}`), cross-compile Windows MSVC + Linux GNU, `flutter_rust_bridge_codegen` `0` drift, `dart format`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter test` và chuẩn dòng `100% LF` (`CR = 0`).
2. **Nhóm 2 — Toàn bộ Unit, Benchmark & Live Integration Tests (Hồi quy GĐ1 + Nghiệp vụ GĐ2 + AppSec)**:
   - Chạy toàn bộ unit/doc tests của 5 crate Rust (`chat-common`, `chat-proto`, `chat-sync-engine`, `chat-gateway`, `core-sdk`), benchmark `fts_100k_benchmark_test` (`--release`), `sync_epoch_and_tombstone_test`, và `mobile_battery_proxy_test` (`US-024`: `0` frame WS trong 30s nền mobile + active-call guard + 5s early NAT cut).
   - Chạy toàn bộ các bộ test tích hợp thật (`TEST_REQUIRE_LIVE_DB=1`) trên PostgreSQL 18.7 + MinIO S3 cho `chat-sync-engine` (2 bộ) và `chat-gateway` (9 bộ gồm 5 bộ GĐ1 + 3 bộ GĐ2 `calls_and_turn_test`, `push_and_signaling_test`, `store_safety_test` + bộ `phase2_appsec_abuse_test`).
3. **Nhóm 3 — Load Test VPS 2 GB GĐ2 Thực Chiến (`2.000 WS + 150 msg/s + 30 P2P Calls + coturn <= 1.400 MB`)**:
   - Xây dựng công cụ tải độc lập [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) (`<= 400` LOC, zero-dependency Python 3 `asyncio`, bảo toàn nguyên vẹn `ws_load_harness.py` GĐ1).
   - Thực thi đồng thời trên bản build `--release` (`DB_MAX_CONNECTIONS=20`): `2.000` phiên Binary WS xác thực Ed25519 JWT + `150 msg/s` tin nhắn nhóm + `30` cuộc gọi 1-1 P2P (`60` user tạo phòng `DIRECT`, lấy `GET /api/v1/calls/ice-servers`, trao đổi đầy đủ `CallInvite -> CallRinging -> CallAnswer -> CallIceCandidate -> CallMediaStateUpdate -> CallHangup`) + kiểm chứng trực tiếp RFC 5389/5766 STUN Binding & HMAC-SHA1 TURN Allocate lên `coturn:3478` (UDP/TCP), L4 TLS SNI `turn.example.com` qua Nginx `127.0.0.1:9443 -> coturn:5349`, và `denied-peer-ip` chặn SSRF `127.0.0.1` / `10.0.0.1`.
   - Đo Peak RSS thực tế của toàn cụm (`chat-gateway.exe` + `postgres` + `nginx` + `coturn` <= `1.400 MB`; riêng `chat-gateway <= 420 MiB`, `coturn <= 150 MB`) và quét `0%` lộ PII/SDP/ICE IP/HMAC secret trong JSON log thực tế.
4. **Nhóm 4 — Đối soát Native 5-OS, Hợp đồng MethodChannel/EventChannel & Store Safety**:
   - Kiểm tra chéo từng dòng mã giữa tầng Dart (`client/lib/shared/platform/*.dart`, `client/lib/features/call/*.dart`, `client/lib/shared/sdk/platform_storage_paths.dart`) và mã Native 5 hệ điều hành (`client/ios/Runner/*.swift`, `client/android/app/src/main/**`, `client/macos/Runner/*.swift`, `client/linux/*.cc`, `client/windows/runner/*.cpp`) cho `US-006`, `US-018`..`US-024`, bao gồm xác minh đóng `LOW-G3-R2-01` (`context.filesDir`) và lập quy trình Release Gate đo pin 24h trên thiết bị thật (`US-024` AC#2b).

## 7. Phạm Vi Giai Đoạn 2 & Hạ Tầng Bổ Sung

| Hạng mục | Phạm vi User Stories / Cấu hình thực tế | Thành phần kiểm chứng |
| :--- | :--- | :--- |
| **Signaling 1-1, Glare, Handover & Chất lượng Audio/Video** | `US-017`, `US-018`, `US-019`, `US-020` | `server/gateway/src/{signaling,ws_dispatch/signaling.rs}`, `core-sdk/src/call_fsm`, `client/lib/{features/call,pages/call}` |
| **Hạ tầng STUN / `coturn` TURN-TLS 443 L4 SNI & Anti-Relay Abuse** | `US-018`, `US-037` (`use-auth-secret`, `max-bps=3000000`, `user-quota=12`, `total-quota=120`, `stale-nonce=600`, `denied-peer-ip`) | `deploy/coturn/turnserver.conf`, `deploy/nginx/nginx.docker.conf`, `deploy/docker-compose.yml`, `server/gateway/src/modules/calls` |
| **iOS PushKit/CallKit, Android 14+ FGS/Telecom, Desktop Notify & Pin** | `US-021`, `US-022`, `US-023`, `US-024`, `LOW-G3-R2-01` | `server/gateway/src/push`, `core-sdk/src/transport/ws_client`, `client/{ios,android,macos,linux,windows,lib/shared/platform}` |
| **Store Safety: Báo cáo Vi phạm & Xóa Tài khoản Ẩn danh Hóa** | `US-006` | `server/gateway/src/modules/{reports,users}`, `client/lib/{features/safety,widgets/safety}` |

### Ràng Buộc Độc Lập & Vệ Sinh Môi Trường (`WP-20`)
- **Zero Self-Fix**: QA tuyệt đối không sửa bất kỳ tệp code sản xuất hay hạ tầng nào (`server/*/src/**`, `core-sdk/src/**`, `client/**`, `deploy/**`, `.github/**`). Mọi khuyết tật tích hợp/hợp đồng phát hiện được ghi nhận minh bạch tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) và dẫn tới phán quyết **`[FAIL - CẦN SỬA LỖI]`** nếu ở mức `Sev-1` / `Sev-2` hoặc vi phạm AC/Exit Criteria.
- **Vệ sinh hậu kiểm**: Bắt buộc dừng sạch tiến trình `chat-gateway.exe`, xóa toàn bộ tệp token/log tạm và `DROP DATABASE ... WITH (FORCE)` mọi CSDL tạm trên PostgreSQL 18.7 sau khi thu thập xong số liệu.

---

# Phần III — Kế Hoạch Kiểm Định Độc Lập Toàn Diện Giai Đoạn 3 (`WP-30` / Wave 4)

- **Giai đoạn kiểm định**: **Giai đoạn 3 (`GĐ3`)** — Họp Nhóm 3–16 Người Qua Pure-Rust Zero-Decryption SFU (`chat-sfu-node`), Nâng Cấp Make-Before-Break P2P → SFU, VP9/AV1 SVC & Viewport-Aware Subscription, Chia Sẻ Màn Hình 5 OS, Giao Diện Thích Ứng Nền Tảng `UI-D1` & Hardening Bảo Mật `SEC-G2-M01..M02` (`5 User Stories / 40 SP`: `US-025`..`US-029`)
- **Gói công việc**: `WP-30` (Wave 4) — Kiểm định QA Độc lập GĐ3 & Load Test VPS 4 GB (`qa-wp30` / `agile-qa`)
- **Baseline mã nguồn**: Nhánh `main @ 1b5c64b`
- **Đầu vào kiểm toán bảo mật**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-29` Vòng 2 đạt **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`**, đóng sạch `SEC-G2-M01`, `SEC-G2-M02`, `SEC-G2-L03` và `SEC-G3-H01..H02`, `M01`, `L01..L02`)
- **Ngày cập nhật**: `2026-11-24`

## 8. Mục Tiêu & 4 Nhóm Kiểm Chứng Độc Lập Giai Đoạn 3 (`WP-30`)

1. **Nhóm 1 — Tĩnh, Kiến trúc 5 Cổng, Clean Code & Khóa Hợp đồng**:
   - Xác minh `git diff 4b8967e..HEAD -- proto/v1 server/migrations client/pubspec.yaml client/pubspec.lock Cargo.toml Cargo.lock` rỗng tuyệt đối (`0` diff).
   - Quét toàn bộ kho Git xác nhận `0` tệp mã nguồn/test/script nghiệp vụ `> 400` dòng (ngoại trừ `proto/src/generated/` và `frb_generated*`), `0` tên tệp/thư mục `utils`/`util`/`helpers`/`helper`, `CR = 0` (`100% LF`), và `check-dependency-policy.{ps1,sh}` đạt `0 violations` (`0` OpenSSL, `#![forbid(unsafe_code)]` trên `chat-sfu-node`).
   - Thực thi `cargo fmt --all -- --check`, `SQLX_OFFLINE=true cargo clippy -j 2 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`, cross-compile 5-OS Gate (Windows MSVC + Linux GNU), và Docker `chat-flutter-sdk:local` (`flutter_rust_bridge_codegen generate` `0` git drift, `dart format --set-exit-if-changed`, `flutter analyze --fatal-infos --fatal-warnings`).
2. **Nhóm 2 — Unit, Pure-Rust SFU UDP, Live PG18 + MinIO, Battery, FTS5 100k & Flutter E2E**:
   - Chạy toàn bộ `cargo test -j 2 --workspace --lib --bins` (`346` unit tests) và `cargo test -j 2 -p chat-sfu-node --tests` (`11` integration tests).
   - Chạy toàn bộ Live PostgreSQL `18.7` + MinIO S3 (`TEST_REQUIRE_LIVE_DB=1`): `chat-sync-engine --tests` (`4/4`) và `chat-gateway --tests` (**`17/17` binaries / `34/34` tests**, gồm `phase3_sfu_and_upgrade_test`, `phase3_security_body_and_reports_test`, `phase3_appsec_abuse_test`, `phase3_appsec_sfu_hardening_test` và 13 bộ hồi quy GĐ1–GĐ2).
   - Chạy `core-sdk` (`sync_epoch_and_tombstone_test` `2/2`, `mobile_battery_proxy_test` `2/2`, `--release fts_100k_benchmark_test` `1/1` `P95 <= 50 ms`) và Docker `flutter test --reporter expanded` (`103/103` tests).
3. **Nhóm 3 — Load Test Hỗn Hợp VPS 4 GB Thực Tế (`5.000 WS + 150–300 msg/s + 30–50 P2P + 5–10 SFU <= 3.000 MB`)**:
   - Chạy `target\release\chat-gateway.exe` với cấu hình VPS 4 GB (`DB_MAX_CONNECTIONS=25`, `ARGON2_MAX_CONCURRENCY=4`, `WS_GLOBAL_SEND_CAP_BYTES=268435456`, `SFU_ENABLED=true`, `SFU_BIND_IP=127.0.0.1`, `SFU_ANNOUNCED_IP=127.0.0.1`, log JSON ghi ra `$env:TEMP` ngoài cây Git) trên CSDL PG18 tạm riêng (`5.000` user × `250` phòng).
   - Thực thi [phase3_sfu_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase3_sfu_load_harness.py) (`--connections 5000 --rate 200 --p2p-calls 40 --sfu-rooms 8 --sfu-peers-min 3 --sfu-peers-max 16 --require-budgets`), chứng minh Peak RSS toàn cụm `<= 3.000 MB`, `sfu_join_p95_ms <= 2.000 ms`, `cpu_core_pct <= 70%`, `udp_packets_received > 0`, `errors == 0`, `pii_leak_count == 0`, và thực hiện dọn dẹp bắt buộc (`Stop-Process`, `DROP DATABASE ... WITH (FORCE)`, xóa tệp tạm & `__pycache__`).
4. **Nhóm 4 — Đối soát 5-OS Screen Share, Pool `1..=4096` & `UI-D1`**:
   - Kiểm chứng mã nguồn và bài test cho Windows WGC + Per-Monitor DPI v2, macOS `CGPreflightScreenCaptureAccess()` TCC preflight, Linux Wayland `xdg-desktop-portal` + PipeWire / X11 fallback, Android 14+ `MediaProjectionForegroundService` (`0 SecurityException`), iOS ReplayKit (`0` SQLite WAL), hồ `GpuTexturePool` kẹp `1..=4096` (`<= 64` textures), và bố cục `UI-D1` (`< 720px` Mobile 1 cột / `4` ô SFU vs `>= 720px` Desktop 2–3 cột Master-Detail / `9` ô SFU).

## 9. Phạm Vi Kiểm Định Giai Đoạn 3 (`In-Scope`)

| Nhóm Nghiệp vụ / Kỹ thuật | Phạm vi User Stories / Quyết định | Thành phần Hệ thống Kiểm chứng |
| :--- | :--- | :--- |
| **Pure-Rust SFU 3–16, `CallJoinToken <= 5m`, Kick `< 3s` & Worker Recovery** | `US-025`, `ADR-009`, `SEC-G3-H01..H02`, `SEC-G3-M01`, `SEC-G3-L01..L02` | `server/sfu-node/**`, `server/gateway/src/{modules/calls,signaling,state/sfu_wiring.rs,modules/probes,admin_socket}`, `core-sdk/src/sfu` |
| **Make-Before-Break P2P → SFU (`<= 1,5s`) & Auto-Reap `60s`** | `US-026` | `server/gateway/src/signaling`, `core-sdk/src/{call_fsm,sfu/session*}`, `client/lib/{features/call,widgets/call/invite_third_party_sheet.dart}` |
| **VP9/AV1 SVC, Active Speaker, Independent BWE & Debounce `250 ms`** | `US-027` | `server/sfu-node/src/svc`, `core-sdk/src/sfu/viewport*`, `client/lib/{features/call/sfu_viewport_debouncer.dart,widgets/call/sfu_video_grid.dart}` |
| **Screen Share 5 OS & Multi-Texture GPU Pool `1..=4096`** | `US-028`, `US-029`, `SEC-G2-L03` | `client/{windows,macos,linux,android,ios}/**`, `client/lib/shared/platform/screen_share_bridge.dart`, `client/lib/widgets/call/screen_share_*` |
| **Platform-Adaptive UI (`UI-D1`) & Hardening `SEC-G2-M01..M02`** | `UI-D1`, `SEC-G2-M01`, `SEC-G2-M02` | `client/lib/{shared/ui,pages/chat,widgets/chat}/**`, `server/gateway/src/{app/router.rs,modules/reports}`, `deploy/nginx/**` |

---

# Phần IV — Kế Hoạch Kiểm Định Độc Lập Toàn Diện Giai Đoạn 4 (`WP-42` / Wave 5)

- **Giai đoạn kiểm định**: **Giai đoạn 4 (`GĐ4` — Sprint 7–8)** — Đóng Gói Thương Mại 5 Hệ Điều Hành, Cơ Sở Dữ Liệu Cục Bộ Mã Hóa `EncryptedPageVfs` (`ChaCha20-Poly1305`) & Truyền Lịch Sử LAN QR P2P, Mã Hóa Đầu Cuối Tùy Chọn `E2EE` (`X3DH` + `Double Ratchet` + `Sender Keys` + iOS NSE Spool), Vận Tải Lai `QUIC` (`quinn` `0-RTT` Anti-Replay) + `WSS` Fallback `<= 2s` + Smart Heartbeat, Scale Ngang Cụm `ClusterBroker` TCP + `ShardRouter` + `SingleflightCoalescer` (`500 -> 1`) + PITR WAL `RPO <= 15m` + Multi-Region SFU/TURN Failover `<= 30s` + Zero-PII Telemetry + `CLOSE_PRODUCER` (`LOW-G3-P3-01`) + Đóng Nợ Bảo Mật `SEC-G2-L01..L03` (`7 User Stories / 53 SP`: `US-030`..`US-033`, `US-043`..`US-045`)
- **Gói công việc**: `WP-42` (Wave 5 Vòng 1 `@ 6e6b4e4` → **Wave 4B.2 Tái Kiểm Định Độc Lập Vòng 2 `@ 7153e06`**) — Kiểm Định QA Độc Lập Giai Đoạn 4 & Multi-Node Cluster Load Test (`qa-wp42` / `agile-qa`)
- **Baseline mã nguồn**: Vòng 1 `main @ 6e6b4e4` → **Nghiệm thu Vòng 2 `main @ 7153e06`** (hợp nhất bản vá `f759c2f` cho `BUG-P4-001` & `BUG-P4-002`)
- **Đầu vào kiểm toán bảo mật**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-41` Vòng 2 @ `40aecfe` / `93d5aa9` đã đạt **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`**, đóng sạch `SEC-G4-M01`, `SEC-G4-M02`, `SEC-G4-L01`, `SEC-G4-L02` và `SEC-G2-L01..L03`)
- **Ngày cập nhật**: `2026-11-24`

## 10. Mục Tiêu & 3 Nhóm Kiểm Chứng Bắt Buộc Giai Đoạn 4 (`WP-42`)

1. **Nhóm 1 — Phân tích Tĩnh, Kiến trúc 5 Cổng, Khóa Hợp Đồng `48fa039..HEAD` & Cấu hình Hạ tầng**:
   - Xác minh `git diff --name-only 48fa039..HEAD` trên toàn bộ tệp hợp đồng đóng băng (`proto/v1`, `server/migrations`, `Cargo.toml`, `Cargo.lock`, `server/*/Cargo.toml`, `core-sdk/Cargo.toml`, `client/pubspec.{yaml,lock}`) bằng **`0`**.
   - Quét toàn bộ `git ls-files` xác nhận `0` tệp production/test/packaging `> 400` dòng (ngoại trừ mã tự sinh FRB/Protobuf và 2 script cổng `check-dependency-policy.{ps1,sh}`), `0` tệp `utils`/`helpers`, `0` inline `#[cfg(test)] mod tests {`, `CR = 0` (`100% LF`), và `0` phụ thuộc `openssl`/`openssl-sys`/`native-tls` trong `Cargo.lock`.
   - Chạy cả [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) (Windows) và Docker `bash scripts/check-dependency-policy.sh` (Linux) đạt `PASSED (0 violations)`.
   - Chạy `cargo fmt --all -- --check`, `SQLX_OFFLINE=true cargo clippy -j 1 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` (`0` warnings/errors trên 7 crate), `scripts/ci-cross-compile-5os.ps1`, và Docker `chat-flutter-sdk:local` (`flutter_rust_bridge_codegen generate` `FRB_DRIFT = 0`, `dart format --set-exit-if-changed`, `flutter analyze --fatal-infos --fatal-warnings`).
   - Kiểm chứng `docker compose -f deploy/docker-compose.yml config -q` (default, `--profile turn --profile app`, và fail-closed `--profile cluster` khi thiếu hoặc đặt sai `CLUSTER_SHARED_SECRET` `< 32` ký tự / chứa `CHANGE_ME`) cùng `bash -n deploy/backup/*.sh scripts/packaging/*.sh`.
2. **Nhóm 2 — Ma Trận Kiểm Thử Tự Động Toàn Workspace (`0%` Hồi Quy GĐ1–GĐ3 + Nghiệp Vụ & AppSec GĐ4)**:
   - Chạy tuần tự `-j 1`: `cargo test --workspace --lib --bins` (đủ 7 crate), `cargo test -p chat-sfu-node --tests` (gồm `rtp_sdp_fuzz_property_test` & `sfu_close_producer_and_region_test`), các bộ tích hợp `core-sdk` (`encrypted_db_and_transfer_test`, `e2ee_protocol_and_spool_test`, `quic_and_smart_heartbeat_test`, `sync_epoch_and_tombstone_test`, `mobile_battery_proxy_test`, và `--release fts_100k_benchmark_test` kiểm chứng `cold_start_ms <= 800 ms`, `P95 <= 30 ms` Desktop / `<= 50 ms` Gate).
   - Chạy trên Live PostgreSQL `18.7-alpine` + MinIO S3 (`TEST_REQUIRE_LIVE_DB=1`): `chat-sync-engine --tests -- --test-threads=1` và toàn bộ **`22/22` binaries** của `chat-gateway --tests -- --test-threads=1`.
   - Chạy Docker `flutter test --reporter expanded` (toàn bộ unit/widget + [phase4_e2ee_backup_and_packaging_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart)).
3. **Nhóm 3 — Multi-Node Cluster Live Load Test (`2` Node `chat-gateway.exe --release`) & Kiểm Toán Đóng Gói 5 OS / PITR Backup**:
   - Trong cùng một phiên thực thi có khối `try { ... } finally { ... }`: dựng CSDL PG18 tạm cô lập, nạp migrations & seed danh bạ Geo-Region, khởi chạy 2 tiến trình `chat-gateway.exe --release` (`gateway-1` & `gateway-2`) nối qua `ClusterBroker` TCP (`CLUSTER_ENABLED=true`, `CLUSTER_SHARED_SECRET >= 32` ký tự hợp lệ, `TELEMETRY_ENABLED=true`, `TURN_IP_BINDING_ENABLED=true`, `QUIC_ENABLED=true`), thực thi [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py) (`--singleflight-burst 500 --telemetry-batches 5 --concurrency 64`), đo đạc số liệu thật (`ws_fanout_ms <= 200 ms`, `singleflight_ok == 500/500`, `singleflight_p95_ms <= 200 ms`, `telemetry_rejected_pii == true`, `telemetry_accepted > 0`, `regions_discovered >= 1`, `turn_ip_bound == true`, `errors == []`), thu thập `/metrics` + `/admin/v1/{stats,cluster/status}`, quét 100% JSON log 2 node = `0` rò rỉ PII/secret, và thực thi dọn dẹp hậu kiểm bắt buộc (`remaining_gateway_procs = 0`, `DROP DATABASE ... WITH (FORCE)`, xóa sạch thư mục tạm & `__pycache__`).
   - Kiểm toán thực nghiệm `scripts/packaging/verify-package-budgets.{ps1,sh}` (trên cả mẫu đạt và mẫu vượt ngân sách), `package-*.{ps1,sh}`, iOS NSE Swift (`0` SQLite WAL, `< 24 MB` Jetsam), `.github/workflows/{ci.yml,release-5os.yml}`, `deploy/backup/{wal-archive-s3.sh,backup-persistent.sh}` (`RPO <= 15m` & AEAD `chat-admin-cli backup-seal/backup-open`).

## 11. Phạm Vi Giai Đoạn 4 & Tiêu Chí Đóng Cổng (`WP-42`)

| Nhóm Nghiệp vụ / Kỹ thuật | Phạm vi User Stories / Hạng mục | Thành phần Hệ thống Kiểm chứng |
| :--- | :--- | :--- |
| **Đóng gói Thương mại 5 OS & Ngân sách Kích thước** | `US-030`, `ADR-010`, `SEC-G4-L02` | `scripts/packaging/**`, `client/{windows/installer,macos/Runner,linux/packaging,android/app,ios}/**`, `.github/workflows/release-5os.yml` |
| **CSDL Cục Bộ Mã Hóa AEAD, LAN QR P2P & Low-Disk `< 50 MiB`** | `US-031`, `ADR-010` | `core-sdk/src/{storage/encrypted_vfs.rs,lan_transfer}`, `client/lib/{features/security,pages/settings}` |
| **E2EE Tùy Chọn (`X3DH` + `Double Ratchet` + `Sender Keys`), Backup Khóa & iOS NSE Spool** | `US-032`, `SEC-G4-M01`, `SEC-G4-L01` | `core-sdk/src/crypto`, `server/gateway/src/modules/e2ee`, `client/ios/NotificationServiceExtension/*.swift`, `client/lib/{features/e2ee,widgets/security}` |
| **QUIC `0-RTT` Anti-Replay, WSS Fallback `<= 2s` & Smart Heartbeat** | `US-033`, `ADR-010` | `core-sdk/src/transport/{quic_probe.rs,smart_heartbeat.rs}`, `server/gateway/src/quic` |
| **Scale Ngang `ClusterBroker`, `ShardRouter`, `Singleflight 500->1` & PITR `RPO <= 15m`** | `US-043`, `US-044`, `SEC-G4-M02` | `server/sync-engine/src/{cluster,coalescer}`, `server/admin-cli/src/backup_cmd.rs`, `deploy/{docker-compose.yml,backup/*.sh}`, `scripts/load-test/phase4_cluster_load_harness.py` |
| **Geo-Region SFU/TURN Failover `<= 30s`, Zero-PII Telemetry, `CLOSE_PRODUCER` & `SEC-G2-L01..L03`** | `US-045`, `LOW-G3-P3-01`, `SEC-G2-L01..L03` | `server/sfu-node/src/{region,room}`, `server/gateway/src/modules/{telemetry,calls}`, `core-sdk/src/telemetry` |

- **Điều kiện bắt buộc để đạt `[PASS - ĐẠT DoD]`**: Toàn bộ bộ kiểm thử tự động trên baseline chạy PASS `100%`, Multi-Node Cluster Load Test đạt 100% chỉ tiêu SLO, `0` lỗi mở ở mức `Critical (Sev-1)` hoặc `Major (Sev-2)`, `0` vi phạm kiến trúc/`CR = 0`, giữ nguyên `Zero Self-Fix` (cấm sửa mã nguồn sản xuất/test hiện hữu và cấm `git commit`). Nếu bất kỳ bài kiểm thử tự động hoặc AC cốt lõi nào thất bại trên baseline, bắt buộc lập hồ sơ lỗi tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) và đóng dấu **`[FAIL - CẦN SỬA LỖI]`**.
