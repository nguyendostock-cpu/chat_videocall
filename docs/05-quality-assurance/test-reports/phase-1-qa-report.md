# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 1 (`phase-1-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Giai đoạn**: Giai đoạn 1 (`GĐ1a` + `GĐ1b` — 23 User Stories, 103 SP + `user_blocks` `G1-D3`)
- **Gói công việc**: `WP-11` / Wave 4.6 — Nghiệm Thu Độc Lập Toàn Diện Giai Đoạn 1 (Vòng 1 → Vòng 4)
- **Người thực hiện**: `qa-wp11` / `qa-reverify` (`agile-qa` — Senior QA Automation & AppSec Engineer)
- **Chuỗi Commit Kiểm định**: Vòng 1 `e2ecf54` → Vòng 2 `7c61d9a` → Vòng 3 `cc01ae7` → **Nghiệm thu Vòng 4 `036b579`**
- **Ngày hoàn thành**: 2026-11-23
- **PHÁN QUYẾT CUỐI CÙNG**: **`[PASS - ĐẠT DoD]`**

---

## 1. Tóm Tắt Điều Hành (Executive Summary — Khép Kín 4 Vòng Kiểm Định)

Qua 4 vòng kiểm định hộp trắng, hộp đen, phân tích tĩnh, kiểm toán bảo mật và đo tải xác thực thực tế trên cụm dịch vụ sống (**PostgreSQL 18.7**, **MinIO/Silo S3**, **Nginx 1.30.7 TLS Edge**, **Rust 1.94**, **Flutter 3.41.5 / FRB v2**):
1. **Vòng 1 (`e2ecf54`) → Vòng 2 (`7c61d9a`)**: Phát hiện và xác minh đóng 3 lỗi vận hành/hiệu năng đầu tiên (`BUG-P1-001` khôi phục in-place PG18 có phân vùng `messages_*`, `BUG-P1-002` tối ưu FTS5 `ORDER BY fts_messages.rowid DESC`, `BUG-P1-003` cảnh báo Webhook Zero-PII).
2. **Kiểm toán Gate 3 (`WP-12` @ `9386e52`) → Vòng 3 (`cc01ae7` — Wave 4.5)**: Xác minh đóng thành công `BLK-G3-01`, `BLK-G3-02`, `HRK-G3-01`, `HRK-G3-03`, `MED-G3-01..03` và phần CI/Docker/Harness của `HRK-G3-04`; đồng thời khi chạy tải xác thực thật lần đầu trên `2.000` phiên Ed25519 JWT, `qa-reverify` đã bắt trúng **02 lỗi thực tế** và chặn cổng (`BUG-P1-004` lỗi Strict Clippy `cognitive_complexity 20/15` ở `core-sdk` và `BUG-P1-005` lỗi nghẽn `PgPool(20)` trả `1.513/3.002` `SERVICE_UNAVAILABLE` dưới tải `150 msg/s`).
3. **Vòng 4 (`036b579` — Wave 4.6)**: Sau khi đội ngũ kỹ thuật tách hàm `fill_detected_live_gap` (`core-sdk`), bổ sung `LoadBarrier` + giãn nhịp đều (`ws_load_harness.py`), và tối ưu đường nóng `SendMessage` (`check_send_permission` 1-RTT + bộ ghi lô vi mô 4-shard CTE nguyên tử trong `PgSeqStore` + `spawn_post_commit_fanout` có `Semaphore(8)` & `hub.track_in_flight()`), `qa-reverify` đã thực thi tái kiểm định độc lập toàn phần trên `036b579`:
   - **Strict Clippy toàn 6 crate (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`)**: **`0` cảnh báo, `0` lỗi (`BUG-P1-004` CLOSED)**.
   - **Tải thật `2.000` kết nối WS đã xác thực Ed25519 JWT @ `150 msg/s` trong `20s` (`DB_MAX_CONNECTIONS=20`)**: **`connected = 2000/2000`, `authenticated = 2000/2000`, `ws_active_connections = 2000`, `frames_sent = 2968`, `acks_received = 2968` (`100,00%`), `messages` lưu trong PG18 = `2968` (`100,00%`), `error_frames = 0`, `close_1008 = 0`, `early_closes = 0`**, Peak RAM `chat-gateway` = **`382,43 MiB`** Working Set (`373,65 MiB` Private `<= 420 MiB`) (**`BUG-P1-005` CLOSED**).
   - **Bộ kiểm thử tự động toàn dự án**: **`256/256` bài kiểm thử PASS `100%`** (`197` Rust unit + `20` Rust live integration/benchmark + `39` Flutter widget/bridge/bootstrap/E2E), **`0` lỗi mở (`OPEN = 0`)**.

`qa-reverify` chính thức xác nhận phán quyết **`[PASS - ĐẠT DoD]`** — sẵn sàng trình ký duyệt mở khóa **Gate 3 Giai đoạn 1**.

---

## 2. Tổng Hợp Kết Quả Thực Thi Bộ Kiểm Thử Vòng 4 (Tại Commit `036b579`)

| Hạng Mục / Bộ Kiểm Thử | Lệnh Thực Thi | Kết Quả | Chi Tiết Đo Thực Tế |
| :--- | :--- | :---: | :--- |
| **Định dạng, `CRLF = 0` & Chính sách Kiến trúc (Win + Linux)** | `cargo fmt --all -- --check` + `check-dependency-policy.{ps1,sh}` + quét `CR` toàn repo | **PASS** | `0` lỗi format; `0` vi phạm trên đủ 5 cổng VSA/FSD & trần `<= 400` dòng; `CR_COUNT = 0` (`100% LF`). |
| **Phân tích Tĩnh Nghiêm ngặt (`Strict Clippy`)** | `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS** | **`Exit 0` (`0` cảnh báo, `0` lỗi)** trên toàn bộ 6 crate & mọi target test/example. |
| **Rust Unit Tests & Doc Tests** | `cargo test --workspace --lib --bins` + `cargo test --workspace --doc` | **PASS** | **`197/197` passed (`100%`)**: `chat-admin-cli` (`3`), `chat-common` (`16`), `chat-gateway` (`79`), `chat-proto` (`2`), `chat-sync-engine` (`31`), `core-sdk` (`66`); Doc-tests: `0` lỗi. |
| **Rust Live Integration & Benchmark Tests (PG 18.7 + MinIO)** | `TEST_REQUIRE_LIVE_DB=1` trên DB tạm `chat_videocall_qa_r4_int` (`sync-engine --tests`, `gateway --tests`, `core-sdk --test sync_epoch_and_tombstone_test`, `--release fts_100k_benchmark_test`) | **PASS** | **`20/20` passed (`100%`)**: `sync-engine` (`4/4` gồm test mới 200 tin + 40 retry đồng thời xuyên 4 phòng trên `PgPool(20)`), `gateway` (`13/13`, graceful drain `20/20 = 0,00%` loss), `sync_epoch_and_tombstone` (`2/2`), `fts_100k_benchmark` (`1/1`: `cold_start = 23,56 ms`, `P50 = 2,870 ms`, `P95 = 14,319 ms`). |
| **Flutter Format, Analyze & Widget/Bridge/Bootstrap/E2E Tests** | Docker `chat-flutter-sdk:local`: `dart format` + `flutter analyze --fatal-infos --fatal-warnings` + `flutter test` | **PASS** | `71` file đúng chuẩn format (`0 changed`), `No issues found!`, **`39/39` tests passed** (gồm [bootstrap_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/app/bootstrap_test.dart) & [phase1_e2e_flow_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase1_e2e_flow_test.dart)). |
| **Docker Nginx TLS Edge (`nginx.docker.conf`)** | `docker exec chat-videocall-nginx-1 nginx -t` | **PASS** | `syntax is ok` / `test is successful`; cô lập `/metrics` trả `403 Forbidden`. |
| **Tải 2.000 WS Xác Thực — Bơm Tải `150 msg/s` (`20s`)** | `ws_load_harness.py --connections 2000 --rate 150 --duration 20 --tokens-file ws_tokens.jsonl` | **PASS** | `connected=2000`, **`authenticated=2000`**, `ws_active_connections=2000`, **`frames_sent=2968`, `acks_received=2968` (`100%`), PG `messages=2968`, `error_frames=0`, `close_1008=0`, `early_closes=0`**, Peak RAM = **`382,43 MiB`**. |
| **Tải 2.000 WS Xác Thực — Idle / Keepalive (`--rate 0`, `12s`)** | `ws_load_harness.py --connections 2000 --rate 0 --duration 12 --tokens-file ws_tokens.jsonl` | **PASS** | `connected=2000`, **`authenticated=2000`**, `ws_active_connections=2000`, `error_frames=0`, `close_1008=0`, `early_closes=0`, Peak RAM = **`381,63 MiB`**. |
| **Hậu Kiểm Dọn Sạch Môi Trường** | Kiểm tra `Get-Process chat-gateway`, file token tạm & `pg_database` trên `chat-videocall-postgres-1` | **PASS** | `0` tiến trình `chat-gateway` sót lại; đã xóa sạch `ws_tokens.jsonl`; đã `DROP DATABASE` sạch cả `chat_videocall_qa_2k` & `chat_videocall_qa_r4_int` (chỉ còn `chat_videocall` & `postgres`). |

---

## 3. Bảng Số Liệu Đo Đạc Thực Nghiệm Cuối Cùng (Vòng 4 @ `036b579`)

> [!IMPORTANT]
> **Bối cảnh môi trường đo trung thực**: Thực thi trên **Windows 11 x86_64 + Docker Desktop (WSL2 Hyper-V `ext4.vhdx`)**:
> - `chat-gateway.exe` (`--release`), `ws_auth_tokens.exe` (`--release`) và `core-sdk` (`--release`) chạy native trên Windows 11.
> - `postgres:18.7-alpine` (`127.0.0.1:15432`), `pgsty/silo` (`127.0.0.1:9000`) và `nginx:1.30.7-alpine` chạy trong container Docker WSL2 trên đĩa ảo `ext4.vhdx` (nơi mỗi lệnh `fdatasync` WAL tốn trung bình `10–150 ms` theo log checkpoint PostgreSQL, so với `< 1 ms` trên NVMe Linux vật lý).

| Chỉ Số Đo Lường | Ngưỡng Mục Tiêu (SLO) | Kết Quả Đo Thực Tế Vòng 4 (`036b579`) | Trạng Thái |
| :--- | :--- | :--- | :---: |
| **SQLite 5.000 Batched Writes + 4 Concurrent Readers** | `SQLITE_BUSY = 0` | **`0` lỗi `SQLITE_BUSY`** | **PASS** |
| **SQLite Cold-Start (DB 100.000 tin, 20 phòng, `--release`)** | `≤ 800 ms` Desktop | **`23,56 ms`** | **PASS** |
| **SQLite FTS5 `vi_norm` 100.000 Tin Tiếng Việt (`--release`)** | `P95 ≤ 30 ms` Desktop | **`P50 = 2,870 ms`, `P95 = 14,319 ms`, `P99 = 14,755 ms`, `Max = 15,519 ms`** | **PASS** |
| **Độ Trễ E2E 1-1 & Graceful Shutdown (`load_and_drain_test`, `debug`)** | `0%` mất tin đã ACK | **`20/20` tin đã ACK lưu bền vững trong PG18 (`0,00%` loss)**; `ack_p50 = 55,69 ms`, `ack_p95 = 102,66 ms`, `ack_p99 = 135,59 ms` | **PASS** |
| **RAM `chat-gateway.exe` (`--release`) Theo Mức Tải WS Xác Thực** | Peak RSS `≤ 420 MiB` | • Idle (`0` WS): **`11,79 MiB`** Working Set (`2,59 MiB` Private)<br>• Idle `2.000` WS xác thực (`--rate 0`): **`381,63 MiB`** Working Set (`377,30 MiB` Private)<br>• Đỉnh `2.000` WS xác thực @ `150 msg/s`: **`382,43 MiB`** Working Set (`373,65 MiB` Private) | **PASS** |
| **Tổng RAM Cụm Dịch Vụ Sống Ở Đỉnh Tải `2.000` WS** | Tổng Peak RSS toàn VPS `≤ 1.400 MB` | `chat-gateway` (`382,43 MiB`) + `postgres:18.7` (`157,00 MiB`) + `nginx:1.30.7` (`26,32 MiB`) = **`565,75 MiB`** *(cộng cả `minio` `103,40 MiB` = `669,15 MiB`)* | **PASS** |
| **Metrics Prometheus & Admin Socket Ở Đỉnh `2.000` WS** | `ws_active_connections == 2000` | `/metrics`: **`ws_active_connections = 2000`**, **`ws_sessions_authenticated_total = 2000`**; `/admin/v1/stats`: `active_ws_connections = 2000`, `global_ws_send_buffer_bytes` đỉnh = **`5.771 B`** (`~5,6 KiB << 64 MiB`) | **PASS** |
| **Thông Lượng & Độ Trễ `100` WS Xác Thực @ `100 msg/s` (`10s`)** | `error_frames = 0`, `acks == frames_sent` | **`frames_sent = 999`, `acks_received = 999` (`100%`), `error_frames = 0`**, `rtt_ms`: **`p50 = 59,52 ms`, `p95 = 181,13 ms`, `p99 = 249,62 ms`, `max = 311,51 ms`** | **PASS** |
| **Thông Lượng & Độ Trễ `2.000` WS Xác Thực @ `150 msg/s` (`20s`)** | `authenticated = 2000`, `error_frames = 0`, `acks == frames_sent` | **`authenticated = 2000`, `frames_sent = 2968`, `acks_received = 2968` (`100%`), PG `messages = 2968`, `error_frames = 0`, `close_1008 = 0`, `early_closes = 0`**; `rtt_ms` (gồm fanout `7.500` gói/s + `fdatasync` `ext4.vhdx` WSL2): **`p50 = 295,00 ms`, `p95 = 529,93 ms`, `p99 = 642,70 ms`, `max = 1.001,82 ms`** *(giảm `14,1×` `p99` so với Vòng 3, `0` `PoolTimedOut`)* | **PASS** |

---

## 4. Danh Mục Hồ Sơ Bàn Giao Đảm Bảo Chất Lượng (`docs/05-quality-assurance/`)

1. [test-plan.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-plan.md) — Kế hoạch kiểm thử tổng thể Giai đoạn 1.
2. [test-cases.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-cases.md) — Danh mục kịch bản kiểm thử truy vết 23 User Stories & NFR.
3. [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) — Hồ sơ khép kín 14 hạng mục lỗi/phản biện qua 4 vòng (`OPEN = 0`).
4. [dod-verification.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/dod-verification.md) — Biên bản nghiệm thu Global DoD, Exit Criteria & 9/9 mục Gate 3 (`[PASS - ĐẠT DoD]`).
5. [phase-1-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/phase-1-qa-report.md) — Báo cáo tổng kết kiểm định độc lập Giai đoạn 1.
