# Ma Trận Ca Kiểm Thử Toàn Diện — Giai Đoạn 1 (`test-cases.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` — Kiểm định Độc lập Toàn diện Giai đoạn 1 (`qa-wp11`)
- **Phạm vi truy vết**: **23/23 User Stories GĐ1 (`103 SP`)** (`US-001`..`US-005`, `US-007`..`US-016`, `US-034`..`US-036`, `US-038`..`US-042`) + Quyết định chốt cổng **`G1-D2`**, **`G1-D3`**, **`G1-D4`**
- **Chuẩn thiết kế ca kiểm thử**: Mô hình **AAA (`Arrange – Act – Assert`)** đối ứng **1-1** với `Given – When – Then` trong [product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md)

---

## 1. Bảng Truy Vết 1-1 Tới 23 User Stories GĐ1 & Quyết Định `G1-D2..G1-D4`

| Story / Gate | Tên Yêu Cầu | Mã Test Case (`TC-*`) | Tệp Kiểm Thử Tự Động / Script Thực Thi | Kết Quả |
| :--- | :--- | :--- | :--- | :---: |
| **`US-001`** | Đăng ký, Đăng nhập & Token Ngắn hạn Gắn Thiết bị | `TC-US001-01..04` | [auth_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/auth_test.rs), [http_client/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/http_client/tests.rs) | **PASS** |
| **`US-002`** | Quản lý Thiết bị & Thu hồi Tức thì WS + HTTP (`revoked_sessions`) | `TC-US002-01..03` | [security_and_quota_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/security_and_quota_test.rs), [auth_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/auth_test.rs) | **PASS** |
| **`US-003`** | Đổi Mật khẩu (Thu hồi Thiết bị Khác) & Đặt lại Mật khẩu | `TC-US003-01..04` | [auth_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/auth_test.rs), [ops_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/ops_test.rs) | **PASS** |
| **`US-004`** | Tạo Hội thoại 1-1 / Nhóm & Phân quyền RBAC (`OWNER`/`ADMIN`/`MEMBER`) | `TC-US004-01..04` | [conversations_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/conversations_test.rs), [sync_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/sync_test.rs) | **PASS** |
| **`US-005`** | Hồ sơ, Tìm Liên hệ & Lưu Khóa Phiên An toàn 5 OS | `TC-US005-01..03` | [secrets/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/secrets/tests.rs), [users/tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/users/tests.rs) | **PASS** |
| **`US-007`** | `core-sdk` Rust, `flutter_rust_bridge` v2, Binary WS & CI 5 OS | `TC-US007-01..04` | [sdk_bridge_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/shared/sdk_bridge_test.dart), [ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml) | **PASS** |
| **`US-008`** | SQLite WAL Single-Writer/Reader Pool, `-wal` Hygiene & Cold-Start | `TC-US008-01..04` | [fts_100k_benchmark_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/fts_100k_benchmark_test.rs), [reader/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/reader/tests.rs) | **PASS** |
| **`US-009`** | Tin nhắn 1-1 Thời gian thực, Optimistic UI & Idempotency `client_msg_id` | `TC-US009-01..03` | [sync_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/sync_test.rs), [partition_ttl_and_idempotency_test.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/tests/partition_ttl_and_idempotency_test.rs), [phase1_e2e_flow_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase1_e2e_flow_test.dart) | **PASS** |
| **`US-010`** | Phân phối Tin nhắn Nhóm (≤ 50 online) & Self Multi-Device Echo | `TC-US010-01..03` | [group_fanout/tests.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/group_fanout/tests.rs), [conversations_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/conversations_test.rs) | **PASS** |
| **`US-011`** | Sửa & Thu hồi Tin nhắn/Tệp + `RevocationTombstone` (90–180d) + Xóa FTS5 | `TC-US011-01..04` | [sync_epoch_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/sync_epoch_and_tombstone_test.rs), [ttl_drop_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/tests/ttl_drop_and_tombstone_test.rs), [sync_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/sync_test.rs) | **PASS** |
| **`US-012`** | Ảnh/Tệp qua HTTP/2 Streaming & S3 Presign, Chống Image Bomb & Quota | `TC-US012-01..04` | [media_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/media_test.rs), [media_security_and_zero_pii_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/media_security_and_zero_pii_test.rs), [image_guard_tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/image_guard_tests.rs) | **PASS** |
| **`US-013`** | Đồng bộ Delta `seq_id`, Gap-Fill, `last_read_seq_id` Bền vững & Batching | `TC-US013-01..04` | [sync_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/sync_test.rs), [ack_batcher/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/ack_batcher/tests.rs) | **PASS** |
| **`US-014`** | `SYNC_GAP_EXPIRED` (0 Báo động Giả) & `TIMELINE_EPOCH_RESET` | `TC-US014-01..04` | [ttl_drop_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/tests/ttl_drop_and_tombstone_test.rs), [sync_epoch_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/sync_epoch_and_tombstone_test.rs) | **PASS** |
| **`US-015`** | Tìm kiếm Toàn văn FTS5 Tiếng Việt (`đ/Đ ↔ d`) 100k Tin & Phân trang | `TC-US015-01..04` | [fts_100k_benchmark_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/fts_100k_benchmark_test.rs), [fts_vi_tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/fts_vi_tests.rs) | **PASS** |
| **`US-016`** | Offline Outbox & Kết nối lại Chống Bão (Backoff + ±30% Jitter) | `TC-US016-01..04` | [outbox/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/tests.rs), [backoff/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/backoff/tests.rs) | **PASS** |
| **`US-034`** | Bảo vệ Argon2id (`32 MB × Semaphore(2)`) & Progressive Lockout | `TC-US034-01..03` | [security_and_quota_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/security_and_quota_test.rs), [auth/tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/auth/tests.rs) | **PASS** |
| **`US-035`** | Rate Limiting Đa tầng (`governor` GCRA) & Atomic Quota 100 MiB/Ngày | `TC-US035-01..03` | [security_and_quota_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/security_and_quota_test.rs), [rate_limit/tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/middleware/rate_limit/tests.rs) | **PASS** |
| **`US-036`** | Zero-PII Structured JSON Logging & Security Audit Log (90–180 ngày) | `TC-US036-01..04` | [media_security_and_zero_pii_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/media_security_and_zero_pii_test.rs), [audit/tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/audit/tests.rs) | **PASS** |
| **`US-038`** | TTL GC 7–30 Ngày Không Khóa Bảng (`DETACH CONCURRENTLY`) & Media Eviction | `TC-US038-01..04` | [ttl_drop_and_tombstone_test.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/tests/ttl_drop_and_tombstone_test.rs), [ttl_gc/tests.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/ttl_gc/tests.rs) | **PASS** |
| **`US-039`** | Slow-Consumer Backpressure (`64–128 KiB/conn` + Global Cap) & Circuit Breaker | `TC-US039-01..03` | [load_and_drain_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/load_and_drain_test.rs), [circuit_breaker/tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/circuit_breaker/tests.rs) | **PASS** |
| **`US-040`** | `Graceful Shutdown` (`0%` Mất Tin ACK) & Đo Tải / Ngân sách RAM | `TC-US040-01..04` | [load_and_drain_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/load_and_drain_test.rs), [ws_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py) | **PASS** |
| **`US-041`** | `/healthz`, `/readyz`, `/metrics` Nội bộ, Synthetic Probe & Nginx Isolation | `TC-US041-01..04` | [ops_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/ops_test.rs), [nginx.conf](file:///D:/Project/Idea/chat_videocall/deploy/nginx/nginx.conf), [synthetic-probe.sh](file:///D:/Project/Idea/chat_videocall/scripts/synthetic-probe.sh) | **PASS** |
| **`US-042`** | Admin CLI / `SIGHUP` Reload Config & Backup/Restore Có `timeline_epoch` | `TC-US042-01..03` | [ops_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/ops_test.rs), [restore-with-epoch-bump.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/restore-with-epoch-bump.sh) | **PASS** |
| **`G1-D2`** | TTL Mặc định 14 Ngày (`[7..30]`) + S3/R2 Presigned URL & Local Fallback | `TC-G1D2-01..02` | [media_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/media_test.rs), [config/tests.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/config/tests.rs) | **PASS** |
| **`G1-D3`** | Cờ `ALLOW_PUBLIC_SIGNUP` + Khối Chặn Sớm `user_blocks` 2 Chiều Day-1 | `TC-G1D3-01..02` | [conversations_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/conversations_test.rs), [blocks/tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/blocks/tests.rs) | **PASS** |
| **`G1-D4`** | CI 5-OS Compile Gate + Kiến trúc Private Sandbox Sẵn sàng SQLCipher/E2EE | `TC-G1D4-01..02` | [ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml), [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) | **PASS** |

---

## 2. Đặc Tả Chi Tiết Ca Kiểm Thử Theo Mô Hình AAA (`Arrange – Act – Assert`)

### Nhóm A — Định danh, Bảo mật Phiên Đa Thiết Bị & Phân quyền (`US-001`..`US-005`, `G1-D3`)

- **`TC-US001-01..04` (`US-001` — Đăng ký, Đăng nhập, Rotation & Reuse Detection)**:
  - *Arrange*: Khởi chạy `TestGateway` kết nối PostgreSQL 18.7 thật; chuẩn bị thông tin đăng ký hợp lệ.
  - *Act*: Gọi `POST /api/v1/auth/register` → `POST /api/v1/auth/refresh` (xoay vòng lần 1) → cố tình gửi lại Refresh Token cũ đã xoay vòng (tấn công reuse); kiểm thử thêm phía `core-sdk` khi offline/401 hết hạn.
  - *Assert*: Đăng ký trả `201` kèm Ed25519 JWT 15p + Refresh Token 30d gắn `device_id`; xoay vòng hợp lệ trả cặp mới; dùng lại token cũ trả **`401 SESSION_COMPROMISED`**, thu hồi toàn chuỗi thiết bị vào `revoked_sessions` và ghi `audit_logs`; offline không ép đăng xuất dữ liệu SQLite cục bộ. (`PASS`)

- **`TC-US002-01..03` (`US-002` — Thu hồi Thiết bị Tức thì Chặn Cả WS & HTTP ≤ 3s)**:
  - *Arrange*: User đăng nhập trên Thiết bị A và Thiết bị B; Thiết bị B đang giữ phiên Binary WebSocket đã xác thực `ClientHello` và giữ JWT còn hạn 15 phút.
  - *Act*: Thiết bị A gọi `DELETE /api/v1/devices/{device_b_id}`; ngay sau đó Thiết bị B dùng lại JWT cũ gọi `GET /api/v1/users/me` và `GET /api/v1/conversations`.
  - *Assert*: Thiết bị B nhận khung `ForceLogout(SESSION_REVOKED)` qua WebSocket trong **`<= 3.000 ms`** (đo thực tế `< 700 ms`), đồng thời mọi endpoint HTTP REST trả ngay **`401 SESSION_REVOKED`** nhờ chung `Arc<MokaSessionRevocationCache>` (`0ms` cửa sổ mù). (`PASS`)

- **`TC-US003-01..04` (`US-003` — Đổi Mật khẩu Thu hồi Thiết bị Khác, Đặt lại Mật khẩu & Chống Dò Tài khoản)**:
  - *Arrange*: User đăng nhập trên 2 thiết bị; Admin CLI sẵn sàng trên admin socket.
  - *Act*: Đổi mật khẩu trên Thiết bị 1 (`POST /api/v1/auth/password/change`); sinh token đặt lại mật khẩu 15p qua `/admin/v1/users/{id}/reset-password-token` rồi gọi `POST /api/v1/auth/password/reset`; gọi `password/forgot` với email không tồn tại và vượt ngưỡng > 5 lần/phút/IP.
  - *Assert*: Đổi mật khẩu giữ nguyên phiên Thiết bị 1 nhưng thu hồi tức thì Thiết bị 2 (`401 SESSION_REVOKED`); reset password vô hiệu hóa toàn bộ phiên cũ; `forgot` trả phản hồi trung lập chống dò email và chặn `429 RATE_LIMITED` khi vượt ngưỡng. (`PASS`)

- **`TC-US004-01..04` & `TC-G1D3-01..02` (`US-004` + `G1-D3` — RBAC Phòng Nhóm, Chống IDOR, Chuyển `OWNER` & `user_blocks`)**:
  - *Arrange*: Alice (`OWNER`), Bob (`MEMBER`), Charlie (người ngoài phòng); cấu hình `ALLOW_PUBLIC_SIGNUP` & bảng `user_blocks`.
  - *Act*: Charlie gọi `GET /api/v1/conversations/{id}` và `FetchDeltaRangeRequest` trái phép; `OWNER` Alice thử rời nhóm khi chưa truyền `?successor_user_id` rồi truyền `?successor_user_id=bob`; Alice chặn Bob qua `POST /api/v1/users/blocks` rồi Bob thử tạo phòng 1-1 / nhắn tin / mời gọi 1-1 cho Alice; tắt `ALLOW_PUBLIC_SIGNUP=false` không có `invite_code`.
  - *Assert*: Người ngoài phòng & `MEMBER` vượt quyền bị chặn **`403 FORBIDDEN`**; `OWNER` rời nhóm không chọn người kế nhiệm bị chặn **`409 CONFLICT`**, khi có `successor_user_id` chuyển nguyên tử `OWNER` + sinh `ConversationEvent` có `seq_id`; `user_blocks` chặn 2 chiều 1-1 (`403 FORBIDDEN`) và ẩn khỏi tìm kiếm; tắt đăng ký công khai trả `403`. (`PASS`)

- **`TC-US005-01..03` (`US-005` — Hồ sơ, Tìm Liên hệ Escape Wildcard & Kho Khóa 5 OS / Linux Fallback)**:
  - *Arrange*: Kho khóa `SecretStore` trên Desktop/Mobile và chế độ giả lập Linux thiếu `libsecret` daemon; dữ liệu người dùng có ký tự `%`/`_`.
  - *Act*: Lưu/đọc/xóa Refresh Token qua OS Keyring & khi keyring khóa/thiếu; tìm kiếm username chứa `%`/`_`.
  - *Assert*: Không bao giờ ghi plain-text ra đĩa; khi Linux thiếu `libsecret` tự chuyển sang RAM ephemeral kèm cảnh báo an toàn (không crash); truy vấn `ILIKE` escape sạch `%`/`_` và không trả lộ email người khác. (`PASS`)

---

### Nhóm B — Lõi `core-sdk` Rust, SQLite WAL/FTS5 100k & Đồng Bộ Toàn Vẹn (`US-007`..`US-016`, `G1-D2`, `G1-D4`)

- **`TC-US007-01..04` & `TC-G1D4-01..02` (`US-007` + `G1-D4` — Ranh Giới FRB v2, `UPGRADE_REQUIRED` & CI 5 OS)**:
  - *Arrange*: Cầu nối `flutter_rust_bridge` v2 (`core-sdk/src/api/mod.rs` ↔ `client/lib/src/rust/`), `.github/workflows/ci.yml`.
  - *Act*: Chạy `flutter_rust_bridge_codegen generate && git diff --exit-code`; gửi `ClientHello` sai `protocol_version`; kiểm tra `ci-cross-compile-5os.{ps1,sh}` và ma trận 5 target OS trong `ci.yml`.
  - *Assert*: `0` dòng lệch codegen; `ClientHello` sai phiên bản nhận `ErrorFrame(UPGRADE_REQUIRED)`; Dart 0 truy cập mạng/SQLite trực tiếp; đủ 5 target (`windows-msvc`, `linux-gnu`, `linux-android`, `apple-darwin`, `apple-ios`). (`PASS`)

- **`TC-US008-01..04` (`US-008` — Cold-Start ≤ 800 ms, 5.000 Batched Writes + 4 Readers `0 SQLITE_BUSY` & WAL Hygiene)**:
  - *Arrange*: SQLite WAL cục bộ chứa **100.000 tin nhắn** trên 20 phòng; bài stress 5.000 tin nhắn ghi lô đồng thời với 4 luồng đọc liên tục.
  - *Act*: Đóng DB rồi mở lạnh `DbConnectionFactory::open_storage()` + nạp 20 phòng + 50 tin nhắn đầu; chạy `stress_5000_batched_writes_with_4_concurrent_readers_zero_sqlite_busy`; gọi `run_idle_maintenance`.
  - *Assert*: Cold-start hoàn tất vi mô (**`< 20 ms`**, vượt xa SLO `≤ 800 ms` Desktop); **`SQLITE_BUSY = 0`**; `wal_checkpoint` & `incremental_vacuum` thu gọn sạch `-wal`. (`PASS`)

- **`TC-US009-01..03` & `TC-US010-01..03` (`US-009`, `US-010` — Chat 1-1/Nhóm, Optimistic UI & Idempotency Xuyên `00:00 UTC`)**:
  - *Arrange*: Alice & Bob kết nối WS thật; `FixedClock` đặt tại `2026-11-21T23:59:59.950Z` rồi bước sang `2026-11-22T00:00:00.250Z` (khác phân vùng ngày PostgreSQL); phòng nhóm 50 thành viên online + đa thiết bị cùng user.
  - *Act*: Gửi `SendMessageRequest` kèm `client_msg_id` rồi retry xuyên nửa đêm UTC; gửi tin quá `16 KiB`; gửi tin nhóm 50 thành viên & từ Laptop của Alice.
  - *Assert*: Retry xuyên nửa đêm trả `is_duplicate=true` với đúng `(server_msg_id, seq_id=1)`, tổng số dòng trên mọi phân vùng `messages_*` đúng bằng `1`; tin > 16 KiB trả lỗi không làm sập WS; fanout nhóm giới hạn đúng 50 online, thiết bị phụ của chính người gửi nhận echo với `unread_increment = 0`. (`PASS`)

- **`TC-US011-01..04` (`US-011` — Sửa 24h, Thu hồi Kèm `RevocationTombstone` 90–180 Ngày & Xóa Sạch FTS5 Sau TTL)**:
  - *Arrange*: Tin nhắn gốc đã lưu trên Thiết bị B trước khi offline > 30 ngày; trên Server tin đó bị thu hồi rồi phân vùng ngày cũ bị `DROP PARTITION`.
  - *Act*: Sửa tin trong 24h & quá 24h; thu hồi tin nhắn/media (kiểm tra xóa cả S3 main + thumbnail); Thiết bị B kết nối lại sau 45 ngày chạy `SyncWatermarks`.
  - *Assert*: Quá 24h hoặc sai tác giả bị từ chối `403 FORBIDDEN`; thu hồi xóa sạch cả 2 object S3, lưu `message_tombstones`; Thiết bị B mở muộn nhận `RevocationTombstone`, xóa `body_text = NULL` trong SQLite và tìm kiếm FTS5 từ khóa cũ trả về **`0` kết quả**. (`PASS`)

- **`TC-US012-01..04`, `TC-G1D2-01..02` & `TC-US035-01..03` (`US-012`, `G1-D2`, `US-035` — S3 Presign, Atomic Quota 50 Req Song Song & Anti-Image Bomb)**:
  - *Arrange*: Live PostgreSQL 18 + Live MinIO S3; tệp ảnh header giả `8193×100`, thumbnail `1025×100`, tệp HTML giả đuôi `.png` (`<!DOCTYPE html>...`).
  - *Act*: Bắn **50 request `POST /api/v1/media/presign-upload` (`10 MB`/req) song song** cho 1 user; upload thumbnail HTML giả mạo lên MinIO rồi gọi `/complete`; kiểm tra `image_guard` 2 chiều ở `core-sdk`.
  - *Assert*: Đúng **`10` request `201 Created`** (`100.000.000 B ≤ 104.857.600 B`) và **`40` request `429 QUOTA_EXCEEDED`**, `user_media_quotas.used_bytes = 100_000_000` (0 vượt trần); `/complete` phát hiện HTML qua `Range: bytes=0-8191` Magic Bytes, xóa sạch cả main + thumbnail trên S3 và trả `400 INVALID_INPUT` (không hoàn quota cho lỗi `4xx`); ảnh `> 8192×8192` & thumbnail `> 1024×1024` bị chặn trước khi giải mã ở cả chiều gửi và nhận. (`PASS`)

- **`TC-US013-01..04` & `TC-US014-01..04` (`US-013`, `US-014` — Delta Sync, Read Batching, `SYNC_GAP_EXPIRED` & `TIMELINE_EPOCH_RESET`)**:
  - *Arrange*: Phòng im lặng `conv_silent` (`head_seq_id = 50`, `local_last_seq = 50`) và phòng có khoảng hở TTL `conv_active` (`head_seq_id = 60`, `min_retained_seq_id = 51`, `local_last_seq = 40`) sau khi `DROP PARTITION`; phòng vừa khôi phục backup (`server_epoch = 2 > client_epoch = 1`, `server_head = 1000 < local_last_seq = 1500`).
  - *Act*: Chạy `SyncWatermarks` trên Server & `WatermarkSyncEngine::run_catchup` 2 lần liên tiếp (kiểm tra idempotency) trên `core-sdk`; thử chèn marker sai `chk_messages_marker_seq` (`seq_sub_order=1, seq_id=NULL`).
  - *Assert*: Phòng im lặng > 30 ngày trả **`UP_TO_DATE`** (`0` báo động giả); phòng hụt TTL trả `SYNC_GAP_EXPIRED`, giữ lịch sử cũ và chèn đúng 1 marker; phòng tăng epoch trả `TIMELINE_EPOCH_RESET`, đóng nhánh `epoch=1`, chèn đúng 1 marker tại `(epoch=2, seq_id=0, seq_sub_order=1)` và kéo tiếp tin mới; `chk_messages_marker_seq` chặn cứng `seq_id=NULL`. (`PASS`)

- **`TC-US015-01..04` & `TC-US016-01..04` (`US-015`, `US-016` — FTS5 `vi_norm` 100k Tiếng Việt & Offline Outbox / Backoff)**:
  - *Arrange*: CSDL SQLite **100.000 tin nhắn tiếng Việt** (chứa `"đồng bộ dữ liệu ĐỒNG HỒ..."`); hàng đợi `outbox` ngoại tuyến có tin lỗi `403` xen kẽ tin hợp lệ.
  - *Act*: Chạy 120 truy vấn FTS5 không dấu/có dấu (`"dong bo"`, `"dong ho"`, `"ĐỒNG BỘ dữ liệu"`, `"\"dong\"* OR -ho"`), truy vấn toàn ký tự đặc biệt `"*** --- ???"` và `jump_to_context`; chạy đẩy `outbox` & đo chu kỳ `ReconnectBackoff`.
  - *Assert*:
    - `TC-US015-02..04`: Khớp chính xác `đ/Đ ↔ d` kèm highlight `<b>ĐỒNG</b>`, `"*** --- ???"` trả ngay `Ok(vec![])` không chạm SQLite (`< 0.1 ms`), thu hồi xóa sạch khỏi FTS5, `jump_to_context` chỉ nạp cửa sổ nhỏ (`PASS`).
    - `TC-US015-01` (Độ trễ FTS5 100k tin sau tối ưu `BUG-P1-002` tại `7c61d9a`): Chế độ `--release` đạt **`P50 = 4.265 ms`**, **`P95 = 20.520 ms`** (`≤ 30.0 ms` Desktop SLO), **`P99 = 24.759 ms`**, `Max = 24.786 ms` (`PASS`).
    - `TC-US016-01..04`: Tin `403` bị cô lập `FAILED_NO_PERMISSION` không chặn tin sau; Backoff tăng mũ `500 ms → 30 s` kèm `±30%` jitter và reset ngay khi đổi mạng (`PASS`).

---

### Nhóm C — Bảo Mật Hạ Tầng, Zero-PII, TTL GC, Graceful Shutdown & Vận Hành (`US-034`..`US-042`)

- **`TC-US034-01..03` & `TC-US036-01..04` (`US-034`, `US-036` — Argon2id `Semaphore(2)` Flood, Lockout & Zero-PII Logs)**:
  - *Arrange*: `Argon2Hasher` khóa `32 MiB × Semaphore(2)`; subscriber thu toàn bộ dòng log JSON trong suốt chu kỳ đăng ký, đăng nhập sai 6 lần, gửi tin, upload media.
  - *Act*: Bắn đồng loạt lũ đăng nhập vượt trần semaphore + thử sai mật khẩu 6 lần liên tiếp; quét toàn bộ JSON log đối chiếu mật khẩu, JWT, Refresh Token, nội dung chat và email đầy đủ.
  - *Assert*: Semaphore giữ cứng tối đa 2 phép băm đồng thời (yêu cầu dư nhận `503 SERVICE_UNAVAILABLE` fail-fast, không OOM), sai > 5 lần bị khóa tạm tăng dần + ghi `audit_logs`; quét log ghi nhận **`0` lần lộ PII/bí mật (`0%` PII)**. (`PASS`)

- **`TC-US038-01..04`, `TC-US039-01..03` & `TC-US040-01..04` (`US-038`..`US-040` — Partition Drop, Slow-Consumer & Graceful Shutdown)**:
  - *Arrange*: Phân vùng quá hạn trên PostgreSQL 18; `WsSendQueue` chạm trần per-conn/global; phiên WS đang bắn tin `in-flight` + `ws_load_harness.py` chạy trên `chat-gateway` release.
  - *Act*: Chạy `update_min_retained_for_partition` + `DETACH PARTITION CONCURRENTLY` + `DROP TABLE`; đẩy khung `TypingIndicator` và `Normal` vượt trần bộ đệm; gọi `initiate_drain` + `RunningGateway::shutdown` giữa lúc đang gửi tin.
  - *Assert*: `DETACH PARTITION CONCURRENTLY` hoàn tất trong **`9.645 ms` (`< 50 ms`)** không khóa ghi, bảo toàn `last_read_seq_id` và `message_tombstones`; Slow-Consumer ưu tiên vứt `TypingIndicator` trước rồi ngắt kết nối trả `GlobalWsSendBufferBytes` về đúng **`0` byte**; khi Drain `/readyz` trả **`503`**, Client nhận `ServerDraining(jitter 1..15s)` và **`100%` tin đã nhận `SendMessageAck` nằm an toàn trong PostgreSQL (`0%` mất tin ACK)**. (`PASS`)

- **`TC-US041-01..04` (`US-041` — Probes, Loopback `/metrics` & Nginx Edge Isolation)**:
  - *Arrange*: Container `chat-videocall-nginx-1` (`127.0.0.1:9443` L4 SNI → `8443` L7 PROXY protocol) và `TestGateway` hai cổng tách biệt (`http_addr` công khai vs `metrics_addr` nội bộ).
  - *Act*: Chạy `docker exec chat-videocall-nginx-1 nginx -t`; gọi `https://chat.local:9443/metrics` từ bên ngoài và gọi `/healthz`, `/readyz`, `/metrics` trên `TestGateway`.
  - *Assert*: `nginx -t` hợp lệ; truy cập công khai tới `/metrics` qua Nginx nhận **`403 Forbidden`** và trên cổng HTTP public của Gateway nhận **`404 Not Found`**, trong khi cổng nội bộ `metrics_addr` trả `200 OK` chuẩn OpenMetrics. (`PASS`)

- **`TC-US042-01..03` (`US-042` — Admin CLI/`SIGHUP` Reload & Diễn tập Backup/Restore Tăng `timeline_epoch`)**:
  - *Arrange*: `chat-admin-cli` + `AdminSocketState`; CSDL diễn tập `chat_qa_drill` (đã có phân vùng `messages_*` và hội thoại `epoch=1, head=42`) & CSDL trống `chat_qa_empty`.
  - *Act*: Thực thi đủ 5 lệnh Admin (`stats`, `kick`, `revoke`, `reset-password-token`, `config-reload`); chạy `backup-persistent.sh` (AES-256-CBC + SHA-256) rồi chạy `restore-with-epoch-bump.sh` ở cả 3 chế độ: `--dry-run`, khôi phục vào DB trống (`chat_qa_empty`), và khôi phục tại chỗ trên DB đang có phân vùng (`chat_qa_drill`); rà soát cảnh báo lỗi `US-042` AC#3.
  - *Assert*:
    - `TC-US042-01` (Admin CLI 5 lệnh + `SIGHUP`/reload + `kick` xóa ngay `MokaSessionRevocationCache`): **`PASS`**.
    - `TC-US042-02` (Restore + Epoch Bump sau sửa `BUG-P1-001` tại `7c61d9a`): Cả khôi phục vào DB trống (`Scenario A`) lẫn khôi phục tại chỗ trên DB PostgreSQL 18 có sẵn phân vùng `messages_*` (`Scenario B`) đều thoát mã `0`, `0` lỗi ràng buộc kế thừa, `global_timeline_epoch = 2`, `conv_epoch = 2, min_ret = 43, head = 42`, `Tier 3 = 0` (`PASS`).
    - `TC-US042-03` (Cảnh báo Ops khi backup/restore lỗi sau sửa `BUG-P1-003` tại `7c61d9a`): `5/5` tình huống lỗi bắn đúng JSON Zero-PII (`Sev-1` restore / `Sev-2` backup, `0%` lộ passphrase) tới `ALERT_WEBHOOK_URL` và giữ nguyên vẹn bản backup hợp lệ liền trước qua `sha256sum -c` (`PASS`).

---

# Phần II — Ma Trận Ca Kiểm Thử Toàn Diện Giai Đoạn 2 (`WP-20` / Wave 4B.2 → Wave 4C.2 — Nghiệm Thu Vòng 3 @ `a5eb3ac`)

- **Gói công việc**: `WP-20` (Wave 4B → Wave 4B.2 → **Wave 4C.2 Nghiệm Thu Độc Lập Vòng 3**) — Tái Kiểm Định Độc Lập Toàn Diện Giai đoạn 2 & Load Test VPS 2 GB (`qa-wp20` → `qa-reverify-p2` → **`qa-reverify-p2-r3` / `agile-qa`**)
- **Phạm vi truy vết**: **10/10 User Stories GĐ2 (`62 SP`)** (`US-006`, `US-017`..`US-024`, `US-037`) + Hạng mục tồn đọng **`LOW-G3-R2-01`** + Các kịch bản AppSec Wave 4A ([security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md)) + **9 Phát hiện Phản biện Gate 3 Wave 4C (`BLK-G3-P2-01..03`, `HRK-G3-P2-01..03`, `MED-G3-P2-01`, `LOW-G3-P2-01`, `OBS-P2-001`)**

## 3. Bảng Truy Vết 1-1 Tới 10 User Stories Giai Đoạn 2, AppSec & Gate 3 Remediations (Vòng 3 @ `a5eb3ac`)

| Story / Hạng mục | Tên Yêu Cầu | Mã Test Case (`TC-*`) | Tệp Kiểm Thử Tự Động / Mã Nguồn Đối Chiếu | Kết Quả |
| :--- | :--- | :--- | :--- | :---: |
| **`US-006`** | Xóa Tài khoản Ẩn danh Hóa, Chuyển `OWNER` & Báo cáo Vi phạm (Store Safety) | `TC-US006-01..04` | [store_safety_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/store_safety_test.rs), [phase2_appsec_abuse_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase2_appsec_abuse_test.rs), [phase2_call_and_lifecycle_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase2_call_and_lifecycle_e2e_test.dart) | **PASS** |
| **`US-017`** | Signaling Cuộc gọi 1-1, Glare Deterministic, Đa thiết bị (`BLK-G3-P2-01`), Replay WS Invite (`HRK-G3-P2-03`), `CALL_EVENT` & GCRA `5/min` | `TC-US017-01..07` | [push_and_signaling_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/push_and_signaling_test.rs) (`2/2` live tests), [call_events_tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/call_events_tests.rs), [phase2_appsec_abuse_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase2_appsec_abuse_test.rs), [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) | **PASS** *(Đóng `BLK-G3-P2-01`, `HRK-G3-P2-03`)* |
| **`US-018`** | Gọi Thoại 1-1 P2P Opus + STUN/`coturn` TURN-TLS `443` L4 SNI + Bridge Native + `Connecting -> Active` (`BLK-G3-P2-03`) | `TC-US018-01..05` | [calls_and_turn_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/calls_and_turn_test.rs), [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py), [webrtc_media_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/webrtc_media_bridge.dart), [platform_bridges_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/shared/platform_bridges_test.dart) | **PASS** *(Đóng `BUG-P2-001..002`, `BLK-G3-P2-03`)* |
| **`US-019`** | Gọi Video 1-1 P2P VP9/H.264, `Texture` 0-Copy (`1..=4096`), Fallback Audio-First, Root `AppCallCoordinator` (`BLK-G3-P2-02`) & Tên phòng thật (`MED-G3-P2-01`) | `TC-US019-01..06` | [app_call_coordinator.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/app_call_coordinator.dart), [chat_room_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/chat/chat_room_page.dart), [call_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/call/call_page.dart), [phase2_call_and_lifecycle_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase2_call_and_lifecycle_e2e_test.dart) | **PASS** *(Đóng `BUG-P2-002`, `SEC-G2-L03`, `BLK-G3-P2-02`, `MED-G3-P2-01`)* |
| **`US-020`** | Điều khiển Mic/Cam/Route, ICE Restart Chuyển Mạng & CallKit 10s Cleanup (`BLK-G3-P2-03`) | `TC-US020-01..05` | [call_fsm/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/call_fsm/mod.rs), [CallKitAudioController.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/CallKitAudioController.swift), [callkit_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/callkit_bridge.dart), [call_controller_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/call_controller_test.dart) | **PASS** *(Đóng `BUG-P2-003`, `BLK-G3-P2-03`)* |
| **`US-021`** | iOS PushKit + CallKit Đồng Bộ Tức Thì, Sync Cached VoIP Token & `caller_user_id` (`HRK-G3-P2-03`), Zero-PII VoIP Payload & Chặn `user_blocks` | `TC-US021-01..06` | [push_and_signaling_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/push_and_signaling_test.rs), [PushKitCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/PushKitCallBridge.swift), [callkit_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/callkit_bridge.dart), [call_os_event_router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_os_event_router.dart) | **PASS** *(Đóng `BUG-P2-003`, `HRK-G3-P2-03`)* |
| **`US-022`** | Android 14+ FGS `microphone`/`camera`, Telecom, Full-Screen Intent, `callerUserId` (`HRK-G3-P2-03`) & Permission Wizard | `TC-US022-01..05` | [AndroidManifest.xml](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/AndroidManifest.xml), [IncomingCallPushService.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/IncomingCallPushService.kt), [AndroidCallChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/AndroidCallChannel.kt), [android_call_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/android_call_bridge.dart), [platform_bridges_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/shared/platform_bridges_test.dart) | **PASS** *(Đóng `BUG-P2-004`, `HRK-G3-P2-03`)* |
| **`US-023`** | Thông báo Native Desktop (Windows `NIF_MESSAGE` `HRK-G3-P2-01`, macOS, Linux Wayland/D-Bus) & Luật DND/Active Room | `TC-US023-01..05` | [desktop_notification_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/desktop_notification_bridge.dart), [DesktopCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/DesktopCallBridge.swift), [desktop_call_bridge.cc](file:///D:/Project/Idea/chat_videocall/client/linux/desktop_call_bridge.cc), [desktop_call_bridge.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/desktop_call_bridge.cpp), [flutter_window.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/flutter_window.cpp) | **PASS** *(Đóng `BUG-P2-004`, `HRK-G3-P2-01`)* |
| **`US-024`** | Tối ưu Pin Di động: Ngắt WS Chạy Nền (`0` Frame 30s), Active-Call Guard & Early NAT Cut | `TC-US024-01..03` | [mobile_battery_proxy_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/mobile_battery_proxy_test.rs), [ws_client/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/ws_client/tests.rs) | **PASS** |
| **`US-037`** | Hạ tầng `coturn` HMAC-SHA1, Quota/Bandwidth, SSRF `denied-peer-ip` (IPv4+IPv6), L4 TLS SNI `443` & Alias `.env.example`/CIDR (`HRK-G3-P2-02`, `LOW-G3-P2-01`) | `TC-US037-01..06` | [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf), [config_tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/config_tests.rs), [real_ip_tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/middleware/real_ip_tests.rs), [calls_and_turn_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/calls_and_turn_test.rs), [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) | **PASS** *(Đóng `BUG-P2-001`, `SEC-G2-L01`, `HRK-G3-P2-02`, `LOW-G3-P2-01`)* |
| **`LOW-G3-R2-01`** | Đóng hạng mục lưu trữ nội bộ Android `context.filesDir` qua `platform_storage` | `TC-G3R2-01` | [PlatformStorageChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/PlatformStorageChannel.kt), [platform_storage_paths.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/platform_storage_paths.dart) | **PASS** |

---

## 4. Đặc Tả Chi Tiết Ca Kiểm Thử Giai Đoạn 2 Theo Mô Hình AAA (`Arrange – Act – Assert`)

### Nhóm D — Signaling 1-1, STUN/`coturn` TURN-TLS 443 L4 SNI & Anti-Relay Abuse (`US-017`, `US-018`, `US-019`, `US-037`)

- **`TC-US017-01..05` (`US-017` — Signaling 1-1, Glare Tie-breaker, Sibling Suppression, BOLA Guard & GCRA `5/min`)**:
  - *Arrange*: Khởi chạy `TestGateway` trên PostgreSQL 18.7 thật + chạy tải `30` cặp gọi đồng thời trên `2.000` WS (`phase2_call_load_harness.py`).
  - *Act*: Thực hiện trọn vòng đời `CallInvite -> CallRinging -> CallAnswer -> CallIceCandidate -> CallMediaStateUpdate -> CallHangup`; tạo xung đột Glare đồng thời giữa 2 phía (so sánh UUIDv7 nhỏ hơn thắng); trả lời trên 1 thiết bị để kiểm tra dập chuông thiết bị phụ (`ANSWERED_ELSEWHERE` + push cancel); để hết hạn 45s không bắt máy; dùng kẻ tấn công thứ 3 (`Mallory`) thử chiếm quyền `CallAnswer`/`CallHangup`/`CallIceCandidate` (BOLA); gọi quá `5` cuộc/phút/user; kiểm tra `user_blocks` 2 chiều.
  - *Assert*: Vòng đời signaling hoàn tất chuẩn, ghi đúng `1` bản ghi `CALL_EVENT` vào phân vùng `messages` kèm thời lượng; Glare giải quyết tất định không treo; thiết bị phụ tắt chuông ngay; BOLA bị chặn cứng `FORBIDDEN`; vượt ngưỡng `5/min` bị chặn `RATE_LIMITED`; `user_blocks` chặn cả `CallInvite` lẫn push hai chiều. (`PASS`)

- **`TC-US018-01..04` & `TC-US037-01..04` (`US-018`, `US-037` — `GET /api/v1/calls/ice-servers`, `coturn:3478`, L4 TLS SNI `:9443 -> coturn:5349` & SSRF `denied-peer-ip`)**:
  - *Arrange*: `chat-gateway` (`TURN_SHARED_SECRET=CHANGE_ME_TURN_HMAC_SECRET`), `coturn:4.6.3` (`user: "65534:65533"`, `/etc/coturn/certs/privkey.pem` `0640 0:65533`, `use-auth-secret`, `max-bps=3000000`, `user-quota=12`, `total-quota=120`, `stale-nonce=600`, 13 dải `denied-peer-ip` gồm cả `::` & `::ffff:0:0-::ffff:ffff:ffff`), `nginx` L4 SNI `turn.example.com` trên `127.0.0.1:9443 -> coturn:5349`.
  - *Act*: Gọi `GET /api/v1/calls/ice-servers` (kiểm tra HMAC-SHA1 `timestamp:user_id`, TTL `43.200s`, GCRA `10 req/min/user`, chặn phiên `SESSION_REVOKED`); dùng thông tin xác thực thật gửi gói RFC 5389/5766 STUN Binding + TURN Allocate + `CreatePermission(127.0.0.1)` + `CreatePermission(10.0.0.1)` lên `coturn:3478` (UDP/TCP) và qua TLS SNI `turn.example.com` tới `127.0.0.1:9443`; đối soát `WebRtcMediaBridge.dart` với 5 OS native (`IosWebRtcMediaChannel.swift`, `WebRtcMediaChannel.kt`, `MacOsWebRtcMediaChannel.swift`, `platform_media_channels.cc`, `platform_media_channels.cpp`).
  - *Assert*:
    - `TC-US037-01,03,04` (`ice-servers` HMAC + `coturn:3478` UDP/TCP + SSRF guard): Cấp phát địa chỉ relay thành công trên `:3478` (`udp_stun=True`, `udp_alloc=True`, `tcp_stun=True`), từ chối chính xác **`403 Forbidden IP`** cho cả `127.0.0.1` và `10.0.0.1` (`PASS`).
    - `TC-US018-03` & `TC-US037-02` (`turns:turn.example.com:443?transport=tcp` L4 SNI -> `coturn:5349` sau sửa `BUG-P2-001` tại `192f14d`): Bắt tay TLS SNI và cấp phát TURN relay qua cổng `9443 -> 5349` thành công 100% (**`tls_sni_stun=True`**, **`tls_sni_alloc=True`**, **`tls_sni_ssrf_403(127.0.0.1=True, 10.0.0.1=True)`**, `err=none`) (`PASS`).
    - `TC-US018-01..02` & `TC-US019-01..04` (Cầu nối `chat.videocall/webrtc_media` 5 OS sau sửa `BUG-P2-002` tại `4e1fdc0` & `cdd31f3`): FSM Rust (`core-sdk/src/call_fsm`) và toàn bộ 13/13 phương thức `webrtc_media` trên cả 5 OS native hoạt động đồng bộ, kẹp kích thước texture `1..=4096` (`SEC-G2-L03`), tự động cấp phát/thu hồi `localTextureId`/`remoteTextureId`, `rebindSession` và sinh SDP DTLS-SRTP chuẩn (`PASS`).

---

### Nhóm E — Trải Nghiệm OS Native 5 Nền Tảng, Tối Ưu Pin & Store Safety (`US-006`, `US-020`..`US-024`, `LOW-G3-R2-01`)

- **`TC-US020-01..04` & `TC-US021-01..04` (`US-020`, `US-021` — ICE Restart, PushKit Zero-PII & Hợp đồng CallKit iOS)**:
  - *Arrange*: Kiểm thử `push_and_signaling_test.rs` (payload APNs VoIP `apns-push-type: voip`, `apns-priority: 10`, Zero-PII), `call_fsm` (ICE Restart 20s & stale push > 45s), và đối soát trực tiếp `callkit_bridge.dart` / `call_os_event_router.dart` ↔ `PushKitCallBridge.swift` / `CallKitAudioController.swift`.
  - *Act*: Kiểm tra luồng PushKit đồng bộ `reportNewIncomingCall`, luồng báo kết nối thành công `markCallConnected` hủy watchdog 10s, luồng gọi đi `startOutgoingCall`, `setMuted`, `getVoipPushToken` và luồng nhận sự kiện `EventChannel('chat.videocall/callkit_events')`.
  - *Assert*: Server PushKit Zero-PII, `Info.plist` (`voip`, `audio`, `NSCameraUsageDescription`, `NSMicrophoneUsageDescription`), lưu trữ riêng tư iOS, và hợp đồng 2 chiều `CallKitBridge.dart` ↔ `PushKitCallBridge.swift` (`startOutgoingCall`, `markCallConnected` hủy watchdog 10s, `callkit_events` gồm `voip_token_updated`, `incoming_push`, `network_lost_timeout`) đều khớp 100% và vượt qua kiểm thử tự động (`65/65` Flutter tests PASS — đã đóng `BUG-P2-003`). (`PASS`)

- **`TC-US022-01..04`, `TC-US023-01..04` & `TC-G3R2-01` (`US-022`, `US-023`, `LOW-G3-R2-01` — Android 14+ FGS/Telecom, Desktop Notifications & `filesDir`)**:
  - *Arrange*: Đối soát `AndroidManifest.xml`, `CallForegroundService.kt`, `ChatConnectionService.kt`, `IncomingCallPushService.kt`, `AndroidCallChannel.kt`, `PlatformStorageChannel.kt`, `DesktopCallBridge.{swift,cc,cpp}` với `android_call_bridge.dart`, `desktop_notification_bridge.dart`, `call_os_event_router.dart`, `platform_storage_paths.dart`.
  - *Act*: Kiểm tra quyền FGS Android 14+, tra cứu `getAppFilesDir`, kiểm tra hàm quyền thông báo `hasNotificationPermission` trên `PermissionHealthWizardCard`, kiểm tra luật DND/phòng active và luồng bấm Accept/Decline/Click trên thông báo Android (`android_call_events`) & Desktop (`desktop_notify_events`).
  - *Assert*:
    - `TC-G3R2-01`: `PlatformStorageChannel.kt` trả đúng `context.filesDir.absolutePath` cho `getAppFilesDir` (`PASS` — đóng `LOW-G3-R2-01`).
    - `TC-US022-01,03` & `TC-US023-03,04`: Khai báo FGS Android 14+ động (`microphone` vs `microphone|camera`), fallback Wayland `XDG_ACTIVATION_TOKEN` / D-Bus missing daemon và hàm `shouldNotify` (chặn DND & phòng đang mở foreground) đạt chuẩn (`PASS`).
    - `TC-US022-02,04` & `TC-US023-01,02` (sau sửa `BUG-P2-004` tại `4e1fdc0` & `cdd31f3`): `AndroidCallBridge` gọi đúng `'hasNotificationPermission'`, quản lý trọn vòng đời `registerTelecomConnection`/`endTelecomConnection`/`showIncomingCallNotification`/`dismissIncomingCallNotification`; `CallController` & `CallOsEventRouter` subscribe đầy đủ `EventChannel('chat.videocall/android_call_events')` và `EventChannel('chat.videocall/desktop_notify_events')` (kích hoạt phòng mục tiêu khi `notification_clicked` trên Desktop) (`PASS`).

- **`TC-US024-01..03` (`US-024` — Ngắt WS Chạy Nền `0` Frame 30s, Active-Call Guard & Early NAT Cut)**:
  - *Arrange*: Khởi chạy máy chủ WS cục bộ đo đếm chính xác từng khung đến trong [mobile_battery_proxy_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/mobile_battery_proxy_test.rs).
  - *Act*: (1) Chuyển app mobile sang nền (`set_app_execution_mode(MobileBackground)`) khi không có cuộc gọi và lắng nghe suốt `30` giây, sau đó quay lại Foreground; (2) Chuyển sang nền khi đang có cuộc gọi P2P active (`active_call_guard = true`); (3) Cắt kết nối NAT sớm ở giây thứ 5 để kiểm tra `AdaptiveHeartbeatTracker`.
  - *Assert*: Suốt `30s` ở nền phát sinh **`0` khung mạng (`0` wakeup timer)** và tự đồng bộ lại khi lên Foreground (`50,14s` thực thi thực tế); khi đang gọi P2P ở nền WS giữ nguyên kết nối không bị ngắt; khi đứt NAT sớm bậc thang nhịp tim hạ nấc an toàn và reset khi đổi mạng. (`PASS`)

- **`TC-US006-01..04` (`US-006` — Báo cáo Vi phạm GCRA `10/h` & Xóa Tài khoản Ẩn danh Hóa / Chuyển `OWNER`)**:
  - *Arrange*: Live PostgreSQL 18.7 (`store_safety_test.rs`, `phase2_appsec_abuse_test.rs`) + UI Flutter (`report_abuse_dialog.dart`, `delete_account_dialog.dart`, `phase2_call_and_lifecycle_e2e_test.dart`).
  - *Act*: Gửi báo cáo vi phạm hợp lệ, thử tự báo cáo chính mình, bắn quá `10` báo cáo/giờ/user; gọi `POST /api/v1/users/me/delete` với mật khẩu sai rồi mật khẩu đúng khi user đang là `OWNER` của nhóm có `ADMIN`/`MEMBER` và đang có phiên thiết bị hoạt động.
  - *Assert*: Tự báo cáo bị chặn `400`, báo cáo thứ 11 bị chặn `429 RATE_LIMITED`, `audit_logs` không chứa PII; xóa tài khoản bắt xác nhận mật khẩu, chuyển nguyên tử quyền `OWNER` cho `ADMIN`/thành viên lâu nhất (hoặc đóng nhóm đơn độc), thu hồi tức thì toàn bộ thiết bị (`revoked_sessions`), ẩn danh hóa hồ sơ thành `"Người dùng đã xóa"` và giải phóng `email`/`username` để đăng ký lại hợp lệ. (`PASS`)

---

### Nhóm F — Kiểm Thử Chống Hồi Quy Xuyên Tầng Gate 3 (`BLK-G3-P2-01..03`, `HRK-G3-P2-01..03`, `MED-G3-P2-01` — Vòng 3 @ `a5eb3ac`)

- **`TC-US017-06..07` (`BLK-G3-P2-01` & `HRK-G3-P2-03` — Không dội `CallAnsweredElsewhere`/`CallReject` vào thiết bị thắng & Replay `CallInvite` khi Callee thức dậy nối `/v1/ws`)**:
  - *Arrange*: Live PostgreSQL 18.7 (`push_and_signaling_test.rs` `2/2` tests), `core-sdk` (`call_events_tests.rs` `3/3` tests), Flutter (`call_controller_test.dart`), và `phase2_call_load_harness.py` (thu nhận frame `56`).
  - *Act*: (1) Khi `bob_d1` trả lời hoặc từ chối cuộc gọi, gửi kèm `Ping` và kiểm tra luồng WS của `bob_d1` không nhận `CallAnsweredElsewhere` hay `CallReject`/`CallCancel` dội ngược, đồng thời bơm `ANSWERED_ELSEWHERE` có `winning_device_id == local_device_id` vào `CallFsm`/`core-sdk`/`CallController`; (2) Khi `bob` đang có `0` kết nối WS lúc Alice gửi `CallInvite(sdp_offer)`, cho `bob` thức dậy mở `/v1/ws`, sau đó cho thiết bị phụ mở tiếp sau khi đã `CallAnswer` hoặc `CallReject`.
  - *Assert*: (1) Thiết bị thắng `bob_d1` giữ nguyên trạng thái `Active` (`0` frame dội ngược trên cả test tích hợp lẫn 30 cuộc gọi P2P đồng thời dưới tải `2.000` WS), chỉ thiết bị phụ `bob_d2` nhận `CallAnsweredElsewhere` / `CallCancel`; (2) Khi `bob` vừa mở `/v1/ws` trong lúc cuộc gọi đang `Ringing`, server tự động phát lại đúng `CallInvite` kèm `sdp_offer`, cập nhật `"peer"` placeholder sang `caller_user_id` thật và không phát lại sau khi đã `CallAnswer` hoặc `CallReject`. (`PASS`)

- **`TC-US019-05..06` & `TC-US020-05` (`BLK-G3-P2-02`, `BLK-G3-P2-03`, `MED-G3-P2-01` — `AppCallCoordinator` gốc ứng dụng, tự chuyển `Connecting -> Active` hủy Watchdog `10s` & Tên đối phương thật từ `ChatRoomPage`)**:
  - *Arrange*: Mount trực tiếp `ChatClientApp` trong [phase2_call_and_lifecycle_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase2_call_and_lifecycle_e2e_test.dart#L341-L736) mà không gọi tay `callControllerProvider`, đứng tại `ConversationListPage` với phiên đã đăng nhập.
  - *Act*: (1) Kiểm tra đồng bộ `getVoipPushToken()` ngay khi mount; (2) Phát sự kiện `incomingPush` / `INCOMING_INVITE`, bấm nút *Trả lời* mà **không** bơm sự kiện `MEDIA_CONNECTED` giả; (3) Click thông báo Desktop `notification_clicked` để tự mở `ChatRoomPage` rồi bấm nút gọi đi từ `ChatRoomPage`.
  - *Assert*: `AppCallCoordinator` tự đồng bộ VoIP token, tự đẩy `CallPage` khi có cuộc gọi đến, tự chuyển sang `CallUiPhase.active` và gọi `callKit.reportCallConnected` hủy watchdog `10s` ngay khi `callAnswer` hoàn tất (trong khi vẫn giữ watchdog `10s` nếu `callAnswer` thất bại), tự mở `ChatRoomPage` khi click thông báo Desktop và truyền đúng tên hiển thị của đối phương (`'Minh Châu'`) vào `startOutgoingCall`. (`PASS`)

- **`TC-US023-05` & `TC-US037-05..06` (`HRK-G3-P2-01`, `HRK-G3-P2-02`, `LOW-G3-P2-01` — Windows Tray `NIF_MESSAGE` Callback, Alias `.env.example` & CIDR `TrustedProxies`)**:
  - *Arrange*: Kiểm tra mã nguồn `desktop_call_bridge.{h,cpp}` + `flutter_window.cpp`; chạy [config_tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/config_tests.rs), [real_ip_tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/middleware/real_ip_tests.rs) và khởi chạy `chat-gateway.exe` thực tế bằng bộ biến alias `.env.example` (`GATEWAY_LISTEN_ADDR`, `METRICS_LISTEN_ADDR`, `JWT_ED25519_*_KEY_PEM`, `LOCAL_FS_MEDIA_DIR`, `TRUSTED_PROXY_CIDRS`).
  - *Act*: Đăng ký 160 user qua `POST /api/v1/auth/register` từ proxy `127.0.0.1/32` với header `X-Real-IP: 203.0.113.x` và chạy tải `2.000 WS + 150 msg/s + 30 P2P Calls`.
  - *Assert*: Windows `ShowTrayBalloon` đăng ký `NIF_MESSAGE` (`WM_APP + 0x42`) và `FlutterWindow::MessageHandler` định tuyến click trái/phải/timeout vào `NotifyCallAction` & `notification_clicked`; `GatewayConfig` nạp chính xác toàn bộ alias và dải CIDR IPv4/IPv6 (`160/160` đăng ký HTTP `201`, `0` khóa nhầm IP proxy). (`PASS`)
