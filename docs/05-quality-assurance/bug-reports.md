# Báo Cáo Lỗi & Quan Sát Kỹ Thuật — Giai Đoạn 1 (`bug-reports.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` / Wave 4.5 — Tái Kiểm Định Độc Lập Vòng 3 Sau Kiểm Toán Gate 3 (`qa-reverify` / `agile-qa`)
- **Baseline Vòng 1**: `e2ecf54` | **Vòng 2**: `7c61d9a` | **Vòng 3 (Wave 4.5)**: `cc01ae7`
- **Ngày cập nhật**: 2026-11-23

---

## 1. Tổng Hợp Thống Kê Lỗi Sau Tái Kiểm Định Vòng 3 (Defect Summary @ `cc01ae7`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **1** (`BUG-P1-005`) | **2** (`BLK-G3-01`, `BLK-G3-02`) | Tải thực tế `2.000` WS xác thực @ `150 msg/s` bị nghẽn `PgPool(20)`, trả `1.513/3.002` lỗi `503 SERVICE_UNAVAILABLE` (`50,4%`) và `p99 = 9.072,87 ms`. |
| **Major (`Sev-2` / High)** | **1** (`BUG-P1-004`) | **5** (`BUG-P1-001`, `BUG-P1-002`, `HRK-G3-01..03`) | `core-sdk/src/api/event_bridge.rs:246` vi phạm `clippy::cognitive_complexity` (`20/15`, làm gãy cổng Strict Clippy `-D warnings`). |
| **Minor (`Sev-3` / Medium)** | **0** | **4** (`BUG-P1-003`, `MED-G3-01..03`) | Đã xác minh đầy đủ ở Vòng 2 & Vòng 3 (`rollback-plan.md`, `map_sqlx_error` `503`, WS client keepalive `Ping` + watchdog). |
| **Cosmetic / Observation (`Sev-4` / Info)** | **0** *(2 quan sát Non-Blocking)* | **2** (`OBS-P1-003`, `OBS-P1-004` → nâng cấp thành `MED-G3-02` & `BUG-P1-005`) | Còn `OBS-P1-001` (`rsa` unreachable do khóa cứng `EdDSA`) & `OBS-P1-002` (`encrypted-db` stub Phase 4) đã được `agile-critic` xác nhận hợp lệ (`LOW-G3-01`). |
| **TỔNG LỖI MỞ (`OPEN DEFECTS`)** | **2** (`BUG-P1-004`, `BUG-P1-005`) | **11** | **Phán quyết Vòng 3: `[FAIL - CẦN SỬA LỖI]` — Cần sửa dứt điểm `BUG-P1-004` (`core-sdk`) và `BUG-P1-005` (`server`) trước khi mở cổng Gate 3.** |

---

## 2. Danh Sách Lỗi Đang Mở Phát Hiện Ở Vòng 3 (`OPEN` @ `cc01ae7`)

### `BUG-P1-004` — `[Sev-2 / Major]` Hồi quy cổng phân tích tĩnh Strict Clippy: `handle_live_message_deliver` vượt trần `clippy::cognitive_complexity` (`20/15`)

- **Trạng thái**: **`OPEN`** *(Phát hiện ở Vòng 3 tại commit `cc01ae7`)*
- **Phân vùng chịu trách nhiệm**: `core-sdk` (`WP-08` / `dev-fix-coresdk`)
- **Thành phần**: [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L246-L277)
- **Truy vết Tiêu chí**: Global DoD #2 ([sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) §6), [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md), và job `rust-workspace` tại [ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml#L35).
- **Lệnh tái hiện & Đầu ra thực tế**:
  ```text
  cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings

  error: the function has a cognitive complexity of (20/15)
     --> core-sdk\src\api\event_bridge.rs:246:10
      |
  246 | async fn handle_live_message_deliver(
      |          ^^^^^^^^^^^^^^^^^^^^^^^^^^^
  error: could not compile `core-sdk` (lib) due to 1 previous error
  ```
  *(Kiểm tra với `--keep-going` trên toàn bộ 6 crate xác nhận đây là lỗi Clippy duy nhất trên toàn workspace).*
- **Nguyên nhân gốc rễ**: Khi sửa `HRK-G3-02` trong `handle_live_message_deliver`, việc đặt trực tiếp 2 macro `tracing::warn!` bên trong các nhánh `async` (`match runtime.sync().apply_live_message(...)` + `let Some(ws) = ...` + `if let Err(err) = runtime.sync().fill_live_gap(...)`) khiến mã mở rộng macro vượt ngưỡng độ phức tạp nhận thức `15` (`20/15`).
- **Hướng khắc phục đề xuất**: Tách nhánh lấp khoảng trống `fill_live_gap` hoặc gom lời gọi `warn!` ra hàm đồng bộ nhỏ (tương tự `log_live_err` ở dòng [235](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L235-L244)), tuyệt đối không thêm `#[allow(clippy::cognitive_complexity)]`.

---

### `BUG-P1-005` — `[Sev-1 / Blocker]` Kịch bản tải thực tế `2.000` WS xác thực @ `150 msg/s` (`HRK-G3-04`) thất bại với `1.513 / 3.002` lỗi `SERVICE_UNAVAILABLE` (`50,4%`) và `p99 = 9.072,87 ms` do kiệt quệ `PgPool(20)` trên đường nóng `SendMessage`

- **Trạng thái**: **`OPEN`** *(Phát hiện ở Vòng 3 tại commit `cc01ae7` khi chạy tải xác thực thật thay cho probe không xác thực của Vòng 2)*
- **Phân vùng chịu trách nhiệm**: `server` (`chat-gateway` + `chat-sync-engine` — `WP-09`, `WP-04`, `WP-06`)
- **Thành phần**:
  - [handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L22-L95) (`handle_send_message`, `ensure_direct_room_not_blocked`, `fanout_committed_message`)
  - [conv_repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/conversations/repo/conv_repo.rs#L229-L249) & [system_event_repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/conversations/repo/system_event_repo.rs#L36-L42) (`get_detail`)
  - [seq_allocator/repo.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo.rs#L144-L252) (`PgSeqStore::allocate_under_lock`)
  - [group_fanout/repo.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/group_fanout/repo.rs#L72-L106) (`PgGroupFanoutStore`)
- **Truy vết Tiêu chí**: [project-charter.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/project-charter.md) §3.1 Exit Criteria (`2,000` WS, `100–150 msg/s`, `0` lỗi rớt/từ chối sai), `HRK-G3-04` ([gate-3-phase-1-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md#L138-L155)).
- **Số liệu đo thực nghiệm độc lập (`--release` `chat-gateway.exe` + PG 18.7 `chat_videocall_qa_2k`, `DB_MAX_CONNECTIONS=20`, 2.000 user thật / 20 phòng nhóm 100 người)**:
  1. **Chế độ Idle / Keepalive (`--connections 2000 --rate 0 --duration 12`) — PASS**:
     `connected=2000`, `authenticated=2000`, `ws_active_connections=2000`, `error_frames=0`, `close_1008=0`, `early_closes=0`, Gateway RAM `WorkingSet = 384.48 MiB` (`Private = 379.90 MiB <= 420 MiB`), `exit_code = 0`.
  2. **Chế độ Tải Chính (`--connections 2000 --rate 150 --duration 20`) — FAIL (`exit_code = 1`)**:
     - Kết nối & RAM vẫn vững: `connected=2000`, `authenticated=2000`, `ws_active_connections=2000`, `close_1008=0`, `early_closes=0`, `send_failures=0`, Peak Gateway RAM = **`406.70 MiB`** Working Set (`398.91 MiB` Private `<= 420 MiB`).
     - **Nhưng thông lượng xử lý tin nhắn bị gãy**: `frames_sent = 3002`, **`acks_received = 1488`** (`1.489` bản ghi trong bảng `messages`), **`error_frames = 1513`** (`ErrorFrame SERVICE_UNAVAILABLE: Service temporarily unavailable`), độ trễ **`rtt_ms(p50=2275.46, p95=4039.65, p99=9072.87, max=14327.80)`**.
     - Log Gateway xác nhận hàng trăm cảnh báo `sqlx::pool::acquire: acquired connection, but time to acquire exceeded slow threshold (2.1s..2.6s)` tiến tới chạm trần `acquire_timeout = 5s` (`PoolTimedOut -> 503 SERVICE_UNAVAILABLE`).
  3. **Chế độ Thăm Dò Ít Kết Nối (`--connections 100 --rate 100 --duration 10`) — Vẫn quá tải hàng đợi**:
     `frames_sent = 1000`, chỉ kịp trả `acks_received = 262` trước khi hết cửa sổ drain 1s, `rtt_ms(p50=6251.44, p95=8628.61, p99=8846.55, max=9137.04)` (thông lượng thực tế kẹt ở `~26–74 msg/s`).
- **Phân tích Nguyên nhân Gốc rễ (Root-Cause Analysis)**:
  Mỗi lệnh `SendMessageRequest` văn bản (`TEXT`) hiện đang thực hiện tuần tự **4–5 lượt mượn kết nối độc lập từ `PgPool(20)`**, tổng cộng **15 vòng lặp TCP qua lại (SQL roundtrips)** và **2 giao dịch ghi độc lập (`COMMIT` + `fdatasync` WAL)** trước khi trả `SendMessageAck`:
  1. **`ensure_direct_room_not_blocked` gọi `conversations.get_detail()` trên MỌI tin nhắn** ([handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L64-L67), [conv_repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/conversations/repo/conv_repo.rs#L229-L249)): mở 1 transaction đọc (`BEGIN` → `SELECT 1 FROM conversation_members` → `SELECT ... FROM conversations` → `SELECT cm.user_id, u.username, ... FROM conversation_members cm INNER JOIN users u` kéo toàn bộ **100 hồ sơ thành viên** của phòng nhóm trên từng tin nhắn → `COMMIT`), tốn 5 RTT chỉ để kiểm tra quyền thành viên và xem phòng có phải `DIRECT` hay không!
  2. **`PgSeqStore::allocate_under_lock` chạy 7 RTT tuần tự và giữ khóa dòng `FOR UPDATE` xuyên mạng** ([seq_allocator/repo.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo.rs#L152-L190)): sau 1 RTT `lookup_idempotency` ngoài khóa, hàm mở `BEGIN` → `SELECT ... FOR UPDATE` trên `conversations` → `SELECT message_idempotency` → `UPDATE conversations` → `INSERT message_idempotency` → `INSERT messages` → `COMMIT`. Giữ khóa dòng qua 5 RTT tuần tự trên TCP Windows↔WSL2 + `ext4.vhdx` làm nghẽn dây chuyền cả phòng lẫn pool 20 kết nối.
  3. **`fanout_committed_message` chặn đồng bộ trước khi trả `SendMessageAck`** ([handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L44-L50), [group_fanout/repo.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/group_fanout/repo.rs#L72-L106)): lại mượn kết nối truy vấn `SELECT user_id FROM conversation_members` (lần thứ 2 trong cùng 1 tin nhắn) rồi thực thi **giao dịch ghi WAL thứ hai** `UPDATE conversation_members SET last_read_seq_id = ...` trước khi trả `SendMessageAck` cho người gửi.
- **Hướng khắc phục đề xuất cho đội `server`**:
  1. Thay `conversations.get_detail()` trong `ensure_direct_room_not_blocked` bằng **1 câu truy vấn đơn không mở transaction** kiểm tra đồng thời tư cách thành viên của `sender_id`, `conv_type`, và (nếu `DIRECT`) kiểm tra chặn hai chiều trên `user_blocks` bằng subquery — loại bỏ hoàn toàn 4 RTT thừa và phép `JOIN users` 100 dòng trên phòng nhóm.
  2. Gộp `allocate_under_lock` trong `PgSeqStore` (kèm luôn cập nhật `conversation_members.last_read_seq_id` của người gửi nếu không trùng lặp) thành **1 câu SQL CTE nguyên tử** (hoặc pipeline gọn trong 1 roundtrip) để rút ngắn thời gian giữ `FOR UPDATE` và giảm từ 2 lần `COMMIT` WAL xuống còn **1 lần `COMMIT` duy nhất** cho mỗi tin nhắn.
  3. Tách bước phát tán `fanout_committed_message` sang `tokio::spawn` bất đồng bộ sau khi tin nhắn đã `COMMIT` bền vững vào PostgreSQL (đúng tinh thần comment *"post-commit fanout"* tại `handlers.rs:92`), để `SendMessageAck` được trả về ngay sau `COMMIT` và không giữ kết nối `PgPool` chặn luồng gửi.

---

## 3. Hồ Sơ Các Hạng Mục Đã Khắc Phục & Nghiệm Thu Độc Lập (`VERIFIED / CLOSED`)

### 3.1. Các Phát Hiện Kiểm Toán Gate 3 Đã Được Xác Minh Đạt Yêu Cầu Tại `cc01ae7`
- **`BLK-G3-01` (`VERIFIED / CLOSED`)**: `client/lib/main.dart` đã nối vào `bootstrapAndRunApp()` (`bootstrap.dart`), khởi tạo `ensureFrbInitialized()`, `initCoreSdk`, `MobileSecretTokenVault` + `setMobileSecretTokens`, `ProviderScope` overrides và `AppLifecycleObserver`; được kiểm chứng bởi `39/39` bài `flutter test` (gồm `bootstrap_test.dart`).
- **`BLK-G3-02` (`VERIFIED / CLOSED`)**: `core-sdk` xuất hàm FRB `auth_restore_session()` khôi phục phiên 100% offline từ SQLite (`local_meta` + `users_cache`), tự động refresh JWT nền (`ensure_valid_access_token`) + kết nối WS khi online; `SessionController` giữ phiên offline tại `ConversationListPage` thay vì đẩy về `/login`.
- **`HRK-G3-01` (`VERIFIED / CLOSED`)**: `validate_message_media` (`ws_dispatch/handlers.rs:296-329`) kiểm tra chặt `usage_scope == "MESSAGE"`, `uploader_id == sender_id`, `conversation_id == Some(conversation_id)`, `status == "READY"`; `build_media_metadata` điền đủ siêu dữ liệu tệp cho `MessageDeliver` trực tuyến; cả 4 câu `LEFT JOIN media_objects` trong `watermark/repo/mod.rs` và `tombstone/repo.rs` đều khóa `AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE'`.
- **`HRK-G3-02` (`VERIFIED / CLOSED` về mặt nghiệp vụ; lưu ý lỗi lint `BUG-P1-004`)**: `WsSupervisorState` + `ExponentialBackoff` (`500ms -> 30s ±30%`), tôn trọng `ServerDraining` delay, tự vá lỗ hổng `GapDetected` qua `fill_live_gap` (`FetchDeltaRange`), xử lý `ConversationEvent` & `UserBlockSyncEvent` trực tuyến, và đóng WS khi `Detached` / Mobile `Background` (`system.rs:68-86`).
- **`HRK-G3-03` (`VERIFIED / CLOSED`)**: `EnvConfigReloadProvider` đọc lại tệp `.env` trên đĩa + `AuthState::sync_argon2_concurrency()`; `LocalPathDiskUsageProbe` (`unsafe = 0`, cache `15s`) gắn vào `TtlGcRunner` & `MediaState`; `RateLimitBucket::WsSendMessageUser` (`30 msg/10s, burst 15`).
- **`MED-G3-01`, `MED-G3-02`, `MED-G3-03` (`VERIFIED / CLOSED`)**: Đồng bộ `rollback-plan.md` với `DROP SCHEMA IF EXISTS public CASCADE` + `GRANT` cho `chat_app`; `map_sqlx_error` ánh xạ `PoolTimedOut`/`PoolClosed` sang `503 SERVICE_UNAVAILABLE`; `KeepaliveState` phát `Ping` định kỳ + watchdog `2 * heartbeat_interval` phía client WS.

### 3.2. Các Lỗi Đã Đóng Từ Vòng 2 (`7c61d9a`)
- **`BUG-P1-001` (`VERIFIED / CLOSED`)**: Sửa `restore-with-epoch-bump.sh` khôi phục in-place sạch sẽ trên PostgreSQL 18 có bảng phân vùng `messages_*`.
- **`BUG-P1-002` (`VERIFIED / CLOSED`)**: Tối ưu truy vấn FTS5 `ORDER BY fts_messages.rowid DESC`; ở Vòng 3 (`cc01ae7`, `--release`) tiếp tục đạt **`P50 = 4,165 ms`, `P95 = 17,334 ms` (`≤ 30 ms`), `Cold-start = 26,25 ms`**.
- **`BUG-P1-003` (`VERIFIED / CLOSED`)**: Bổ sung cảnh báo `ALERT_WEBHOOK_URL` Zero-PII cho script backup/restore.

---

## 4. Các Quan Sát Kỹ Thuật Không Chặn Cổng (`OBSERVATIONS / NON-BLOCKING`)

| Mã Quan Sát | Phân Loại | Nội Dung & Đánh Giá Rủi Ro Thực Tế |
| :--- | :--- | :--- |
| **`OBS-P1-001`** | Chuỗi cung ứng (`Cargo.lock`) | `jsonwebtoken v11.1.0` kéo phụ thuộc bắc cầu `rsa v0.9.10` (`RUSTSEC-2023-0071`). **Không thể khai thác (`0%` reachable)** vì `Ed25519JwtCodec` khóa cứng duy nhất `Algorithm::EdDSA` (đã được `agile-critic` xác nhận tại `LOW-G3-01`). |
| **`OBS-P1-002`** | Lộ trình Giai đoạn 4 (`G1-D4`) | Feature `encrypted-db` đang là stub chờ Giai đoạn 4 (SQLCipher + E2EE); ở Giai đoạn 1, Refresh Token lưu trong két sắt OS (`keyring` / `Keychain` / `Keystore`) + `zeroize` theo đúng quyết định `G1-D4` (`LOW-G3-01`). |
