# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 1 (`phase-1-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Giai đoạn**: Giai đoạn 1 (`GĐ1a` + `GĐ1b` — 23 User Stories, 103 SP + `user_blocks` `G1-D3`)
- **Gói công việc**: `WP-11` — Kiểm định Độc lập Toàn diện Giai đoạn 1
- **Người thực hiện**: `qa-wp11` (`agile-qa` — Senior QA Automation & AppSec Engineer)
- **Commit kiểm định**: `e2ecf54`
- **Ngày hoàn thành**: 2026-11-23
- **PHÁN QUYẾT CUỐI CÙNG**: **`[FAIL - CẦN SỬA LỖI]`**

---

## 1. Tóm Tắt Điều Hành (Executive Summary)

Qua kiểm định hộp đen, hộp trắng, đo tải thực tế và diễn tập vận hành trên dịch vụ sống (**PostgreSQL 18.7**, **MinIO/Silo S3**, **Nginx 1.30.7 TLS Edge**, **Rust 1.94**, **Flutter 3.41.5 / FRB v2**), nền tảng mã nguồn Giai đoạn 1 đạt chất lượng kỹ thuật rất cao ở kiến trúc VSA/FSD (`0` vi phạm trên 5 cổng kiến trúc, `0` cảnh báo Clippy nghiêm ngặt), bảo mật đa tầng (`0%` lộ PII, `0ms` cửa sổ mù thu hồi JWT trên cả WS & HTTP, chặn tuyệt đối race condition Quota 50 luồng & Image Bomb), đồng thời SQLite (`SQLITE_BUSY = 0`, Cold-start `22.16 ms`), chịu tải **2.000 kết nối WebSocket đồng thời (`0` lỗi)** chỉ với **`78.77 MiB` Peak Working Set** trên `chat-gateway` (`190.37 MiB` tổng cụm `gateway + postgres + nginx`), và `Graceful Shutdown` đạt **`0.00%` mất tin nhắn đã ACK**.

Tuy nhiên, quá trình đo thực nghiệm độc lập đã phát hiện **2 lỗi mức `Major` (`Sev-2`)** và **1 lỗi mức `Minor` (`Sev-3`)** vi phạm trực tiếp tiêu chí hoàn thành `US-015` AC#1 và `US-042` AC#2/#3:
1. **[`BUG-P1-001`](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) (`Sev-2 / Major` — `deploy/backup/restore-with-epoch-bump.sh`)**: Khôi phục tại chỗ (in-place) bằng `pg_restore --clean --if-exists --single-transaction` lên DB PostgreSQL 18 đã có phân vùng con `messages_*` bị lỗi `ERROR: cannot drop inherited constraint "messages_..._server_msg_id_created_at_key"`, làm rollback toàn bộ quá trình restore trước khi tăng `timeline_epoch + 1`. *(Khôi phục vào DB rỗng mới tạo thì PASS 100%).*
2. **[`BUG-P1-002`](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) (`Sev-2 / Major` — `core-sdk/src/storage/reader/search.rs`)**: Benchmark thực tế trên **100.000 tin nhắn tiếng Việt** ở chế độ `--release` ghi nhận độ trễ tìm kiếm FTS5 `vi_norm` **`P50 = 42.885 ms`, `P95 = 98.164 ms`, `P99 = 110.442 ms`**, vượt trần SLO bắt buộc **`P95 ≤ 30 ms` Desktop (`≤ 60 ms` Mobile)** do câu SQL tính `snippet(fts_messages, ...)` và `JOIN messages` trên toàn bộ hàng chục nghìn dòng khớp prefix `"term"*` trước khi cắt `LIMIT 50`.
3. **[`BUG-P1-003`](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) (`Sev-3 / Minor` — `deploy/backup/{backup-persistent,restore-with-epoch-bump}.sh`)**: Chưa gắn `trap` gửi cảnh báo Ops (`ALERT_WEBHOOK_URL` Sev-1/Sev-2) khi tác vụ backup hoặc restore thất bại theo `US-042` AC#3.

Theo quy tắc cổng chất lượng nghiêm ngặt, `qa-wp11` trả phán quyết **`[FAIL - CẦN SỬA LỖI]`** để các tác giả (`WP-04` và `WP-05`) khắc phục triệt để 3 lỗi trên trước khi nghiệm thu lại và chuyển sang `WP-12` (`Gate 3`).

---

## 2. Tổng Hợp Kết Quả Thực Thi Bộ Kiểm Thử (Sau Chỉnh Sửa Test Cuối Cùng)

| Hạng Mục / Bộ Kiểm Thử | Lệnh Thực Thi | Kết Quả | Chi Tiết |
| :--- | :--- | :---: | :--- |
| **Định dạng & Chính sách Kiến trúc (Win + Linux)** | `cargo fmt --all -- --check` + `check-dependency-policy.{ps1,sh}` | **PASS** | `0` lỗi định dạng; `0` vi phạm trên đủ 5 cổng VSA/FSD & trần `<= 400` dòng. |
| **Phân tích Tĩnh Nghiêm ngặt & SQLx Offline** | `cargo clippy ... -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` + `SQLX_OFFLINE=true cargo check` | **PASS** | `0` cảnh báo, `0` lỗi trên toàn bộ workspace & tất cả bài test mới. |
| **Biên dịch Chéo 5 OS (`G1-D4`)** | `ci-cross-compile-5os.ps1` (Win) + `ci-cross-compile-5os.sh x86_64-unknown-linux-gnu` (Docker) + rà soát `ci.yml` | **PASS** | `windows-msvc` & `linux-gnu` biên dịch xanh thực tế; `ci.yml` phủ đủ 5 target OS. |
| **Rust Unit Tests & Doc Tests** | `cargo test --workspace --lib --bins` + `cargo test --workspace --doc` | **PASS** | **`172/172` passed** (`admin-cli`: 3, `common`: 16, `gateway`: 72, `proto`: 2, `sync-engine`: 25, `core-sdk`: 54); Doc-tests: `0` lỗi. |
| **Rust Live Integration & Security Tests** | `TEST_REQUIRE_LIVE_DB=1 cargo test` (`gateway`, `sync-engine`, `core-sdk/sync_epoch_and_tombstone_test`) | **PASS** | **`18/18` passed** trên PostgreSQL 18.7 & MinIO S3 sống (`auth`: 1, `conversations`: 2, `load_and_drain`: 2, `media_security_zero_pii`: 1, `media`: 2, `ops`: 1, `security_and_quota`: 3, `sync`: 1, `partition_ttl_idempotency`: 2, `ttl_drop_tombstone`: 1, `sync_epoch_tombstone`: 2). |
| **Benchmark FTS5 100k Tiếng Việt (`--release`)** | `cargo test --release -p core-sdk --test fts_100k_benchmark_test` | **FAIL** | Cold-start `22.16 ms` (`PASS`), `vi_norm` & edge cases (`PASS`), nhưng **`fts_p95_ms = 98.164 ms > 30 ms`** (`BUG-P1-002` — giữ làm Red Test tái lập tự động). |
| **Flutter / FRB v2 Codegen, Analyze & E2E Tests** | Docker `chat-flutter-sdk:local`: `flutter_rust_bridge_codegen generate && git diff --exit-code` + `dart format` + `flutter analyze --fatal-infos --fatal-warnings` + `flutter test` | **PASS** | `0` dòng lệch codegen, `66` file đúng chuẩn format, `No issues found!`, **`30/30` tests passed** (bao gồm slice E2E mới [phase1_e2e_flow_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase1_e2e_flow_test.dart)). |
| **Nginx Edge TLS & Cô lập `/metrics`** | `docker exec chat-videocall-nginx-1 nginx -t` + `curl -sk https://chat.local:9443/metrics` | **PASS** | `nginx -t` hợp lệ; truy cập công khai `/metrics` bị chặn **`403 Forbidden`** (cổng HTTP public Gateway trả `404`, cổng loopback nội bộ `:19091/metrics` trả `200 OK`). |
| **Diễn tập Backup Mã hóa & Restore Epoch Bump** | `backup-persistent.sh` + `restore-with-epoch-bump.sh` trên PG 18.7 | **FAIL** | Backup AES-256-CBC + SHA-256, `--dry-run` và restore vào DB trống đều `PASS` (`epoch 1 → 2`); **restore tại chỗ trên DB có phân vùng con lỗi `cannot drop inherited constraint`** (`BUG-P1-001`) & thiếu webhook cảnh báo (`BUG-P1-003`). |

---

## 3. Bảng Số Liệu Đo Đạc Thực Tế (Benchmarks, Concurrency, Security & Load)

> [!IMPORTANT]
> **Bối cảnh môi trường đo trung thực (Không suy diễn)**: Toàn bộ phép đo dưới đây thực thi trực tiếp trên máy chủ thử nghiệm **Windows 11 x86_64 + Docker Desktop (WSL2 Hyper-V `ext4.vhdx`)**:
> - `chat-gateway.exe` (`--release`) và `core-sdk` (`--release`) chạy native trên Windows 11.
> - `postgres:18.7-alpine`, `pgsty/silo` (MinIO S3) và `nginx:1.30.7-alpine` chạy trong container Linux Docker Desktop nối qua cầu mạng `127.0.0.1` + đĩa ảo hóa `ext4.vhdx` (nơi mỗi lệnh `fdatasync` WAL của PostgreSQL tốn `50–250 ms` theo log checkpoint thực tế của Postgres, cao hơn nhiều so với ổ NVMe Linux vật lý `< 1 ms`).

| Chỉ Số Đo Lường | Ngưỡng Mục Tiêu (SLO) | Kết Quả Đo Thực Tế | Trạng Thái |
| :--- | :--- | :--- | :---: |
| **SQLite 5.000 Batched Writes + 4 Concurrent Readers** | `SQLITE_BUSY = 0` | **`0` lỗi `SQLITE_BUSY`** | **PASS** |
| **SQLite Cold-Start (DB 100.000 tin, 20 phòng)** | `≤ 800 ms` Desktop | **`22.16 ms`** (`--release`) / `44.74 ms` (`debug`) | **PASS** |
| **SQLite FTS5 `vi_norm` 100.000 Tin Tiếng Việt (120 truy vấn)** | `P95 ≤ 30 ms` Desktop | `--release`: `P50 = 42.885 ms`, **`P95 = 98.164 ms`**, `P99 = 110.442 ms` (`debug`: `P95 = 270.103 ms`) | **FAIL** *(`BUG-P1-002`)* |
| **FTS5 Truy vấn Toàn Ký Tự Đặc Biệt (`"*** --- ???"`)** | Trả `Ok(vec![])` tức thì | **`< 0.10 ms`** (`Ok(vec![])`, ngắt sớm trong Rust không chạm SQLite) | **PASS** |
| **PostgreSQL 18 `DETACH PARTITION CONCURRENTLY` + `DROP`** | `< 50 ms`, `0` khóa ghi, phòng im lặng > 30d trả `UP_TO_DATE` | Tổng `drop_ms = 35.644 ms` (riêng `DETACH CONCURRENTLY = 9.645 ms`); phòng im lặng trả **`UP_TO_DATE`** (`0` báo động giả) | **PASS** |
| **Độ Trễ Thu Hồi Thiết Bị (`DELETE /devices/{id}` → WS & HTTP)** | WS `ForceLogout ≤ 3.000 ms`, HTTP `401` tức thì | WS `ForceLogout = 115.07 ms`; HTTP trả ngay **`401 SESSION_REVOKED`** (`0 ms` cửa sổ mù) | **PASS** |
| **50 Request Song Song `POST /api/v1/media/presign-upload` (`10 MB`/req)** | Trần cứng `≤ 100 MiB/ngày/user` (`104.857.600 B`) | **`10 × 201 Created` + `40 × 429 QUOTA_EXCEEDED`**, `used_bytes = 100.000.000 B` (`0` vượt trần) | **PASS** |
| **Quét Nhật Ký JSON (`Zero-PII Log Scanner`)** | `0%` lộ mật khẩu, token, nội dung tin, email đầy đủ | **`0` vi phạm (`0%` PII)** | **PASS** |
| **Tải `ws_load_harness.py` (`2.000` WS đồng thời, `15s`)** | `2.000` WS, `100–150 frame/s`, `/healthz < 50 ms` | **`connected = 2000/2000`, `connect_failures = 0`, `frames_sent = 3199` (`~213 frame/s`), `send_failures = 0`**, `/healthz = 11.30 ms` | **PASS** |
| **RAM `chat-gateway` (`--release`) Khi Nhàn Rỗi → Đỉnh `2.000` WS** | Gọn nhẹ cho VPS 2 GB | Idle: **`19.23 MiB`** Working Set (`2.77 MiB` Private) → Peak @ 2.000 WS: **`78.77 MiB`** Working Set (`62.72 MiB` Private) | **PASS** |
| **Tổng RAM Các Thành Phần Hạ Tầng Sống Dưới Tải** | Tổng Peak RSS toàn VPS `≤ 1.400 MB` | `chat-gateway` (`78.77 MiB`) + `postgres:18.7` (`82.64 MiB`) + `nginx:1.30.7` (`28.96 MiB`) = **`190.37 MiB`** *(cộng cả `minio` local = `293.77 MiB`)* | **PASS** |
| **Độ Trễ E2E Tin Nhắn 1-1 & `Graceful Shutdown` Đang Gửi Tin** | `0%` mất tin đã ACK; P95 `≤ 150 ms` trên VPS Linux thật | **`60/60` tin đã ACK lưu trong PG18 (`0.00%` mất tin)**, `/readyz → 503`, `ServerDraining(1000..15000 ms)`. Độ trễ qua cầu TCP Windows↔WSL2 + `ext4.vhdx` `fdatasync` (`debug`): `P50 = 136.47 ms`, `P95 = 265.73 ms` *(xem `OBS-P1-004`)* | **PASS** |

---

## 4. Báo Cáo Kiểm Toán Phụ Thuộc (`Cargo.lock` & `cargo audit`)

- **Trạng thái công cụ `cargo-audit`**: Binary `cargo-audit` hiện chưa được cài đặt sẵn trên máy Windows host offline (`CARGO_NET_OFFLINE=true`). Tuân thủ nguyên tắc trung thực tuyệt đối, QA không giả lập đầu ra `cargo audit` mà thực hiện kiểm toán trực tiếp toàn bộ **`527` gói khóa trong [Cargo.lock](file:///D:/Project/Idea/chat_videocall/Cargo.lock)** và `cargo tree --duplicates`:
  - **`0` phụ thuộc C TLS bị cấm**: `openssl = 0`, `openssl-sys = 0`, `native-tls = 0` (dùng thuần `rustls 0.23.46` + `ring 0.17.14` + `aws-lc-rs 1.19.0`).
  - **`0` trùng lặp trình điều khiển SQLite**: Duy nhất `1` bản `rusqlite 0.43.0` (`libsqlite3-sys 0.40.0` bundled FTS5), `r2d2 = 0`.
  - **Các crate cốt lõi ở phiên bản mới, ổn định**: `axum 0.8.9`, `tokio 1.54.1`, `sqlx 0.9.1`, `argon2 0.6.0`, `moka 0.12.16`, `arc-swap 1.9.5`, `prost 0.14.6`, `zstd 0.14.4`, `image 0.25.10`.
  - **Ghi chú duy nhất (`OBS-P1-001`)**: `jsonwebtoken 11.1.0` kéo theo crate bắc cầu `rsa 0.9.10` (`RUSTSEC-2023-0071`), nhưng đường dẫn mã RSA **hoàn toàn không thể được gọi tới (`0%` reachable)** do `Ed25519JwtCodec` khóa cứng duy nhất `Algorithm::EdDSA`.

---

## 5. Danh Sách Các Tệp Kiểm Thử & Tài Liệu Đã Bàn Giao Trong `WP-11`

### 5.1. Bộ Tài Liệu Đảm Bảo Chất Lượng (`docs/05-quality-assurance/`)
1. [test-plan.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-plan.md)
2. [test-cases.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-cases.md)
3. [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md)
4. [dod-verification.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/dod-verification.md)
5. [phase-1-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/phase-1-qa-report.md)

### 5.2. Các Lát Cắt Kiểm Thử Tự Động Bổ Sung (`<= 400` dòng/file)
1. [security_and_quota_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/security_and_quota_test.rs) (`338` dòng) — Thu hồi thiết bị chặn đồng thời WS/HTTP, lũ đăng nhập Argon2id `Semaphore(2)` & khóa lũy tiến, 50 request `presign-upload` Atomic Quota.
2. [media_security_and_zero_pii_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/media_security_and_zero_pii_test.rs) (`207` dòng) — Chặn Image Bomb `> 8192×8192`, Thumbnail `> 1024×1024`, HTML-in-PNG Magic Bytes trên MinIO thật & quét Zero-PII JSON logs.
3. [load_and_drain_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/load_and_drain_test.rs) (`360` dòng) — Đo độ trễ E2E tin nhắn 1-1 qua WS, Slow-Consumer vứt `TypingIndicator` / trả bộ đệm về `0` & Graceful Shutdown `0%` mất tin đã ACK.
4. [partition_ttl_and_idempotency_test.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/tests/partition_ttl_and_idempotency_test.rs) (`239` dòng) — Idempotency `client_msg_id` xuyên nửa đêm `00:00 UTC` trên phân vùng PG18 & phục hồi `TIMELINE_EPOCH_RESET` sau tăng epoch.
5. [ttl_drop_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/tests/ttl_drop_and_tombstone_test.rs) (`311` dòng) — `DETACH PARTITION CONCURRENTLY` + `DROP TABLE` `< 50 ms`, phòng im lặng > 30 ngày trả `UP_TO_DATE` & giữ bền vững `RevocationTombstone`.
6. [fts_100k_benchmark_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/fts_100k_benchmark_test.rs) (`262` dòng) — Benchmark 100.000 tin tiếng Việt (`đ/Đ ↔ d`, `"*** --- ???"`), Cold-start & P95 FTS5 (Red Test bắt trực tiếp `BUG-P1-002`).
7. [sync_epoch_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/sync_epoch_and_tombstone_test.rs) (`378` dòng) — Catch-up offline `edited_messages` + `removed_conversation_ids` + `RevocationTombstone` xóa sạch FTS5 sau TTL & `TIMELINE_EPOCH_RESET` + `chk_messages_marker_seq`.
8. [phase1_e2e_flow_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase1_e2e_flow_test.dart) (`189` dòng) — Kiểm thử tích hợp E2E Flutter Riverpod từ màn hình Login → Danh sách phòng → Gửi tin Optimistic UI → Sửa/Thu hồi → Banner `SYNC_GAP_EXPIRED` & `TIMELINE_EPOCH_RESET`.
*(Kèm nâng cấp cấu hình pool của [common/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/common/mod.rs) lên đúng `max_connections(20)` chuẩn production).*

---

## 6. Yêu Cầu Hành Động Trước Khi Nghiệm Thu Lại (`Action Items for Remediation`)

Để chuyển phán quyết từ **`[FAIL - CẦN SỬA LỖI]`** sang **`[PASS - ĐẠT DoD]`** và mở cổng `WP-12`:
1. **`WP-04` (`core-sdk` — Khắc phục [`BUG-P1-002`](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md))**: Tối ưu truy vấn trong `core-sdk/src/storage/reader/search.rs` (và `fts_messages` nếu cần thêm cột `conversation_id UNINDEXED`) theo mô hình 2 pha — cắt `ORDER BY rank LIMIT` bên trong `fts_messages` trước, chỉ `JOIN messages` và gọi `snippet()` cho đúng `LIMIT` dòng đầu ra để `cargo test --release -p core-sdk --test fts_100k_benchmark_test` đạt **`P95 ≤ 30.0 ms`** xanh hoàn toàn.
2. **`WP-05` (`deploy/backup/` — Khắc phục [`BUG-P1-001`](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) & [`BUG-P1-003`](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md))**:
   - Sửa `deploy/backup/restore-with-epoch-bump.sh` để khôi phục tại chỗ trên DB PostgreSQL 18 đã có phân vùng `messages_*` chạy thành công 100% không vướng lỗi `cannot drop inherited constraint`, sau đó chạy trọn vẹn bước tăng `timeline_epoch + 1`.
   - Bổ sung `trap` bắn cảnh báo lỗi Zero-PII qua `ALERT_WEBHOOK_URL` (`Sev-1`/`Sev-2`) cho cả `backup-persistent.sh` và `restore-with-epoch-bump.sh` đúng `US-042` AC#3.
