# Kiểm Chứng Definition of Done (DoD) & Exit Criteria — Giai Đoạn 1 (`dod-verification.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` / Wave 4.6 — Nghiệm Thu Độc Lập Vòng 4 Cuối Giai Đoạn 1 (`qa-reverify` / `agile-qa`)
- **Baseline**: Vòng 1 `e2ecf54` | Vòng 2 `7c61d9a` | Vòng 3 `cc01ae7` | **Nghiệm thu Vòng 4: `036b579`**
- **Căn cứ đối chiếu**: [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (§6 Global DoD), [project-charter.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/project-charter.md) (§3.1 Exit Criteria GĐ1), [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md), [gate-3-phase-1-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md)
- **PHÁN QUYẾT DoD CUỐI CÙNG (VÒNG 4 @ `036b579`)**: **`[PASS - ĐẠT DoD]`** *(23/23 User Stories GĐ1 + `G1-D2..G1-D4` + 6/6 Global DoD + 9/9 hạng mục phản biện Gate 3 + `256/256` bài kiểm thử tự động + tải thật `2.000` WS xác thực @ `150 msg/s` đạt `100%`, `0` lỗi mở)*

---

## 1. Kiểm Chứng Global Definition of Done (`sprint-backlog.md` §6 — Vòng 4 @ `036b579`)

| # | Hạng Mục Global DoD | Bằng Chứng Thực Thi Thực Tế Vòng 4 (`036b579`) | Trạng Thái |
| :---: | :--- | :--- | :---: |
| **1** | **Kiến trúc 3 tầng VSA / 6 tầng FSD, trần `<= 400` dòng/file, cấm `utils/helpers`, cấm inline `#[cfg(test)] mod tests { ... }`** | • Chạy cả [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) (Windows) và [check-dependency-policy.sh](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.sh) (Linux Docker): **`PASSED (0 violations)`** trên đủ 5 cổng `[Arch 1/5]`..`[Arch 5/5]`.<br>• Toàn bộ tệp mới/sửa trong Wave 4.5 & 4.6 đều `<= 399` LOC, `CR_COUNT = 0` (`100% LF`), `LocalPathDiskUsageProbe` dùng `0` khối `unsafe`. | **PASS** |
| **2** | **Biên dịch sạch, `rustfmt`, Strict Clippy (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`), `SQLX_OFFLINE=true` & `flutter analyze`** | • `cargo fmt --all -- --check`: `Exit 0`<br>• `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`: **`Exit 0` (`0` warnings, `0` errors trên toàn bộ 6 crate — đã đóng `BUG-P1-004`)**<br>• `dart format --line-length=100 --output=none --set-exit-if-changed lib test` (`71` files) & `flutter analyze --fatal-infos --fatal-warnings`: **`No issues found!`** | **PASS** |
| **3** | **Cổng Biên dịch Chéo 5 Hệ Điều Hành (`G1-D4`) & Đồng bộ Codegen FRB v2** | • [ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml) cấu hình đủ 5 OS kèm Android NDK `clang`/`llvm-ar`, job `rust-postgres-integration` (`postgres:18.7-alpine` + `pgsty/silo`) và job `codegen-drift-check` (`flutter_rust_bridge_codegen 2.13.0` + `git diff --exit-code`). | **PASS** |
| **4** | **Đồng bộ Hợp đồng API / Protobuf / DB / 17 `ErrorCode` Xuyên Tầng** | • Kiểm chứng 1:1 cả 17 mã `ErrorCode` qua Rust (`chat-common`), Protobuf (`chat-proto`), `core-sdk` (`auth_restore_session` FRB v2) và Dart (`39/39` bài `flutter test`).<br>• `map_sqlx_error` ([sqlx_error.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/sqlx_error.rs)) ánh xạ `PoolTimedOut`/`PoolClosed` → `503 SERVICE_UNAVAILABLE`. | **PASS** |
| **5** | **Bảo mật Đa tầng, Chống Lạm Dụng & Zero-PII (`0%` lộ PII)** | • Khóa chặt quyền sở hữu/phòng/`MESSAGE`/`READY` trước khi cấp `seq_id` cho tin nhắn `MEDIA`, điền đủ `MediaMetadata` live fanout, và khóa `AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE'` ở cả 4 truy vấn `LEFT JOIN media_objects` (`HRK-G3-01`).<br>• Áp đúng bucket `RateLimitBucket::WsSendMessageUser` (`30 msg/10s, burst 15`); thu hồi phiên chặn tức thì WS & HTTP (`401 SESSION_REVOKED`); `0%` PII trên log & webhook. | **PASS** |
| **6** | **Đạt 100% AC Nghiệp Vụ, SLO Hiệu Năng & Diễn Tập Vận Hành Day-1** | • **23/23 User Stories Giai đoạn 1 (`103 SP`) + `G1-D2..G1-D4`** và **`256/256` bài test tự động** (`197` Rust unit + `20` Rust live integration/benchmark + `39` Flutter tests) PASS 100%.<br>• Tải thật **`2.000` WS xác thực @ `150 msg/s` (`20s`)**: `authenticated = 2000/2000`, `frames_sent = 2968`, **`acks_received = 2968` (`100%`)**, **`error_frames = 0`**, `Peak RAM = 382,43 MiB <= 420 MiB` (đã đóng `BUG-P1-005`). | **PASS** |

---

## 2. Kiểm Chứng Exit Criteria Giai Đoạn 1 (`project-charter.md` §3.1 — Vòng 4 @ `036b579`)

| Hạng Mục Exit Criteria GĐ1 | Chỉ Tiêu Thiết Kế | Số Liệu Đo Thực Tế Vòng 4 (`036b579`) | Đánh Giá |
| :--- | :--- | :--- | :---: |
| **SQLite Concurrency** | `0` lỗi `SQLITE_BUSY` khi ghi lô 5.000 tin + đọc song song | `stress_5000_batched_writes_with_4_concurrent_readers_zero_sqlite_busy`: **`0` lỗi `SQLITE_BUSY`** | **PASS** |
| **Cold-Start 100k Tin & Khôi Phục Phiên Offline** | `≤ 800 ms` (Desktop), mở thẳng `ConversationListPage` khi offline | **`23,56 ms`** (`--release`, DB 100.000 tin, 20 phòng); `auth_restore_session` `< 50 ms` offline + `bootstrap_test.dart` giữ nguyên `ConversationListPage` | **PASS** |
| **Tìm Kiếm FTS5 100k Tin Tiếng Việt (`đ/Đ ↔ d`)** | `P95 ≤ 30 ms` (Desktop), khớp `đ/Đ ↔ d` | `--release`: **`P50 = 2,870 ms`**, **`P95 = 14,319 ms`** (`≤ 30,0 ms`), **`P99 = 14,755 ms`**, `Max = 15,519 ms` | **PASS** |
| **CI Cross-Compile 5 Target OS & Docker Nginx** | Xanh đủ 5 OS (kèm Android NDK) & `nginx -t` hợp lệ | `ci.yml` đủ 5 OS + Android NDK + PG18/MinIO CI + FRB drift check; `docker exec chat-videocall-nginx-1 nginx -t` → **`syntax is ok / test is successful`** | **PASS** |
| **Tải 2.000 WS Xác Thực @ `150 msg/s` & Ngân Sách RAM VPS 2 GB** | `2.000` WS xác thực, `150 msg/s`, `error_frames = 0`, `Peak RSS ≤ 420 MiB`, tổng cụm `≤ 1.400 MB` | • **Active `2.000` WS @ `150 msg/s` (`20s`, `DB_MAX_CONNECTIONS=20`)**: **`authenticated = 2000/2000`, `ws_active_connections = 2000`, `frames_sent = 2968`, `acks_received = 2968` (`100%`, PG `messages = 2968`), `error_frames = 0`, `close_1008 = 0`, `early_closes = 0`**; Peak Gateway RAM = **`382,43 MiB`** Working Set (`373,65 MiB` Private `≤ 420 MiB`); tổng cụm `gateway (382,43) + postgres (157,00) + nginx (26,32) = 565,75 MiB` (`<< 1.400 MB`).<br>• **Idle `2.000` WS (`--rate 0`, `12s`)**: `authenticated = 2000/2000`, `error_frames = 0`, RAM `381,63 MiB`.<br>• **Độ trễ RTT qua cầu TCP Windows↔WSL2 + `ext4.vhdx` `fdatasync`**: `100` WS @ `100 msg/s` đạt **`p50 = 59,52 ms, p95 = 181,13 ms, p99 = 249,62 ms`** (`999/999` ACK); `2.000` WS @ `150 msg/s` (+ `7.500` gói fanout/s) đạt **`p50 = 295,00 ms, p95 = 529,93 ms, p99 = 642,70 ms`** *(bị chi phối bởi độ trễ `fdatasync` `10–150 ms`/lượt của đĩa ảo `ext4.vhdx` WSL2, `0` nghẽn pool)*. | **PASS** |
| **Idempotency Mất Mạng / Xuyên `00:00 UTC` / Batch 200 Msg** | `0%` trùng tin nhắn khi retry `client_msg_id`, `seq_id` không hở | `cross_midnight_utc_idempotency_allocates_once_across_daily_partitions` + `concurrent_batch_allocation_200_msgs_and_retries_across_4_rooms_on_pg_pool_20`: **PASS (`seq_id 1..=50` liên tiếp, `is_duplicate = true`)** | **PASS** |
| **Phòng Im Lặng > 30 Ngày Sau `DROP PARTITION`** | `< 50 ms` drop, trả `UP_TO_DATE` (`0` báo động giả) | `ttl_drop_and_tombstone_test`: **PASS** (phòng im lặng trả `UP_TO_DATE`, `0` báo động giả) | **PASS** |
| **Thu Hồi Tin Nhắn Xóa Sạch FTS5 Sau TTL** | Thiết bị mở muộn sau TTL vẫn xóa tin & FTS5 | `sync_epoch_and_tombstone_test` (`2/2`): **PASS** (`body_text = NULL`, FTS5 trả `0` kết quả) | **PASS** |
| **Graceful Shutdown Không Mất Tin Đã ACK** | `/readyz → 503`, `ServerDraining`, `0%` mất tin đã ACK | `load_and_drain_test`: `total_acked = 20`, `persisted_in_pg = 20`, **`ack_loss_pct = 0,00%`** (`ack_p50 = 55,69 ms`, `ack_p95 = 102,66 ms` ở bản `debug`) | **PASS** |
| **Thu Hồi Thiết Bị Chặn Ngay Cả HTTP ≤ 3 Giây** | WS `ForceLogout ≤ 3s` + HTTP `401 SESSION_REVOKED` tức thì | `security_and_quota_test` (`3/3`): **PASS** | **PASS** |
| **Restore Backup Có `RPO > 0` Tăng `timeline_epoch`** | Tự động tăng `timeline_epoch + 1`, đồng bộ `rollback-plan.md` | Scenario A+B+C, `epoch_bump_after_backup_restore_triggers_timeline_epoch_reset_directive`, `rollback-plan.md` (`MED-G3-01`): **PASS** | **PASS** |

---

## 3. Đối Soát Hoàn Tất 9/9 Phát Hiện Kiểm Toán Gate 3 (`WP-12` → Nghiệm Thu `036b579`)

| Mã Phát Hiện | Nội Dung Cốt Lõi | Trạng Thái Vòng 4 (`036b579`) |
| :--- | :--- | :---: |
| **`BLK-G3-01`** | Bootstrap `main.dart` → `bootstrapAndRunApp()`, FRB v2, `initCoreSdk`, `MobileSecretTokenVault`, `AppLifecycleObserver` | **VERIFIED / CLOSED** |
| **`BLK-G3-02`** | `auth_restore_session()` offline `< 50 ms` + single-flight JWT refresh + giữ `ConversationListPage` khi mất mạng | **VERIFIED / CLOSED** |
| **`HRK-G3-01`** | Kiểm tra ownership/phòng/`MESSAGE`/`READY` của `media_id`, đủ `MediaMetadata` live fanout, khóa `LEFT JOIN media_objects` | **VERIFIED / CLOSED** |
| **`HRK-G3-02`** | `WsSupervisorState` + `ExponentialBackoff`, `ServerDraining` delay, live `GapDetected` → `fill_live_gap`, live events, mobile background close (`BUG-P1-004` đã đóng) | **VERIFIED / CLOSED** |
| **`HRK-G3-03`** | Hot-reload `.env` trên đĩa + `sync_argon2_concurrency()`, `LocalPathDiskUsageProbe` (`unsafe = 0`), `WsSendMessageUser` (`30 msg/10s, burst 15`) | **VERIFIED / CLOSED** |
| **`HRK-G3-04`** | Tải thật `2.000` WS xác thực @ `150 msg/s` (`2968/2968` ACK, `error_frames = 0`, `Peak RAM = 382,43 MiB`), CI Android NDK + PG18 + FRB drift, `nginx.docker.conf` (`BUG-P1-005` đã đóng) | **VERIFIED / CLOSED** |
| **`MED-G3-01..03`** | Đồng bộ `rollback-plan.md` (`DROP SCHEMA public CASCADE` + `GRANT`), `map_sqlx_error` (`503`), WS client keepalive `Ping` + `2 * heartbeat` watchdog | **VERIFIED / CLOSED** |
