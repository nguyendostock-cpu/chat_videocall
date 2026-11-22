# Báo Cáo Lỗi & Quan Sát Kỹ Thuật — Giai Đoạn 1 (`bug-reports.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` / Wave 4.6 — Tái Kiểm Định Độc Lập Vòng 4 Sau Kiểm Toán Gate 3 (`qa-reverify` / `agile-qa`)
- **Baseline Vòng 1**: `e2ecf54` | **Vòng 2**: `7c61d9a` | **Vòng 3**: `cc01ae7` | **Nghiệm thu Vòng 4**: `036b579`
- **Ngày cập nhật**: 2026-11-23

---

## 1. Tổng Hợp Thống Kê Lỗi Sau Tái Kiểm Định Vòng 4 (Defect Summary @ `036b579`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | **3** (`BLK-G3-01`, `BLK-G3-02`, `BUG-P1-005`) | Toàn bộ `2.968/2.968` tin dưới tải thật `2.000` WS xác thực @ `150 msg/s` được ACK & lưu bền vững (`error_frames = 0`, `Peak RAM = 382,43 MiB <= 420 MiB`). |
| **Major (`Sev-2` / High)** | **0** | **7** (`BUG-P1-001`, `BUG-P1-002`, `BUG-P1-004`, `HRK-G3-01..04`) | Strict Clippy (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`) đạt `0` cảnh báo, `0` lỗi trên toàn 6 crate. |
| **Minor (`Sev-3` / Medium)** | **0** | **4** (`BUG-P1-003`, `MED-G3-01..03`) | Đồng bộ `rollback-plan.md`, `map_sqlx_error` (`503`), WS client keepalive `Ping` + watchdog, và cảnh báo Webhook Zero-PII. |
| **Cosmetic / Observation (`Sev-4` / Info)** | **0** *(2 quan sát Non-Blocking)* | **2** (`OBS-P1-003`, `OBS-P1-004` → đã giải quyết ở `MED-G3-02` & `BUG-P1-005`) | Còn `OBS-P1-001` (`rsa` unreachable do khóa cứng `EdDSA`) & `OBS-P1-002` (`encrypted-db` stub Phase 4) đã được `agile-critic` xác nhận hợp lệ (`LOW-G3-01`). |
| **TỔNG LỖI MỞ (`OPEN DEFECTS`)** | **0** | **14** | **Phán quyết Vòng 4 (`036b579`): `[PASS - ĐẠT DoD]` — `0` lỗi mở, đủ điều kiện trình duyệt đóng cổng Gate 3 Giai đoạn 1.** |

---

## 2. Hồ Sơ Các Lỗi Phát Hiện Ở Vòng 3 Đã Khắc Phục & Nghiệm Thu Tại Vòng 4 (`VERIFIED / CLOSED`)

### `BUG-P1-004` — `[Sev-2 / Major]` Hồi quy cổng phân tích tĩnh Strict Clippy: `handle_live_message_deliver` vượt trần `clippy::cognitive_complexity` (`20/15`)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 3 `cc01ae7` → Khắc phục & Nghiệm thu độc lập tại Vòng 4 `036b579`)*
- **Thành phần**: [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L246-L276)
- **Tóm tắt lỗi Vòng 3**: Hàm `handle_live_message_deliver` mở rộng macro `tracing::warn!` trực tiếp trong nhiều nhánh `async`, khiến `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` báo lỗi `cognitive_complexity (20/15)`.
- **Giải pháp đã áp dụng (`036b579`)**: Tách hàm chuyên biệt `fill_detected_live_gap` và tái sử dụng helper đồng bộ `log_live_err` mà hoàn toàn không dùng `#[allow(clippy::cognitive_complexity)]`.
- **Bằng chứng tái kiểm định độc lập Vòng 4 (`qa-reverify`)**:
  - `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` → **`Exit 0` (`0` warnings, `0` errors trên toàn bộ 6 crate)**.
  - `cargo test -p core-sdk --lib` → **`66/66` passed**.

---

### `BUG-P1-005` — `[Sev-1 / Blocker]` Nghẽn `PgPool(20)` trên đường nóng `SendMessage` dưới tải thật `2.000` WS xác thực @ `150 msg/s` (`HRK-G3-04`)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 3 `cc01ae7` → Khắc phục & Nghiệm thu độc lập tại Vòng 4 `036b579`)*
- **Thành phần**:
  - [send_access_repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/conversations/repo/send_access_repo.rs) (`check_send_permission`, `list_member_ids`)
  - [batch_writer.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo/batch_writer.rs) & [batch_sql.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo/batch_sql.rs) (`PgSeqStore` 4-shard micro-batched atomic CTE)
  - [handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L23-L108) (`spawn_post_commit_fanout` + `fanout_semaphore(8)` + `hub.track_in_flight()`)
  - [ws_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py#L234-L382) (`LoadBarrier` + steady-rate pacing)
- **Tóm tắt lỗi Vòng 3**: Dưới tải thật `2.000` WS xác thực @ `150 msg/s` (`DB_MAX_CONNECTIONS=20`), mỗi lệnh `SendMessage` thực hiện 4–5 lượt mượn pool / 15 SQL RTT / 2 WAL commits (gồm cả `get_detail` kéo 100 hồ sơ `JOIN users`), làm cạn pool sau `5s` (`1.513/3.002` lỗi `SERVICE_UNAVAILABLE`, `p99 = 9.072,87 ms`).
- **Giải pháp đã áp dụng (`036b579`, giữ nguyên `DB_MAX_CONNECTIONS = 20`)**:
  1. Thay `get_detail` trên đường gửi bằng `check_send_permission` **1-RTT không mở transaction, không `JOIN users`** (kiểm tra đồng thời tư cách thành viên và chặn hai chiều `DIRECT`).
  2. Hiện thực bộ ghi lô vi mô 4 phân mảnh (`PG_SEQ_SHARDS = 4`, `MAX_BATCH_SIZE = 64`) trong `PgSeqStore`: gom các yêu cầu đồng thời, khóa `conversations` theo thứ tự `id ASC` chống deadlock, thực thi **1 câu CTE nguyên tử** (`ROW_NUMBER() OVER (PARTITION BY conversation_id ORDER BY ord)`) vừa kiểm tra idempotency, cấp `seq_id` không hở, ghi `messages` phân vùng, vừa tiến con trỏ `conversation_members.last_read_seq_id` của người gửi trong **1 lần `COMMIT` duy nhất** (tối đa chỉ dùng 4/20 kết nối pool cho toàn bộ luồng ghi).
  3. Chuyển `fanout_committed_message` sang hậu COMMIT bất đồng bộ có giới hạn (`Semaphore(8)`) và gắn `hub.track_in_flight()` để bảo toàn `0%` mất tin khi Graceful Shutdown; đồng thời bổ sung `LoadBarrier` + giãn nhịp đều trong `ws_load_harness.py`.
- **Bằng chứng tái kiểm định độc lập Vòng 4 (`qa-reverify`)**:
  1. **Tải chính `2.000` WS xác thực @ `150 msg/s` trong `20s` (`chat_videocall_qa_2k`, `DB_MAX_CONNECTIONS=20`) — PASS (`exit_code = 0`)**:
     - `connected = 2000`, **`authenticated = 2000`**, `/metrics`: **`ws_active_connections = 2000`**, **`ws_sessions_authenticated_total = 2000`**.
     - **`frames_sent = 2968`**, **`acks_received = 2968` (`100,00%`)**, `SELECT COUNT(*) FROM messages;` = **`2968` (`100,00%` khớp tuyệt đối)**, `send_failures = 0`, **`error_frames = 0`**, **`close_1008 = 0`**, **`early_closes = 0`**.
     - **RAM `chat-gateway.exe` (`--release`)**: Idle `11,79 MiB` Working Set (`2,59 MiB` Private) → **Đỉnh tải = `382,43 MiB` Working Set (`373,65 MiB` Private `<= 420 MiB`)**; `global_ws_send_buffer_bytes` đỉnh = `5.771 B` (`~5,6 KiB << 64 MiB`).
     - **Độ trễ RTT qua cầu TCP Windows 11 ↔ WSL2 Docker NAT + `ext4.vhdx` `fdatasync` + fanout 7.500 gói/giây**: `p50 = 295,00 ms`, `p95 = 529,93 ms`, `p99 = 642,70 ms`, `max = 1.001,82 ms` (**nhanh hơn `14,1×` ở `p99`** so với Vòng 3 và giảm từ `1.513` lỗi xuống **`0` lỗi**).
  2. **Thăm dò `100` WS xác thực @ `100 msg/s` trong `10s` — PASS (`exit_code = 0`)**:
     `frames_sent = 999`, **`acks_received = 999` (`100%`)**, `error_frames = 0`, **`rtt_ms(p50 = 59,52, p95 = 181,13, p99 = 249,62, max = 311,51)`**; tổng bản ghi PG xuyên 2 bài = `3.967` (`2968 + 999`).
  3. **Kiểm thử đồng thời `concurrent_batch_allocation_200_msgs_and_retries_across_4_rooms_on_pg_pool_20`**: **PASS** (`seq_id` `1..=50` liên tục mỗi phòng, `0` lỗi, idempotency chuẩn).

---

## 3. Tổng Hợp Các Hạng Mục Đã Đóng Từ Vòng 2 & Kiểm Toán Gate 3 (`VERIFIED / CLOSED`)

- **Từ Kiểm toán Gate 3 (`WP-12`)**: Toàn bộ **9/9 phát hiện** (`BLK-G3-01`, `BLK-G3-02`, `HRK-G3-01`, `HRK-G3-02`, `HRK-G3-03`, `HRK-G3-04`, `MED-G3-01`, `MED-G3-02`, `MED-G3-03`) đã được sửa tận gốc và xác minh thực nghiệm đạt 100% ở Vòng 3–4.
- **Từ QA Vòng 1–2 (`7c61d9a`)**: `BUG-P1-001` (khôi phục in-place PG18 có phân vùng `messages_*`), `BUG-P1-002` (tối ưu FTS5 `ORDER BY fts_messages.rowid DESC` — ở Vòng 4 đạt **`P50 = 2,870 ms`, `P95 = 14,319 ms <= 30 ms`**), và `BUG-P1-003` (cảnh báo `ALERT_WEBHOOK_URL` Zero-PII) tiếp tục xanh 100%.

---

## 4. Các Quan Sát Kỹ Thuật Không Chặn Cổng (`OBSERVATIONS / NON-BLOCKING`)

| Mã Quan Sát | Phân Loại | Nội Dung & Đánh Giá Rủi Ro Thực Tế |
| :--- | :--- | :--- |
| **`OBS-P1-001`** | Chuỗi cung ứng (`Cargo.lock`) | `jsonwebtoken v11.1.0` kéo phụ thuộc bắc cầu `rsa v0.9.10` (`RUSTSEC-2023-0071`). **Không thể khai thác (`0%` reachable)** vì `Ed25519JwtCodec` khóa cứng duy nhất `Algorithm::EdDSA` (`LOW-G3-01`). |
| **`OBS-P1-002`** | Lộ trình Giai đoạn 4 (`G1-D4`) | Feature `encrypted-db` là stub chờ Giai đoạn 4 (SQLCipher + E2EE); ở Giai đoạn 1, Refresh Token lưu trong két sắt OS (`keyring` / `Keychain` / `Keystore`) + `zeroize` theo đúng quyết định `G1-D4` (`LOW-G3-01`). |
