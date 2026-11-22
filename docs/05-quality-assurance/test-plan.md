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
