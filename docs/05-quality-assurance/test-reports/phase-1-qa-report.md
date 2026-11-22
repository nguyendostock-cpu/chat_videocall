# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 1 (`phase-1-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Giai đoạn**: Giai đoạn 1 (`GĐ1a` + `GĐ1b` — 23 User Stories, 103 SP + `user_blocks` `G1-D3`)
- **Gói công việc**: `WP-11` / Wave 4.5 — Tái Kiểm Định Độc Lập Vòng 3 Sau Kiểm Toán Gate 3 (`qa-reverify` / `agile-qa`)
- **Commit kiểm định**: Vòng 1 `e2ecf54` → Vòng 2 `7c61d9a` → **Vòng 3 (Wave 4.5) `cc01ae7`**
- **Ngày cập nhật**: 2026-11-23
- **PHÁN QUYẾT HIỆN HÀNH (VÒNG 3 @ `cc01ae7`)**: **`[FAIL - CẦN SỬA LỖI]`** *(Còn **02 lỗi mở**: `BUG-P1-004` lỗi Strict Clippy `cognitive_complexity = 20/15` ở `core-sdk` và `BUG-P1-005` lỗi nghẽn `PgPool(20)` trả `1.513/3.002` `SERVICE_UNAVAILABLE` dưới tải thật `2.000` WS xác thực @ `150 msg/s`)*

---

## 1. Tóm Tắt Điều Hành (Executive Summary — Cập Nhật Qua 3 Vòng Kiểm Định)

Qua 3 vòng kiểm định độc lập trên các dịch vụ sống (**PostgreSQL 18.7**, **MinIO/Silo S3**, **Nginx 1.30.7 TLS Edge**, **Rust 1.94**, **Flutter 3.41.5 / FRB v2**):
- **Vòng 1 (`e2ecf54`) & Vòng 2 (`7c61d9a`)**: Đã phát hiện và xác minh đóng thành công 3 lỗi (`BUG-P1-001` khôi phục in-place PG18, `BUG-P1-002` tối ưu FTS5 `ORDER BY fts_messages.rowid DESC`, `BUG-P1-003` cảnh báo Webhook Zero-PII).
- **Kiểm toán Độc lập Gate 3 (`WP-12` @ `9386e52`)**: `agile-critic` phát hiện 9 hạng mục tích hợp đầu-cuối & vận hành (`BLK-G3-01..02`, `HRK-G3-01..04`, `MED-G3-01..03`), đặc biệt chỉ ra điểm mù rằng `ws_load_harness.py` ở Vòng 2 chưa thực hiện bắt tay xác thực `ClientHello(JWT) -> ServerHello`.
- **Vòng 3 (`cc01ae7` — Sau khi hợp nhất Wave 4.5 Stage A + FRB + Stage B)**: `qa-reverify` đã kiểm chứng hộp trắng từng dòng mã, chạy lại toàn bộ **`253/253` bài kiểm thử tự động** (`195` Rust unit + `19` Rust live integration/benchmark + `39` Flutter tests — tất cả đều xanh `100%`) và thực thi kịch bản tải thật `2.000` kết nối WebSocket xác thực Ed25519 JWT trên cơ sở dữ liệu PostgreSQL 18.7 biệt lập (`chat_videocall_qa_2k`, đã dọn sạch hoàn toàn sau phép đo):
  1. **Điểm sáng đã đóng dứt điểm**: `BLK-G3-01`, `BLK-G3-02`, `HRK-G3-01`, `HRK-G3-03`, `MED-G3-01..03` cùng phần CI/Docker/Harness của `HRK-G3-04` và toàn bộ logic nghiệp vụ của `HRK-G3-02` đều hoạt động chính xác. Khi duy trì **`2.000` phiên WS đã xác thực ở chế độ Idle/Keepalive (`--rate 0`)**, máy chủ đạt **`2000/2000` kết nối sống (`ws_active_connections = 2000`), `0` lỗi, RAM `WorkingSet = 384,48 MiB` (`<= 420 MiB`)**.
  2. **Hai lỗi thực tế phát hiện ở Vòng 3 chặn mở cổng Gate 3**:
     - **`BUG-P1-004` (`Sev-2 / Major` — `core-sdk`)**: Lệnh `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` thất bại (`Exit 101`) tại `core-sdk/src/api/event_bridge.rs:246` (`async fn handle_live_message_deliver` có `cognitive_complexity = 20/15`).
     - **`BUG-P1-005` (`Sev-1 / Blocker` — `server`)**: Khi bơm tải thật **`2.000` WS xác thực @ `150 msg/s` trong `20s`** (`3.002` khung `SendMessageRequest`), dù `chat-gateway` không sập, không rớt kết nối (`authenticated = 2000`, `close_1008 = 0`, `early_closes = 0`) và giữ `Peak Working Set = 406,70 MiB <= 420 MiB`, nhưng chỉ có **`1.488` tin nhận được `SendMessageAck`**, còn **`1.513` tin (`50,4%`) bị từ chối với `ErrorFrame SERVICE_UNAVAILABLE`** (`sqlx::Error::PoolTimedOut` sau `5s`) và độ trễ leo lên **`p50 = 2.275,46 ms`, `p99 = 9.072,87 ms`**. Nguyên nhân gốc rễ nằm ở việc mỗi lệnh `SendMessage` hiện mượn `PgPool(20)` tới **4–5 lần**, thực hiện **15 vòng lặp SQL tuần tự** (gồm cả `get_detail` kéo 100 hồ sơ thành viên nhóm) và **2 lần `COMMIT` WAL đồng bộ** trước khi trả ACK.

Chi tiết phân tích nguyên nhân gốc rễ và hướng sửa dứt điểm được ghi nhận tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md).

---

## 2. Tổng Hợp Kết Quả Thực Thi Bộ Kiểm Thử Vòng 3 (Tại Commit `cc01ae7`)

| Hạng Mục / Bộ Kiểm Thử | Lệnh Thực Thi | Kết Quả | Chi Tiết Đo Thực Tế |
| :--- | :--- | :---: | :--- |
| **Định dạng, `CRLF = 0` & Chính sách Kiến trúc (Win + Linux)** | `cargo fmt --all -- --check` + `check-dependency-policy.{ps1,sh}` + quét `CR` toàn repo | **PASS** | `0` lỗi format; `0` vi phạm trên đủ 5 cổng VSA/FSD & trần `<= 400` dòng; `CR_COUNT = 0` (`100% LF`). |
| **Phân tích Tĩnh Nghiêm ngặt (`Strict Clippy`)** | `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **FAIL** | **`Exit 101`** (`BUG-P1-004`): duy nhất 1 lỗi `cognitive_complexity (20/15)` tại `core-sdk/src/api/event_bridge.rs:246` (`handle_live_message_deliver`). Toàn bộ 5 crate còn lại đạt `0` cảnh báo. |
| **Rust Unit Tests & Doc Tests** | `cargo test --workspace --lib --bins` + `cargo test --workspace --doc` | **PASS** | **`195/195` passed (`100%`)**: `chat-admin-cli` (`3`), `chat-common` (`16`), `chat-gateway` (`78`), `chat-proto` (`2`), `chat-sync-engine` (`30`), `core-sdk` (`66`); Doc-tests: `0` lỗi. |
| **Rust Live Integration & Benchmark Tests (PG 18.7 + MinIO)** | `TEST_REQUIRE_LIVE_DB=1` trên `chat-sync-engine --tests`, `chat-gateway --tests`, `core-sdk --test sync_epoch_and_tombstone_test` & `--release` `fts_100k_benchmark_test` | **PASS** | **`19/19` passed (`100%`)**: `sync-engine` (`3/3`), `gateway` (`13/13`), `sync_epoch_and_tombstone` (`2/2`), `fts_100k_benchmark` (`1/1`: `cold_start = 26,25 ms`, `P50 = 4,165 ms`, `P95 = 17,334 ms`). |
| **Flutter Format, Analyze & Widget/Bridge/Bootstrap/E2E Tests** | Docker `chat-flutter-sdk:local`: `dart format` + `flutter analyze --fatal-infos --fatal-warnings` + `flutter test` | **PASS** | `71` file đúng chuẩn format (`0 changed`), `No issues found!`, **`39/39` tests passed** (tăng từ 30 ở Vòng 2 nhờ bổ sung [bootstrap_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/app/bootstrap_test.dart) và mở rộng `sdk_bridge_test.dart` / `session_and_message_test.dart`). |
| **Docker Nginx TLS Edge (`nginx.docker.conf`)** | `docker exec chat-videocall-nginx-1 nginx -t` | **PASS** | `syntax is ok` / `test is successful` (upstream động qua Docker DNS `127.0.0.11` tới `chat-gateway:8080`). |
| **Tải 2.000 WS Đã Xác Thực — Idle / Keepalive (`--rate 0`)** | `ws_load_harness.py --connections 2000 --rate 0 --duration 12 --tokens-file ws_tokens.jsonl` | **PASS** | `connected=2000`, **`authenticated=2000`**, `/metrics` `ws_active_connections=2000`, `error_frames=0`, `close_1008=0`, `early_closes=0`, Peak RAM `WorkingSet = 384,48 MiB` (`Private = 379,90 MiB`). |
| **Tải 2.000 WS Đã Xác Thực — Bơm Tải `150 msg/s` (`20s`)** | `ws_load_harness.py --connections 2000 --rate 150 --duration 20 --tokens-file ws_tokens.jsonl` | **FAIL** | `authenticated=2000`, `ws_active_connections=2000`, `close_1008=0`, `early_closes=0`, Peak RAM = `406,70 MiB` (`398,91 MiB` Private); **nhưng `frames_sent=3002`, `acks_received=1488`, `error_frames=1513` (`SERVICE_UNAVAILABLE`), `p99=9.072,87 ms`** (`BUG-P1-005`). |
| **Hậu Kiểm Dọn Sạch Môi Trường Sau Kiểm Thử Tải** | Kiểm tra `Get-Process chat-gateway`, file token tạm & `pg_database` trên `chat-videocall-postgres-1` | **PASS** | `0` tiến trình `chat-gateway` sót lại; đã xóa sạch `ws_tokens.jsonl`; đã `DROP DATABASE chat_videocall_qa_2k` (trên Postgres chỉ còn đúng `chat_videocall` và `postgres`). |

---

## 3. Bảng Số Liệu Đo Đạc Thực Tế Vòng 3 (Benchmarks, Concurrency, Security & Authenticated Load)

> [!IMPORTANT]
> **Bối cảnh môi trường đo trung thực**: Thực thi trên máy chủ thử nghiệm **Windows 11 x86_64 + Docker Desktop (WSL2 Hyper-V `ext4.vhdx`)**:
> - `chat-gateway.exe` (`--release`), `ws_auth_tokens.exe` (`--release`) và `core-sdk` (`--release`) chạy native trên Windows 11.
> - `postgres:18.7-alpine` (`127.0.0.1:15432`), `pgsty/silo` (`127.0.0.1:9000`) và `nginx:1.30.7-alpine` (`127.0.0.1:8443/9443`) chạy trong container Docker WSL2 trên ổ ảo `ext4.vhdx` (nơi mỗi lệnh `fdatasync` WAL tốn trung bình `10–150 ms` theo log checkpoint PostgreSQL).

| Chỉ Số Đo Lường | Ngưỡng Mục Tiêu (SLO) | Kết Quả Đo Thực Tế Vòng 3 (`cc01ae7`) | Trạng Thái |
| :--- | :--- | :--- | :---: |
| **SQLite 5.000 Batched Writes + 4 Concurrent Readers** | `SQLITE_BUSY = 0` | **`0` lỗi `SQLITE_BUSY`** | **PASS** |
| **SQLite Cold-Start (DB 100.000 tin, 20 phòng, `--release`)** | `≤ 800 ms` Desktop | **`26,25 ms`** (Vòng 2: `28,91 ms`) | **PASS** |
| **SQLite FTS5 `vi_norm` 100.000 Tin Tiếng Việt (`--release`)** | `P95 ≤ 30 ms` Desktop | **`P50 = 4,165 ms`, `P95 = 17,334 ms`, `P99 = 20,466 ms`, `Max = 21,942 ms`** | **PASS** |
| **Graceful Shutdown Đang Gửi Tin (`load_and_drain_test`)** | `0%` mất tin đã ACK | **`20/20` tin đã ACK lưu bền vững trong PG18 (`0,00%` loss)**; E2E 1-1 (`debug`): `ack_p50 = 124,34 ms`, `ack_p95 = 180,27 ms`, `ack_p99 = 186,07 ms` | **PASS** |
| **RAM `chat-gateway.exe` (`--release`) Theo Mức Tải WS Xác Thực** | Peak RSS `≤ 420 MiB` | • Idle (`0` WS): **`11,88 MiB`** Working Set (`2,64 MiB` Private)<br>• Idle `2.000` WS xác thực (`--rate 0`): **`384,48 MiB`** Working Set (`379,90 MiB` Private)<br>• Đỉnh `2.000` WS xác thực @ `150 msg/s`: **`406,70 MiB`** Working Set (`398,91 MiB` Private) | **PASS** |
| **Tổng RAM Cụm Dịch Vụ Sống Ở Đỉnh Tải `2.000` WS** | Tổng Peak RSS toàn VPS `≤ 1.400 MB` | `chat-gateway` (`406,70 MiB`) + `postgres:18.7` (`138,40 MiB`) + `nginx:1.30.7` (`25,96 MiB`) = **`571,06 MiB`** *(cộng cả `minio` `102,10 MiB` = `673,16 MiB`)* | **PASS** |
| **Metrics Prometheus & Admin Socket Ở Đỉnh `2.000` WS** | `ws_active_connections == 2000` | `/metrics`: **`ws_active_connections = 2000`**, **`ws_sessions_authenticated_total = 2000`**; `/admin/v1/stats`: `active_ws_connections = 2000`, `global_ws_send_buffer_bytes` đỉnh = `330.082 B` (`~322 KiB << 64 MiB`) | **PASS** |
| **Thông Lượng & Độ Trễ `2.000` WS @ `150 msg/s` (`20s`)** | `error_frames = 0`, `acks == frames_sent`, `P99 ≤ 80 ms` | `frames_sent = 3002`, **`acks_received = 1488`** (`1.489` dòng PG `messages`), **`error_frames = 1513` (`SERVICE_UNAVAILABLE`)**, `rtt_ms`: **`p50 = 2.275,46 ms`, `p95 = 4.039,65 ms`, `p99 = 9.072,87 ms`, `max = 14.327,80 ms`** | **FAIL** (`BUG-P1-005`) |
| **Thăm Dò Cô Lập `100` WS @ `100 msg/s` (`10s`)** | Kiểm tra thông lượng không nghẽn | `frames_sent = 1000`, `acks_received = 262` (trước khi đóng sau 1s drain), `error_frames = 0`, `rtt_ms`: `p50 = 6.251,44 ms, p95 = 8.628,61 ms, p99 = 8.846,55 ms` → khẳng định nghẽn cổ chai ở **15 SQL RTT + 4–5 lần mượn `PgPool(20)` + 2 WAL commits trên mỗi tin nhắn**, không phải do số lượng 2.000 socket | **FAIL** (`BUG-P1-005`) |

---

## 4. Kết Luận & Điều Kiện Tái Nghiệm Thu Đóng Cổng Gate 3

1. **8/9 hạng mục từ báo cáo phản biện Gate 3 (`WP-12`)** về khởi chạy Flutter/FRB (`BLK-G3-01`), khôi phục phiên Local-First offline (`BLK-G3-02`), bảo mật Media chống IDOR chéo phòng & live fanout (`HRK-G3-01`), vận hành Server `.env` reload / Disk Probe / WS Rate-Limit (`HRK-G3-03`), CI Android NDK / PG18 / FRB drift & Docker Nginx (`HRK-G3-04` phần hạ tầng), cùng `MED-G3-01..03` đã được kiểm chứng thực tế **PASS**.
2. Để chuyển phán quyết từ **`[FAIL - CẦN SỬA LỖI]`** sang **`[PASS - ĐẠT DoD]`**, cần thực hiện vòng sửa lỗi ngắn cho **02 mục duy nhất**:
   - **`core-sdk` (`BUG-P1-004`)**: Tách nhỏ `handle_live_message_deliver` tại [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L246) để `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` đạt `Exit 0`.
   - **`server` (`BUG-P1-005`)**: Tối ưu đường nóng `handle_send_message` (thay `get_detail` 5-RTT/100-user-join bằng truy vấn kiểm tra membership + direct-block gọn nhẹ 1-RTT, gộp `allocate_under_lock` thành CTE nguyên tử 1-COMMIT, và đưa `fanout_committed_message` ra hậu COMMIT không chặn `SendMessageAck`) để kịch bản tải thật `2.000` WS xác thực @ `150 msg/s` đạt `error_frames == 0` và `acks_received == frames_sent`.
