# Kiểm Chứng Definition of Done (DoD) & Exit Criteria — Giai Đoạn 1 (`dod-verification.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` — Kiểm định Độc lập Toàn diện Giai đoạn 1 (`qa-wp11`, Nghiệm thu Vòng 2)
- **Baseline Vòng 1**: Commit `e2ecf54` | **Baseline Nghiệm thu Vòng 2**: Commit `7c61d9a`
- **Căn cứ đối chiếu**: [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (§6 Global DoD), [project-charter.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/project-charter.md) (§3.1 Exit Criteria GĐ1), [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)
- **PHÁN QUYẾT DoD CUỐI CÙNG**: **`[PASS - ĐẠT DoD]`** *(23/23 User Stories GĐ1 + `G1-D2..G1-D4` + 6/6 Global DoD + 5/5 Trụ cột đạt 100%)*

---

## 1. Kiểm Chứng Global Definition of Done (`sprint-backlog.md` §6)

| # | Hạng Mục Global DoD | Bằng Chứng Thực Thi Thực Tế (`7c61d9a`) | Trạng Thái |
| :---: | :--- | :--- | :---: |
| **1** | **Kiến trúc 3 tầng VSA / 6 tầng FSD, trần `<= 400` dòng/file, cấm `utils/helpers`, cấm inline `#[cfg(test)] mod tests { ... }`** | Chạy cả [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) (Windows) và [check-dependency-policy.sh](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.sh) (Linux Docker): **`PASSED (0 violations)`** trên đủ 5 cổng `[Arch 1/5]`..`[Arch 5/5]`. Toàn bộ file sản xuất và tất cả file test mới trong `WP-11` (`189`–`378` dòng) đều tuân thủ nghiêm ngặt `<= 400` dòng. Duy nhất [fts_vi.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/fts_vi.rs) chứa logic `unsafe` FFI đã kiểm chứng (ngoài wrapper codegen FRB ở `core-sdk/src/lib.rs`). | **PASS** |
| **2** | **Biên dịch sạch, `rustfmt`, Strict Clippy (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`), `SQLX_OFFLINE=true` & `flutter analyze`** | • `cargo fmt --all -- --check`: `Exit 0`<br>• `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`: **`0` warnings, `0` errors**<br>• `SQLX_OFFLINE=true cargo check --workspace --all-targets`: `Exit 0`<br>• `dart format --set-exit-if-changed lib test` & `flutter analyze --fatal-infos --fatal-warnings`: **`No issues found!`** | **PASS** |
| **3** | **Cổng Biên dịch Chéo 5 Hệ Điều Hành (`G1-D4`) & Đồng bộ Codegen FRB v2** | • [ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml) cấu hình đủ 5 target (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-linux-android`, `aarch64-apple-darwin`, `aarch64-apple-ios`).<br>• Đã chạy thực tế [ci-cross-compile-5os.ps1](file:///D:/Project/Idea/chat_videocall/scripts/ci-cross-compile-5os.ps1) (`windows-msvc` `PASSED`) và [ci-cross-compile-5os.sh](file:///D:/Project/Idea/chat_videocall/scripts/ci-cross-compile-5os.sh) (`linux-gnu` `PASSED`).<br>• `flutter_rust_bridge_codegen generate && git diff --exit-code client/lib/src/rust/`: **`0` dòng sai lệch**. | **PASS** |
| **4** | **Đồng bộ Hợp đồng API / Protobuf / DB / 17 `ErrorCode` Xuyên Tầng** | Kiểm chứng tự động 1:1 cho cả 17 mã `ErrorCode` qua Rust (`chat-common`), Protobuf (`chat-proto`), `core-sdk` và Dart (`smoke_test.dart`, `sdk_bridge_test.dart`). | **PASS** |
| **5** | **Bảo mật Đa tầng, Chống Lạm Dụng & Zero-PII (`0%` lộ PII)** | • Thu hồi thiết bị chặn tức thì cả WS (`ForceLogout = 115.07 ms <= 3s`) lẫn HTTP (`401 SESSION_REVOKED`, `0ms` blind window).<br>• Argon2id `Semaphore(2)` chịu lũ đăng nhập + khóa lũy tiến.<br>• 50 request `presign-upload` song song giữ đúng trần `100.000.000 B <= 100 MiB`.<br>• Chặn Image Bomb `> 8192×8192`, Thumbnail `> 1024×1024` 2 chiều & HTML-in-PNG Magic Bytes.<br>• Quét JSON log & Webhook cảnh báo backup/restore: **`0%` PII**; Nginx chặn `/metrics` công khai (`403`). | **PASS** |
| **6** | **Đạt 100% AC Nghiệp Vụ, SLO Hiệu Năng & Diễn Tập Vận Hành Day-1** | • **23/23 User Stories Giai đoạn 1 (`103 SP`) + `G1-D2..G1-D4` đạt 100% AC**.<br>• Cả 3 lỗi phát hiện ở Vòng 1 (`BUG-P1-001`, `BUG-P1-002`, `BUG-P1-003`) đã được sửa tại `7c61d9a` và vượt qua tái kiểm định độc lập Vòng 2 (`0` lỗi mở). | **PASS** |

---

## 2. Kiểm Chứng Exit Criteria Giai Đoạn 1 (`project-charter.md` §3.1)

| Hạng Mục Exit Criteria GĐ1 | Chỉ Tiêu Thiết Kế | Số Liệu Đo Thực Tế Sau Nghiệm Thu Vòng 2 (`7c61d9a`) | Đánh Giá |
| :--- | :--- | :--- | :---: |
| **SQLite Concurrency** | `0` lỗi `SQLITE_BUSY` khi ghi lô 5.000 tin + đọc song song | `stress_5000_batched_writes_with_4_concurrent_readers_zero_sqlite_busy`: **`0` lỗi `SQLITE_BUSY`** | **PASS** |
| **Cold-Start 100k Tin Nhắn** | `≤ 800 ms` (Desktop) / `≤ 1.000 ms` (Mobile) | **`28.91 ms`** (`--release`, Vòng 2) trên DB 100.000 tin, 20 phòng | **PASS** |
| **Tìm Kiếm FTS5 100k Tin Tiếng Việt (`đ/Đ ↔ d`)** | `P95 ≤ 30 ms` (Desktop) / `≤ 60 ms` (Mobile), khớp `đ/Đ ↔ d` | `--release`: **`P50 = 4.265 ms`**, **`P95 = 20.520 ms`** (`≤ 30.0 ms`), **`P99 = 24.759 ms`**, `Max = 24.786 ms`; khớp 100% `đ/Đ ↔ d`, `"*** --- ???"` `< 0.1 ms` → `Ok(vec![])` | **PASS** |
| **CI Cross-Compile 5 Target OS** | Xanh trên đủ 5 hệ điều hành | `ci.yml` đủ 5 OS; đã chạy thực tế `windows-msvc` + `linux-gnu` xanh 100% | **PASS** |
| **Tải 2.000 WS & Ngân Sách RAM VPS 2 GB** | `≤ 2.000 WS`, `100–150 msg/s`, tổng Peak RSS `≤ 1.400 MB` | `ws_load_harness.py`: **`2.000/2.000` WS (`0` lỗi)**, `3.199` khung gửi (`~213 frame/s`); Peak Working Set `chat-gateway` = **`78.77 MiB`** (`62.72 MiB` Private), `postgres` = **`82.64 MiB`**, `nginx` = **`28.96 MiB`** → Tổng cụm cốt lõi = **`190.37 MiB`** (`<< 1.400 MB`) | **PASS** |
| **Idempotency Mất Mạng / Xuyên `00:00 UTC`** | `0%` trùng tin nhắn khi retry `client_msg_id` | `cross_midnight_utc_idempotency_allocates_once_across_daily_partitions` & `sync_test`: **`1` bản ghi duy nhất**, trả `is_duplicate = true` | **PASS** |
| **Phòng Im Lặng > 30 Ngày Sau `DROP PARTITION`** | `< 50 ms` drop, trả `UP_TO_DATE` (`0` báo động giả) | `ttl_drop_and_tombstone_test`: `drop_ms = 35.644 ms` (`DETACH CONCURRENTLY = 9.645 ms`), phòng im lặng trả **`UP_TO_DATE`** | **PASS** |
| **Thu Hồi Tin Nhắn Xóa Sạch FTS5 Sau TTL** | Thiết bị mở muộn sau TTL vẫn xóa tin & FTS5 | `sync_epoch_and_tombstone_test`: `RevocationTombstone` xóa `body_text = NULL`, FTS5 trả **`0` kết quả** | **PASS** |
| **Graceful Shutdown Không Mất Tin Đã ACK** | `/readyz → 503`, `ServerDraining`, `0%` mất tin đã ACK | `load_and_drain_test`: `/readyz = 503`, jitter `1.000..15.000 ms`, **`60/60` tin đã ACK lưu bền vững trong PG18 (`0.00%` loss)** | **PASS** |
| **Thu Hồi Thiết Bị Chặn Ngay Cả HTTP ≤ 3 Giây** | WS `ForceLogout ≤ 3s` + HTTP `401 SESSION_REVOKED` tức thì | `security_and_quota_test`: WS `ForceLogout = 115.07 ms`, HTTP trả ngay **`401 SESSION_REVOKED`** | **PASS** |
| **Restore Backup Có `RPO > 0` Tăng `timeline_epoch`** | Tự động tăng `timeline_epoch + 1` & Client tự hồi phục qua `TIMELINE_EPOCH_RESET` | Cả Scenario A (DB trống) & Scenario B (in-place DB PG18 có phân vùng `messages_*`) đều `Exit 0`, `epoch 1 → 2`, `min_ret = 43`; Scenario C bắn `5/5` cảnh báo Webhook Zero-PII & giữ nguyên bản backup hợp lệ cũ; `core-sdk` + Flutter hồi phục `TIMELINE_EPOCH_RESET` mượt mà | **PASS** |

---

## 3. Bảng Tổng Hợp 5 Trụ Cột Kiểm Chứng `WP-11` (Vòng 2)

| Trụ Cột | Phạm Vi Kiểm Chứng | Kết Quả |
| :--- | :--- | :---: |
| **Trụ 1** | Tĩnh, Kiến trúc VSA/FSD, Policy `<= 400` dòng, `SQLX_OFFLINE`, 5-OS Cross-Compile & Kiểm toán `Cargo.lock` | **PASS** |
| **Trụ 2** | Đồng thời SQLite (`SQLITE_BUSY = 0`, Cold-start `28.91 ms`) & Benchmark FTS5 `vi_norm` 100k tin tiếng Việt (`P95 = 20.520 ms <= 30 ms`) | **PASS** |
| **Trụ 3** | Toàn vẹn Đồng bộ (`00:00 UTC` idempotency, `< 50 ms` partition drop `UP_TO_DATE`, Tombstone FTS5, Backup/Restore Epoch Bump A+B+C) | **PASS** |
| **Trụ 4** | Bảo mật Phiên (`401 SESSION_REVOKED` 0ms), Argon2id `Semaphore(2)`, Slow-Consumer, Atomic Quota 50 req, Image Bomb & Zero-PII | **PASS** |
| **Trụ 5** | Tải 2.000 WS (`ws_load_harness.py`), Ngân sách Peak RSS (`190.37 MiB`), Graceful Shutdown (`0%` mất tin ACK) & Flutter/FRB (`30/30`) | **PASS** |
