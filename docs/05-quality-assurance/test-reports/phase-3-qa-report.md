# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 3 (`phase-3-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)
- **Giai đoạn**: Giai đoạn 3 (`GĐ3` — Sprint 6: **5 User Stories / 40 SP** `US-025`..`US-029` + **`UI-D1` Platform-Adaptive UI** + đóng **`SEC-G2-M01`**, **`SEC-G2-M02`**, **`SEC-G2-L03`**)
- **Gói công việc**: `WP-30` (Wave 4 → **Wave 4.2 Tái Kiểm Định Độc Lập Vòng 2**) — Kiểm Định QA Độc Lập Giai Đoạn 3 & Load Test VPS 4 GB (`5.000 WS + 150–300 msg/s + 30–50 P2P + 5–10 SFU <= 3.000 MB`)
- **Đơn vị thực hiện độc lập**: `qa-wp30` (Vòng 1) → **`qa-wp30-r2` (Vòng 2, `agile-qa` — tách biệt 100% khỏi nhánh viết mã/vá lỗi, tuân thủ *Zero Self-Review* & *Zero Production/Test Edits*)**
- **Baseline mã nguồn kiểm định**:
  - **Vòng 1**: `main @ 1b5c64b` (sau Wave 3.5 Clean Code `714815e` & Tái kiểm toán bảo mật `WP-29` Vòng 2 `[SECURITY PASS]`)
  - **Phản biện Gate 3 Vòng 1 (`WP-31`)**: `main @ 16508b9` / `5bd176f` ([gate-3-phase-3-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-3-phase-3-critique.md))
  - **Nghiệm thu Vòng 2**: **`main @ 5922baf`** (`5922baf537e9e971eb35cf8a13a0a3d57f0a5d00` — sau khi hợp nhất triệt để 3 nhánh khắc phục: Flutter `53fb080`/`0f500b6`, Core-SDK `7e1187a`/`a238b84`, Server `ecb8397`/`5922baf`)
- **Đầu vào bắt buộc đã đối chiếu**:
  - [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (`WP-30` & §8.1–§8.5), [gate-3-phase-3-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-3-phase-3-critique.md) (§4 & §6)
  - [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-29` đạt **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`**, `0` Critical/High/Medium/Low mở)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-001`..`ADR-009`), [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md), [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md), [screen-specs.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/screen-specs.md)
  - [phase3_sfu_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase3_sfu_load_harness.py) & [harness_common.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/harness_common.py)
- **Ngày hoàn thành Vòng 2**: `2026-11-24`
- **PHÁN QUYẾT CUỐI CÙNG (`WP-30` VÒNG 2 @ `5922baf`)**: **`[PASS - ĐẠT DoD]`**

---

## 1. Tóm Tắt Điều Hành (Executive Summary — Vòng 2 @ `5922baf`)

`qa-wp30-r2` (`agile-qa`) đã thực thi tái kiểm định độc lập toàn diện trên `main @ 5922baf` cùng cụm dịch vụ thật (**PostgreSQL `18.7-alpine`**, **MinIO/Silo S3**, **Nginx `1.30.7-alpine`**, **`coturn` `4.6.3-alpine`**, **Rust `1.94.1`**, **Docker `chat-flutter-sdk:local` Flutter / Dart / `flutter_rust_bridge_codegen 2.13.0`**) để xác minh trọn vẹn các bản vá `BLK-G3-P3-01..03`, `HRK-G3-P3-01`, `MED-G3-P3-01` và `OBS-P3-001`:

1. **Nhóm 1 — Tĩnh, Kiến trúc 5 Cổng, Clean Code & Khóa Hợp Đồng (`100% PASS`)**:
   - `git diff --name-only 4b8967e..HEAD -- proto/v1 server/migrations client/pubspec.yaml client/pubspec.lock Cargo.toml Cargo.lock` = **`0` tệp thay đổi (`0` dòng)**.
   - Quét toàn bộ **`842` tệp git-tracked** (tăng `10` tệp tách module/test mới từ `832`): **`0` tệp mã nguồn, test hoặc script nghiệp vụ `> 400` dòng** (ngoài mã tự sinh FRB/Protobuf và 2 script cổng `check-dependency-policy.{ps1,sh}`); **`0` tệp `utils`/`util`/`helpers`/`helper`**; **`0` inline `#[cfg(test)] mod tests { ... }`**; **`CR = 0` (`100% LF`)**.
   - [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) (Windows) & [check-dependency-policy.sh](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.sh) (Linux Docker): **`PASSED (0 violations)`**.
   - `cargo fmt --all -- --check` (`exit 0`), `SQLX_OFFLINE=true cargo clippy -j 2 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` (**`0` warnings, `0` errors** trên toàn 7 crate), `scripts/ci-cross-compile-5os.ps1` (`x86_64-pc-windows-msvc`, `44,85s`, `exit 0`), `flutter_rust_bridge_codegen generate` (**`FRB_DRIFT_EXIT = 0`**, `CONTENT_HASH = 1725927215` bất biến, `0` diff trên `core-sdk/src/frb_generated.rs` & `client/lib/src/rust/`), `dart format` (**`184` tệp, `0` changed**), `flutter analyze --fatal-infos --fatal-warnings` (**`No issues found!`** trong `20,2s`).
2. **Nhóm 2 — Toàn bộ `514/514` Bài Kiểm Thử Tự Động (`+11` Bài Mới Khóa Lỗi Phản Biện — `100% PASS`, `0` Failed)**:
   - **Rust Workspace Unit Tests (`--workspace --lib --bins`)**: **`351/351` passed** (`+5` bài mới: `chat-admin-cli` `3`, `chat-common` `24`, `chat-gateway` **`156`**, `chat-proto` `2`, `chat-sfu-node` **`20`**, `chat-sync-engine` `31`, `core-sdk` `115`).
   - **`chat-sfu-node` Integration Tests (`--tests`)**: **`11/11` passed (`0` failed)**.
   - **Live PostgreSQL 18.7 + MinIO S3 Integration Tests (`TEST_REQUIRE_LIVE_DB=1`)**: `chat-sync-engine --tests` **`4/4` passed** + `chat-gateway --tests` **`35/35` passed trên `17/17` binaries** (trong đó `phase3_sfu_and_upgrade_test` nâng lên **`3/3`** kiểm chứng trực tiếp chu trình `restart_sfu_worker -> ReconnectMedia -> re-JOIN` thiếu token trong `json_params`, giải phóng `Busy` P2P sau MBB cutover, và rớt WS đột ngột phòng 3 người).
   - **`core-sdk` Integration, Battery & Release Benchmark**: `sync_epoch_and_tombstone_test` **`2/2` passed** (`0,07s`), `mobile_battery_proxy_test` **`2/2` passed** (`50,18s`, `0` frame suốt `30s` nền), `fts_100k_benchmark_test` (`--release`) **`1/1` passed** (`cold_start_ms = 23,25 ms <= 800 ms`, **`P50 = 3,049 ms`, `P95 = 14,635 ms <= 30 ms` Desktop SLO / `<= 50 ms` Gate**, `P99 = 15,045 ms`, `Max = 15,047 ms`).
   - **Flutter Unit, Widget & Phase 3 E2E (`chat-flutter-sdk:local`)**: **`108/108` passed (`0` failed, `+5` bài mới)** gồm [sfu_consume_and_screen_share_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_consume_and_screen_share_test.dart) và [sfu_invite_and_cutover_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_invite_and_cutover_test.dart).
3. **Nhóm 3 — Load Test Hỗn Hợp VPS 4 GB Thực Tế Tái Xác Nhận (`--release chat-gateway.exe`, `--duration 15 --require-budgets` — `100% PASS`)**:
   - Thực thi trên CSDL tạm cô lập với `5.000` user × `250` phòng nhóm (`HARNESS_EXIT_CODE = 0`): `ws_connected = 5000/5000`, `p2p_started = 40/40`, `sfu_joins = 128/128` (`8` phòng × `16` peers), **`sfu_join_p95_ms = 375,37 ms` (Lượt chuẩn) / `633,36 ms` (Lượt 1) `<= 2.000 ms`**, **`udp_packets_received = 25.262` (`/metrics` `sfu_forwarded_packets_total = 26.325`) `> 0`**, `msgs_sent = 375 == PG18 TEXT = 375` (`100,00%`), `/metrics` `sfu_active_rooms = 8` tuyến tính chính xác (`OBS-P3-001` đã đóng), **`errors = 0`**, **`pii_leak_count = 0`** (`5.141` dòng JSON log, `extra_secret_hits = 0`).
   - **Peak RSS Toàn Cụm VPS 4 GB**: `chat-gateway.exe` (`929,46 MiB` WS / `921,08 MiB` Priv) + `postgres:18.7` (`165,00 MiB`) + `nginx:1.30.7` (`15,32 MiB`) + `coturn:4.6.3` (`12,20 MiB`) = **`1.121,98 MiB` (`1.176,48 MB <= 3.000 MB`, dư `60,8%` ngân sách; kể cả `minio` `89,19 MiB` chỉ `1.211,17 MiB` / `1.270,00 MB`)**; CPU/core: harness **`9,80%–9,89%`**, `chat-gateway.exe` đỉnh **`65,34% <= 70,0%`**.
   - **Dọn dẹp bắt buộc hậu kiểm**: `remaining_gateway_procs = 0`, `DROP DATABASE ... WITH (FORCE)` hoàn tất (chỉ còn `chat_videocall`, `postgres`), `temp_dir_exists = false`, `pycache_exists = false`.

---

## 2. Kết Quả Nhóm 1 — Phân Tích Tĩnh, Kiến Trúc, Clean Code & Khóa Hợp Đồng (`main @ 5922baf`)

| Hạng Mục Kiểm Chứng | Lệnh Thực Thi Độc Lập | Kết Quả | Số Liệu Thực Đo Vòng 2 (`main @ 5922baf`) |
| :--- | :--- | :---: | :--- |
| **Khóa Hợp Đồng Đóng Băng GĐ3** | `git diff --name-only 4b8967e..HEAD -- proto/v1 server/migrations client/pubspec.yaml client/pubspec.lock Cargo.toml Cargo.lock` | **PASS** | **`0` tệp thay đổi (`0` dòng)** trên toàn bộ `.proto`, SQL migrations, `Cargo.*` và `pubspec.*`. |
| **Quét Trần `<= 400` Dòng, Anti-Junk-Drawer & `CR = 0`** | Quét toàn bộ `842` tệp `git ls-files` | **PASS** | **`0` tệp mã nguồn/test/script nghiệp vụ `> 400` dòng**; **`0` tệp `utils`/`util`/`helpers`/`helper`**; **`0` inline `mod tests { ... }`**; **`CR = 0`** trên toàn bộ tệp LF. |
| **Chính Sách Phụ Thuộc & 5 Cổng VSA/FSD** | `scripts/check-dependency-policy.ps1` + Docker `bash scripts/check-dependency-policy.sh` | **PASS** | **`PASSED (0 violations)`** trên cả Windows lẫn Linux (`0` OpenSSL, `0` `unbounded_channel`, `#![forbid(unsafe_code)]` trên `chat-sfu-node`). |
| **Rust Format & Strict Offline Clippy** | `cargo fmt --all -- --check` + `SQLX_OFFLINE=true cargo clippy -j 2 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS** | **`Exit 0` (`0` warnings, `0` errors)** trên toàn bộ 7 crate (`2m 02s`). |
| **Cross-Compile 5-OS Gate** | `scripts/ci-cross-compile-5os.ps1` | **PASS** | `x86_64-pc-windows-msvc` **`Exit 0` (`44,85s`)**; cấu hình đủ 5 OS trong [.github/workflows/ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml). |
| **FRB v2 Zero-Drift, Dart Format & Flutter Analyze** | Docker `chat-flutter-sdk:local`: `flutter_rust_bridge_codegen generate` + `dart format --line-length=100 --output=none --set-exit-if-changed lib test` + `flutter analyze --fatal-infos --fatal-warnings` | **PASS** | **`FRB_DRIFT_EXIT = 0`** (`0` diff trên `core-sdk/src/frb_generated.rs` & `client/lib/src/rust/`); **`184` tệp Dart đúng format (`0` changed)**; **`No issues found!`** (`20,2s`). |

---

## 3. Kết Quả Nhóm 2 — Toàn Bộ `514/514` Bài Kiểm Thử Tự Động (`main @ 5922baf`)

| Bộ Kiểm Thử | Lệnh Thực Thi | Kết Quả | Số Lượng & Chỉ Số Đo Thực Nghiệm Vòng 2 |
| :--- | :--- | :---: | :--- |
| **Workspace Unit Tests (7 Crates)** | `cargo test -j 2 --workspace --lib --bins` | **PASS** | **`351/351` passed (`0` failed)**: `chat-admin-cli` (`3`), `chat-common` (`24`), `chat-gateway` (**`156`**), `chat-proto` (`2`), `chat-sfu-node` (**`20`**), `chat-sync-engine` (`31`), `core-sdk` (`115`). |
| **`chat-sfu-node` Pure-Rust SFU Tests** | `cargo test -j 2 -p chat-sfu-node --tests` | **PASS** | **`11/11` integration passed (`31/31` tổng cộng, `0` failed)**: `sfu_forwarding_and_bwe_test` (`2/2`), `sfu_lifecycle_and_capacity_test` (`4/4`), `sfu_security_hardening_test` (`4/4`), `smoke_test` (`1/1`). |
| **`chat-sync-engine` Live PG 18.7** | `TEST_REQUIRE_LIVE_DB=1 cargo test -j 2 -p chat-sync-engine --tests -- --test-threads=1` | **PASS** | **`4/4` passed (`0` failed)**: `partition_ttl_and_idempotency_test` (`3/3`), `ttl_drop_and_tombstone_test` (`1/1`). |
| **`chat-gateway` Live PG 18.7 + MinIO (`17/17` Binaries)** | `TEST_REQUIRE_LIVE_DB=1 cargo test -j 2 -p chat-gateway --tests -- --test-threads=1` | **PASS** | **`35/35` passed trên `17/17` binaries (`0` failed)**: **`phase3_sfu_and_upgrade_test` (`3/3`)**, `phase3_appsec_abuse_test` (`4/4`), `phase3_appsec_sfu_hardening_test` (`3/3`), `phase3_security_body_and_reports_test` (`2/2`), `push_and_signaling_test` (`1/1`), `security_and_quota_test` (`3/3`), `load_and_drain_test` (`2/2`: `ack_p50 = 20,50 ms`, `ack_p95 = 68,20 ms`, `ack_loss_pct = 0,00%`), `media_test` (`2/2` S3 MinIO + LocalFs) & 9 binaries hồi quy GĐ1–GĐ2. |
| **`core-sdk` Tombstone, Battery & FTS5 100k Benchmark** | `sync_epoch_and_tombstone_test` + `mobile_battery_proxy_test` + `--release fts_100k_benchmark_test` | **PASS** | **`5/5` passed (`0` failed)**: `sync_epoch_and_tombstone_test` (`2/2`, `0,07s`); `mobile_battery_proxy_test` (`2/2`, `50,18s`, `0` WS frame trong `30s` background); `fts_100k_benchmark_test` (`--release`): **`cold_start_ms = 23,25 ms`**, **`fts_p50_ms = 3,049 ms`**, **`fts_p95_ms = 14,635 ms <= 30 ms`**, `fts_p99_ms = 15,045 ms`, `fts_max_ms = 15,047 ms`. |
| **Flutter Unit, Widget & Phase 3 E2E** | Docker `chat-flutter-sdk:local`: `flutter test --reporter expanded` | **PASS** | **`108/108` passed (`0` failed, `67s`)**, bao gồm [sfu_consume_and_screen_share_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_consume_and_screen_share_test.dart), [sfu_invite_and_cutover_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_invite_and_cutover_test.dart) và [phase3_sfu_adaptive_and_screenshare_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase3_sfu_adaptive_and_screenshare_e2e_test.dart). |

---

## 4. Kết Quả Nhóm 3 — Load Test Hỗn Hợp VPS 4 GB Thực Tế (Đối Chiếu Vòng 1 & Vòng 2)

| Hạng Mục / Chỉ Số Ngân Sách GĐ3 | Ngưỡng Bắt Buộc (SLO / Budget) | Vòng 1 (`1b5c64b`, `30s`) | Vòng 2 (`5922baf`, `15s` Re-Check) | Đánh Giá |
| :--- | :--- | :--- | :--- | :---: |
| **Mã thoát `--require-budgets`** | `exit_code == 0` | `0` (`2/2` lượt) | **`HARNESS_EXIT_CODE = 0`** (`2/2` lượt) | **PASS** |
| **Kết nối Binary WebSocket Xác thực** | `5.000 / 5.000` WS đồng thời | `ws_connected = 5000` | **`ws_connected = 5000`** → sau đóng: `ws_active_connections = 0`, `ws_global_send_buffer_bytes = 0` | **PASS** |
| **Phòng SFU & Thành Viên Đồng Thời** | `5–10` phòng SFU (`3–16` peers) | `8` phòng × `16` = `128` joins | **`8` phòng × `16` = `128` `sfu_joins`** (`/metrics`: `sfu_active_rooms = 8`, `sfu_active_workers = 2`) | **PASS** |
| **Độ Trễ Vào Phòng SFU P95 (`sfu_join_p95_ms`)** | **`<= 2.000 ms`** | `144,68 – 289,26 ms` | **`375,37 ms` (Lượt 2) / `633,36 ms` (Lượt 1) `<= 2.000 ms`** | **PASS** |
| **Định Tuyến UDP RTP/SRTP (`udp_packets_received`)** | **`> 0`** (Zero-Decryption SRTP) | `12.883 – 14.591` gói | `udp_sent = 1.755` → **`udp_received = 25.262`** (`sfu_forwarded_packets_total = 26.325`) | **PASS** |
| **Cuộc Gọi P2P & Lưu Trữ Bền Vững PG18** | `40` P2P calls, `0%` mất tin | `p2p = 40`, `753/753` tin PG18 | **`p2p_started = 40`**, `msgs_sent = 375` → PG18 `TEXT = 375` (**`100,00%` khớp tuyệt đối**) | **PASS** |
| **Mức Sử Dụng CPU / Core (`cpu_core_pct`)** | **`<= 70,0%`** | Harness `9,31–10,21%` \| GW `41,0–44,5%` | Harness: **`9,80%–9,89%`** \| `chat-gateway.exe` đỉnh: **`65,34% <= 70,0%`** | **PASS** |
| **RAM `chat-gateway.exe` (`--release`)** | Gọn trong ngân sách VPS 4 GB | Đỉnh `930,63 – 937,46 MiB` WS | Idle `12,82 MiB` WS (`2,76 MiB` Priv) → **Đỉnh `929,46 MiB` WS (`921,08 MiB` Priv)** | **PASS** |
| **Tổng Peak RSS Toàn Cụm VPS 4 GB** | **`<= 3.000 MB`** (`73,2%` của `4 GB`) | `1.104,46 – 1.127,37 MiB` (`~1.158–1.182 MB`) | Cụm cốt lõi (`gateway 929,46` + `postgres 165,00` + `nginx 15,32` + `coturn 12,20`) = **`1.121,98 MiB` (`1.176,48 MB <= 3.000 MB`, dư `60,8%`)**; gồm cả `minio` (`89,19 MiB`) = **`1.211,17 MiB` (`1.270,00 MB`)** | **PASS** |
| **Tổng Lỗi & Kiểm Toán Zero-PII JSON Log** | `errors == 0`, `pii_leak_count == 0` | `errors = 0`, `pii = 0` (`5.141` dòng) | **`errors = 0`**, **`pii_leak_count = 0`**, `extra_secret_hits = 0` (`5.141` dòng JSON log) | **PASS** |
| **Dọn Dẹp Bắt Buộc Sau Khi Đo (Teardown)** | `0` proc, `0` DB tạm, `0` tệp tạm / `__pycache__` | Sạch `100%` | `remaining_gateway_procs = 0`, `temp_dir_exists = false`, `pycache_exists = false`, DB còn: `chat_videocall`, `postgres` | **PASS** |

---

## 5. Kết Quả Nhóm 4 — Đối Soát 5-OS Screen Share, Pool `1..=4096` & `UI-D1` (`0` Hồi Quy)

Toàn bộ cầu nối Native 5 hệ điều hành (Windows WGC + `PerMonitorV2`, macOS `CGPreflightScreenCaptureAccess()` TCC 3 cổng + Restart, Linux Wayland GIO `org.freedesktop.portal.ScreenCast` + PipeWire + X11 fallback + `0` bundle `libpipewire`, Android 14+ `MediaProjectionForegroundService` `0 SecurityException`, iOS ReplayKit `0` SQLite WAL), `GpuTexturePool` kẹp `1..=4096` (`<= 64` textures) và `UI-D1` (`< 720px` Compact / `720..1099px` Medium / `>= 1100px` Expanded, `0` `BackdropFilter`, debounce `250 ms`) giữ nguyên `100% PASS` như bảng đối soát Vòng 1 và được nối hoàn chỉnh vào Control Plane SFU ở Mục 6.

---

## 6. Xác Minh Độc Lập Vòng 2: Đóng Triệt Để 6 Hạng Mục Phản Biện Gate 3 (`WP-31` → `5922baf`)

| Mã Hạng Mục | Mức Độ | Cơ Chế Khắc Phục Đã Đối Soát Mã Nguồn & Bằng Chứng Kiểm Thử Thực Nghiệm Vòng 2 | Trạng Thái |
| :--- | :---: | :--- | :---: |
| **`BLK-G3-P3-01`** | 🔴 Blocker | • `ValidatedSfuControl::parse` ([sfu_types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_types.rs#L150-L219)) tự chèn `"call_join_token"` vào `JOIN` `json_params` khi rỗng/thiếu và kiểm tra trần `<= 16 KiB` cả trước & sau chuẩn hóa.<br>• `core-sdk` ([session_control.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sfu/session_control.rs), [sfu_event_handlers.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_event_handlers.rs#L199-L272)) luôn đính kèm token và là **tầng duy nhất** tự gửi `JOIN` + khôi phục `CONSUME`/`PRODUCE` + phát `MEDIA_READY` khi `RECONNECT_MEDIA` (`GroupCallController._scheduleReconnectWatchdog` chỉ giữ hẹn giờ `5s`, không bắn đúp `JOIN`).<br>• Đã kiểm chứng trên Live PG18 + `chat-sfu-node` thật tại [phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L94-L123) (`restart_sfu_worker -> ReconnectMedia -> re-JOIN({"device_id","reconnect":true}) -> CREATE_TRANSPORT -> PRODUCE`). | **`VERIFIED / CLOSED`** |
| **`BLK-G3-P3-02`** | 🔴 Blocker | • Cả [sfu_media_sync.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_media_sync.rs) lẫn [sfu_media_transport_session.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/sfu_media_transport_session.dart) đọc `active_producers` từ `JOIN` & `NEW_PRODUCER`, khởi tạo `recv` transport và gọi `CONSUME` lấy **`consumer_id` UUID thật**, loại bỏ hoàn toàn chuỗi giả `"vc-*"`/`"audio-*"` trước khi phát `PAUSE_CONSUMER`/`RESUME_CONSUMER`/`SET_LAYERS`.<br>• [screen_share_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/screen_share_controller.dart#L214-L282) ↔ [group_call_local_media_actions.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_local_media_actions.dart#L94-L157) phát `PRODUCE(kind: "video", source_kind: "screen_share")` lên SFU và [group_call_media_events.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_media_events.dart#L21-L138) bật/tắt `ScreenShareStage` theo `source_kind`. | **`VERIFIED / CLOSED`** |
| **`BLK-G3-P3-03`** | 🔴 Blocker | • [call_invite_candidates_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_invite_candidates_provider.dart) & [call_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/call/call_page.dart#L154-L194) trích xuất đúng `member.userId` thật (loại trừ `conversationId`).<br>• [group_call_dialogs.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/call/group_call_dialogs.dart#L92-L146) gọi `inviteToActiveGroupCall` không phá hủy phòng khi đang `active`, và `_rollbackUpgrade` ([group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L302-L313)) khóa bảo vệ phiên `active`/`reconnectingMedia`.<br>• Giải phóng sạch phiên P2P cũ sau cutover ở cả Client (`CallController.releaseAfterSfuCutover`) lẫn Server (`CallRegistry::release_upgraded_call`, xác minh không `Busy` tại [phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L207-L220)). | **`VERIFIED / CLOSED`** |
| **`HRK-G3-P3-01`** | 🟠 High Risk | • [ws_dispatch/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/mod.rs#L234-L285) nối `schedule_call_disconnect_cleanup` (`DEFAULT_DISCONNECT_CALL_GRACE_DELAY = 3s`, hủy nếu thiết bị kết nối lại hoặc server drain) → `SfuMediaBackend::disconnect_device_session` dọn slot `<= 16`, đóng `UdpSocket` và phát `PRODUCER_CLOSED` + `PEER_LEFT` mà vẫn cho phép thiết bị rejoin sau nháy mạng.<br>• Đã kiểm chứng trực tiếp trên Live PG18 + UDP thật tại `abrupt_ws_disconnect_in_sfu_room_frees_slot_closes_udp_and_emits_peer_left_live_pg`. | **`VERIFIED / CLOSED`** |
| **`MED-G3-P3-01` & `OBS-P3-001`** | 🟡 Medium / Info | • [room/types.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/types.rs#L215-L236) đính kèm đầy đủ `"kind"` & `"source_kind"` trong `PRODUCER_CLOSED`.<br>• [router_backend.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/backend/router_backend.rs#L74-L96) ghi `record_gauges_locked` trực tiếp từ `active_room_count()` bên trong `Mutex<SfuRoomRegistry>` ở mọi nhánh tạo/đóng/reap/`/metrics` (`sfu_active_rooms 0` sau reap trên Live PG18 & `sfu_active_rooms = 8` dưới tải 5.000 WS). | **`VERIFIED / CLOSED`** |

---

## 7. Kết Luận & Kiến Nghị Trình Duyệt Gate 3 Giai Đoạn 3 (Vòng 2)

- **Tình trạng khuyết tật tồn đọng**: **`0` Critical (`Sev-1`) | `0` Major (`Sev-2`) | `0` Minor (`Sev-3`) | `0` Observation mở** (toàn bộ `14/14` hạng mục AppSec & Phản biện Gate 3 Giai đoạn 3 đều đạt `VERIFIED / CLOSED` tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md)).
- **Phán quyết chính thức của `agile-qa` (`qa-wp30-r2`) cho `WP-30` Vòng 2 (`main @ 5922baf`)**: **`[PASS - ĐẠT DoD]`** — Đủ 100% điều kiện chuyển sang `@critic-wp31` tái kiểm toán Vòng 2 (`[APPROVED FOR GATE]`) và đệ trình Người dùng nghiệm thu đóng **Gate 3 (Giai đoạn 3)**.
