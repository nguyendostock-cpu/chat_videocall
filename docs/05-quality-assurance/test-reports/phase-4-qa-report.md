# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 4 (`phase-4-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)
- **Giai đoạn**: Giai đoạn 4 (`GĐ4` — Sprint 7–8: **7 User Stories / 53 SP** `US-030`..`US-033`, `US-043`..`US-045` + **`CLOSE_PRODUCER` `LOW-G3-P3-01`** + đóng nợ bảo mật **`SEC-G2-L01..L03`** + **`0%` hồi quy 38 US GĐ1–GĐ3**)
- **Gói công việc**: `WP-42` (Wave 5 — Vòng 1) — Kiểm Định QA Độc Lập Giai Đoạn 4 & Multi-Node Cluster Load Test
- **Đơn vị thực hiện độc lập**: `qa-wp42` (`agile-qa` — tách biệt 100% khỏi nhóm phát triển, tuân thủ nghiêm ngặt *Zero Self-Review* & *Zero Production/Test/Script Edits*)
- **Baseline mã nguồn kiểm định**: `main @ 6e6b4e4` (sau khi `WP-41` Vòng 2 đạt **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`** tại `40aecfe` / `93d5aa9`)
- **Tài liệu đối chiếu bắt buộc**:
  - [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (§9.1–§9.4 `WP-32`..`WP-42`), [product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md) (`US-030`..`US-033`, `US-043`..`US-045`)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-010`), [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md), [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md), [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md), [screen-specs.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/screen-specs.md)
  - [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-41` Vòng 2 `[SECURITY PASS]`)
  - [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py) & [verify-package-budgets.ps1](file:///D:/Project/Idea/chat_videocall/scripts/packaging/verify-package-budgets.ps1)
- **Ngày hoàn thành Vòng 1**: `2026-11-24`
- **PHÁN QUYẾT CUỐI CÙNG (`WP-42` VÒNG 1 @ `6e6b4e4`)**: **`[FAIL - CẦN SỬA LỖI]`** *(0 lỗi logic sản xuất mở, nhưng phát hiện **2 lỗi `Sev-2 / Major`** trong tệp test tích hợp & harness tải cụm của `WP-37`: `BUG-P4-001` tại `phase4_cluster_and_singleflight_test.rs:234` tràn Winsock SYN backlog `10061` trên Windows và `BUG-P4-002` tại `phase4_cluster_load_harness.py:259,267` mã hóa sai Protobuf tag `10/12` thay vì `24/26` khiến harness thoát mã `1`)*

---

## 1. Tóm Tắt Điều Hành (Executive Summary — Vòng 1 @ `6e6b4e4`)

`qa-wp42` (`agile-qa`) đã thực thi độc lập toàn bộ 3 nhóm kiểm chứng trên `main @ 6e6b4e4` cùng hạ tầng thật (**PostgreSQL `18.7-alpine`**, **MinIO/Silo S3**, **Nginx `1.30.7-alpine`**, **`coturn` `4.6.3-alpine`**, **Rust `1.94.1`**, **Docker `chat-flutter-sdk:local` Flutter `3.41.5` / Dart `3.11.3` / `flutter_rust_bridge_codegen`**, **Python `3.14`**):

1. **Nhóm 1 — Tĩnh, Kiến trúc 5 Cổng, Khóa Hợp Đồng `48fa039..HEAD` & Hạ Tầng (`100% PASS`)**:
   - **Khóa Hợp Đồng**: `git diff --name-only 48fa039..HEAD` trên `proto/v1`, `server/migrations`, `Cargo.toml`, `Cargo.lock`, `server/*/Cargo.toml`, `core-sdk/Cargo.toml`, `client/pubspec.{yaml,lock}` = **`0` tệp thay đổi (`CONTRACT_DIFF_COUNT = 0`)**.
   - **Quét Kho Git (`1.049` tệp `git ls-files`)**: **`0` tệp production/test/packaging `> 400` dòng** (ngoài mã tự sinh FRB/Protobuf và 2 script cổng `check-dependency-policy.{ps1,sh}`); **`0` tệp `utils`/`util`/`helpers`/`helper`**; **`0` inline `#[cfg(test)] mod tests {`**; **`CR = 0` (`100% LF`)**; **`0` `openssl`/`openssl-sys`/`native-tls`** trong `Cargo.lock`.
   - **Chính Sách Kiến Trúc & Linter**: [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) & Linux `bash scripts/check-dependency-policy.sh` đều đạt **`PASSED (0 violations)`**; `cargo fmt --all -- --check` (`Exit 0`); `SQLX_OFFLINE=true cargo clippy -j 1 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` đạt **`0` warnings, `0` errors** trên toàn 7 crate; `scripts/ci-cross-compile-5os.ps1` (`23,30s`, `Exit 0`); `FRB_DRIFT = 0`; `dart format` (`230` tệp, `0` changed); `flutter analyze --fatal-infos --fatal-warnings` (`No issues found!`, `62,3s`); `docker compose config -q` (default, `--profile turn --profile app`, fail-closed `--profile cluster`) và `bash -n deploy/backup/*.sh scripts/packaging/*.sh` đều **`PASS`**.
2. **Nhóm 2 — Ma Trận Kiểm Thử Tự Động (`663/664` Bài Kiểm Thử Xanh; `1` Bài Lỗi Môi Trường Socket Windows — `BUG-P4-001`)**:
   - **Workspace Unit Tests (`--workspace --lib --bins`)**: **`456/456` passed (`0` failed)**: `chat-admin-cli` (`4`), `chat-common` (`37`), `chat-gateway` (`166`), `chat-proto` (`3`), `chat-sfu-node` (`22`), `chat-sync-engine` (`43`), `core-sdk` (`181`).
   - **`chat-sfu-node --tests` (`6/6` binaries)**: **`17/17` passed (`0` failed)**, gồm `rtp_sdp_fuzz_property_test` (`4/4` — `4.000` gói RTP ngẫu nhiên + cắt cụt mọi độ dài + `2.000` SDP thù địch, `0` panic) và `sfu_close_producer_and_region_test` (`2/2` — `CLOSE_PRODUCER` anti-BOLA + `RegionMediaDirectory` failover `<= 30s`).
   - **`core-sdk` Integration & Release Benchmark**: `e2ee_protocol_and_spool_test` (`5/5`), `encrypted_db_and_transfer_test` (`3/3`), `quic_and_smart_heartbeat_test` (`4/4`), `sync_epoch_and_tombstone_test` (`2/2`), `mobile_battery_proxy_test` (`2/2`, `50,12s`), và `--release fts_100k_benchmark_test` (`1/1`: **`cold_start_ms = 36,97 ms <= 800 ms`**, **`P50 = 3,948 ms`**, **`P95 = 16,383 ms <= 30,0 ms` Desktop / `<= 50,0 ms` Gate**, `P99 = 17,525 ms`, `Max = 20,584 ms`).
   - **Flutter Unit, Widget & Phase 4 E2E**: **`130/130` passed (`0` failed, `53s`)**, gồm [phase4_e2ee_backup_and_packaging_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart).
   - **Live PG18 + MinIO (`TEST_REQUIRE_LIVE_DB=1`)**: `chat-sync-engine --tests` **`4/4` passed**; `chat-gateway --tests` đạt **`21/22` binaries (`43/44` tests) passed**, riêng **`1/22` binary** [phase4_cluster_and_singleflight_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase4_cluster_and_singleflight_test.rs#L234) **FAILED tất định `4/4` lượt chạy trên Windows** với `Os { code: 10061, kind: ConnectionRefused }` (`BUG-P4-001` — `join_all(500)` kết nối TCP đồng thời trên single-threaded `#[tokio::test]` làm tràn Winsock `SOMAXCONN = 200` trước khi vòng lặp `accept()` kịp rút hàng đợi).
3. **Nhóm 3 — Multi-Node Cluster Live Load Test (`2` Node `chat-gateway.exe --release`) & Kiểm Toán 5-OS Packaging / Backup**:
   - Trên cụm thật 2 tiến trình `gateway-1` (`:18081`) & `gateway-2` (`:18082`) nối qua `ClusterBroker` TCP HMAC-SHA256 (`connected_peers = 1`, `healthy = true`, `dropped_outbound_frames = 0`):
     - `singleflight_ok = 500/500` (`100%`), **`singleflight_p95_ms = 52,25 ms <= 200 ms`** (`p99 = 64,01 ms`), `/admin/v1/cluster/status` ghi nhận **`456/500` (`91,2%`) request được gộp Singleflight** (`228/250` mỗi node; cộng thêm bài unit `singleflight_coalesces_500_concurrent_hot_room_reads_into_one_query` chứng minh `500 -> 1` DB query tuyệt đối).
     - `telemetry_rejected_pii = true` (`HTTP 400`), `telemetry_accepted = 10` (`5` lô, `PG18_TELEMETRY_ROWS = 10`), `regions_discovered = 2` (`ap-southeast`, `eu-central`), `turn_ip_bound = true`, quét `100%` (`48/48`) dòng JSON log 2 node = **`0` rò rỉ PII/secret**, Peak RAM `gateway-1 = 49,61 MiB` WS (`6,49 MiB` Priv) & `gateway-2 = 48,91 MiB` WS (`5,84 MiB` Priv).
     - **Tuy nhiên**, lệnh chuẩn [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py#L259-L267) trả **`HARNESS_EXIT_CODE = 1` (`ws_fanout_ms = 0.0`, `errors = [""]`, `passed = false`)** do **`BUG-P4-002`**: hàm `probe_cross_node_ws_fanout` gửi nhầm Protobuf `WirePayload` tag **`10`** (thay vì **`24` = `SendMessageRequest`**) và chờ tag **`12`** (thay vì **`26` = `MessageDeliver`**). Probe đối chứng của QA dùng đúng tag `24 -> 26` ngay trên cùng cụm 2 node xác nhận **máy chủ Rust `ClusterBroker` hoàn toàn không lỗi**: `10/10` tin nhắn xuyên node (`gw1 <-> gw2`) giao thành công với **`ws_fanout_p50_ms = 26,54 ms`**, **`ws_fanout_p95_ms = 66,76 ms <= 200 ms`** (`PG18_MESSAGES_ROWS = 12`).
   - Toàn bộ kiểm toán đóng gói 5 OS (`verify-package-budgets.{ps1,sh}`, iOS NSE Swift `0` SQLite WAL `< 24 MB`, `release-5os.yml`) và PITR WAL `RPO <= 15m` / `chat-admin-cli backup-seal/open` AEAD đều **`PASS 100%`**; dọn dẹp hậu kiểm sạch tuyệt đối (`REMAINING_GATEWAY_PROCS = 0`, `REMAINING_DBS = chat_videocall,postgres`, `TEMP_DIR_EXISTS = False`, `PYCACHE_EXISTS = False`).

---

## 2. Kết Quả Nhóm 1 — Phân Tích Tĩnh, Kiến Trúc, Khóa Hợp Đồng & Hạ Tầng (`main @ 6e6b4e4`)

| Hạng Mục Kiểm Chứng | Lệnh Thực Thi Độc Lập | Kết Quả | Số Liệu Thực Đo (`main @ 6e6b4e4`) |
| :--- | :--- | :---: | :--- |
| **Khóa Hợp Đồng Đóng Băng `48fa039..HEAD`** | `git diff --name-only 48fa039..HEAD -- proto/v1 server/migrations Cargo.toml Cargo.lock server/*/Cargo.toml core-sdk/Cargo.toml client/pubspec.{yaml,lock}` | **PASS** | **`CONTRACT_DIFF_COUNT = 0`** (`0` tệp thay đổi). |
| **Quét Trần `<= 400` Dòng, Anti-Junk-Drawer, Inline Test & `CR = 0`** | Quét toàn bộ `1.049` tệp `git ls-files` + kiểm tra `Cargo.lock` | **PASS** | `OVER400_CODE = []` (`0` tệp); `JUNK_FILES = []` (`0` tệp `utils`/`helpers`); `INLINE_MOD_TESTS = []` (`0` tệp); `CR_VIOLATIONS = []` (`CR = 0`); **`0` `openssl`/`openssl-sys`/`native-tls`**. |
| **Chính Sách Phụ Thuộc & 5 Cổng VSA/FSD** | `scripts/check-dependency-policy.ps1` + Docker `bash scripts/check-dependency-policy.sh` | **PASS** | **`PASSED (0 violations)`** trên cả Windows lẫn Linux. |
| **Rust Format & Strict Offline Clippy** | `cargo fmt --all -- --check` + `SQLX_OFFLINE=true cargo clippy -j 1 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS** | **`CLIPPY_EXIT = 0`** (`0` warnings, `0` errors trên toàn bộ 7 crate). |
| **5-OS Cross-Compile Gate** | `scripts/ci-cross-compile-5os.ps1` | **PASS** | `x86_64-pc-windows-msvc` **`PASSED` (`23,30s`)**; `ci.yml` & `release-5os.yml` khóa cứng SHA 40 ký tự + `permissions: contents: read`. |
| **FRB v2 Zero-Drift, Dart Format & Flutter Analyze** | Docker `chat-flutter-sdk:local`: `flutter_rust_bridge_codegen generate` + `dart format` + `flutter analyze --fatal-infos --fatal-warnings` | **PASS** | **`FRB_DRIFT = 0`**; **`230` tệp Dart chuẩn format (`0` changed, `5,93s`)**; **`No issues found!` (`62,3s`)**. |
| **Docker Compose Profiles & Shell Syntax** | `docker compose --env-file .env.example -f deploy/docker-compose.yml config -q` + `--profile cluster` + `bash -n` | **PASS** | Default & `--profile turn --profile app`: **`Exit 0`**; `--profile cluster` thiếu `CLUSTER_SHARED_SECRET`: **`Exit 1` (fail-closed)**, có secret `>= 32` ký tự hợp lệ: **`Exit 0`**; `bash -n deploy/backup/*.sh scripts/packaging/*.sh`: **`Exit 0`**. |

---

## 3. Kết Quả Nhóm 2 — Ma Trận Bài Kiểm Thử Tự Động Toàn Workspace (`main @ 6e6b4e4`)

| Bộ Kiểm Thử | Lệnh Thực Thi | Kết Quả | Số Lượng & Chỉ Số Đo Thực Nghiệm |
| :--- | :--- | :---: | :--- |
| **Workspace Unit Tests (7 Crates)** | `cargo test -j 1 --workspace --lib --bins` | **PASS** | **`456/456` passed (`0` failed)**: `chat-admin-cli` (`4`), `chat-common` (`37`), `chat-gateway` (`166`), `chat-proto` (`3`), `chat-sfu-node` (`22`), `chat-sync-engine` (`43`), `core-sdk` (`181`). |
| **`chat-sfu-node` Fuzz, Region & `CLOSE_PRODUCER`** | `cargo test -j 1 -p chat-sfu-node --tests` | **PASS** | **`17/17` passed (`6/6` binaries, `0` failed)**: `rtp_sdp_fuzz_property_test` (`4/4` — `4.000` RTP + `2.000` SDP, `0` panic), `sfu_close_producer_and_region_test` (`2/2`), `sfu_forwarding_and_bwe_test` (`2/2`), `sfu_lifecycle_and_capacity_test` (`4/4`), `sfu_security_hardening_test` (`4/4`), `smoke_test` (`1/1`). |
| **`core-sdk` AEAD VFS, E2EE, QUIC, Battery & FTS5 100k** | `encrypted_db_and_transfer_test` + `e2ee_protocol_and_spool_test` + `quic_and_smart_heartbeat_test` + `sync_epoch_and_tombstone_test` + `mobile_battery_proxy_test` + `--release fts_100k_benchmark_test` | **PASS** | **`17/17` passed (`0` failed)**: `encrypted_db_and_transfer_test` (`3/3`, `1,47s`), `e2ee_protocol_and_spool_test` (`5/5`, `0,23s`), `quic_and_smart_heartbeat_test` (`4/4`, `0,37s`), `sync_epoch_and_tombstone_test` (`2/2`), `mobile_battery_proxy_test` (`2/2`, `50,12s`), `fts_100k_benchmark_test` (`--release`): **`cold_start_ms = 36,97 ms <= 800 ms`**, **`P50 = 3,948 ms`**, **`P95 = 16,383 ms <= 30,0 ms`**, `P99 = 17,525 ms`, `Max = 20,584 ms`. |
| **`chat-sync-engine` Live PG 18.7** | `TEST_REQUIRE_LIVE_DB=1 cargo test -j 1 -p chat-sync-engine --tests -- --test-threads=1` | **PASS** | **`4/4` passed (`0` failed)**: `partition_ttl_and_idempotency_test` (`3/3`), `ttl_drop_and_tombstone_test` (`1/1`). |
| **`chat-gateway` Live PG 18.7 + MinIO (`22` Binaries)** | `TEST_REQUIRE_LIVE_DB=1 cargo test -j 1 -p chat-gateway --tests -- --test-threads=1` | **FAIL (`21/22` binaries PASS)** | **`43/44` tests passed**: `phase4_appsec_abuse_test` (`4/4`), `phase4_appsec_round2_test` (`2/2`), `phase4_e2ee_and_telemetry_test` (`1/1`), `phase4_quic_region_and_close_producer_test` (`1/1`), `load_and_drain_test` (`2/2`: `ack_p50=52,21ms`, `ack_p95=65,63ms`, `loss=0,00%`), và toàn bộ 16 binaries GĐ1–GĐ3 đều PASS.<br>**`1/22` binary FAILED (`4/4` lượt chạy)**: `phase4_cluster_and_singleflight_test` lỗi `ConnectError 10061` tại dòng `234` (**`BUG-P4-001`**). |
| **Flutter Unit, Widget & Phase 4 E2E** | Docker `chat-flutter-sdk:local`: `flutter test --reporter expanded` | **PASS** | **`130/130` passed (`0` failed, `53s`)**, bao gồm [phase4_e2ee_backup_and_packaging_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart). |

---

## 4. Kết Quả Nhóm 3 — Multi-Node Cluster Live Load Test & Kiểm Toán Đóng Gói 5 OS / Backup

### 4.1. Bảng Số Liệu Cụm 2 Node `chat-gateway.exe --release` (`gateway-1 :18081` ↔ `ClusterBroker` TCP ↔ `gateway-2 :18082`)

| Chỉ Số / Hạng Mục Kiểm Chứng | Ngưỡng Bắt Buộc (SLO / Gate) | Kết Quả Đo Thực Nghiệm (`task-416`) | Đánh Giá |
| :--- | :--- | :--- | :---: |
| **Sức khỏe cụm `/readyz` & `ClusterBroker` TCP** | `200 OK`, `connected_peers >= 1`, `healthy == true` | `health_ms`: `gw1 = 32,12 ms`, `gw2 = 11,18 ms`; cả 2 node: `connected_peers = 1`, `dropped_outbound_frames = 0`, `healthy = true` | **PASS** |
| **Singleflight Burst (`--singleflight-burst 500 --concurrency 64`)** | `singleflight_ok == 500/500`, `singleflight_p95_ms <= 200 ms` | **`singleflight_ok = 500/500` (`100%`)**, **`singleflight_p95_ms = 52,25 ms <= 200 ms`**, `singleflight_p99_ms = 64,01 ms`; `/admin/v1/cluster/status`: **`456/500` (`91,2%`) request được gộp** (`228/250` mỗi node; unit test `500 -> 1` DB query) | **PASS** |
| **Zero-PII Telemetry (`--telemetry-batches 5`)** | `telemetry_rejected_pii == true`, `telemetry_accepted > 0` | **`telemetry_rejected_pii = true` (`HTTP 400`)**, **`telemetry_accepted = 10`** (`telemetry_dropped = 0`, `PG18_TELEMETRY_ROWS = 10`) | **PASS** |
| **Geo-Region Directory & TURN IP-Binding (`SEC-G2-L01`)** | `regions_discovered >= 1`, `turn_ip_bound == true` | **`regions_discovered = 2`** (`ap-southeast`, `eu-central`), **`turn_ip_bound = true`** (`ice_ap = 200`, `ice_eu = 200`) | **PASS** |
| **Lệnh chuẩn `phase4_cluster_load_harness.py` (`ws_fanout_ms`)** | `exit_code == 0`, `errors == []`, `ws_fanout_ms <= 200 ms` | **`HARNESS_EXIT_CODE = 1`**, `ws_fanout_ms = 0.0`, `errors = [""]` do **`BUG-P4-002`** (gửi sai tag `10` thay vì `24`, đợi tag `12` thay vì `26`).<br>*Đối chứng bằng tag chuẩn `24 -> 26` trên cùng cụm*: **`10/10` tin nhắn xuyên node giao thành công**, **`ws_fanout_p50_ms = 26,54 ms`**, **`ws_fanout_p95_ms = 66,76 ms <= 200 ms`**, `PG18_MESSAGES_ROWS = 12` | **FAIL (`BUG-P4-002` trên harness)** |
| **RAM Đỉnh & Quét `100%` JSON Log 2 Node** | `0` rò rỉ PII / secret | `gw1`: `49,61 MiB` WS (`6,49 MiB` Priv), `gw2`: `48,91 MiB` WS (`5,84 MiB` Priv); quét `48/48` dòng JSON log = **`pii_secret_leak_count = 0`** | **PASS** |
| **Vệ Sinh Hậu Kiểm Bắt Buộc (`finally`)** | `0` proc, `DROP DATABASE WITH (FORCE)`, `0` tệp tạm/`__pycache__` | `REMAINING_GATEWAY_PROCS = 0`, `REMAINING_DBS = chat_videocall,postgres`, `TEMP_DIR_EXISTS = False`, `PYCACHE_EXISTS = False` | **PASS** |

### 4.2. Kiểm Toán Đóng Gói Thương Mại 5 OS, iOS NSE Swift & PITR Backup (`100% PASS`)

- **Ngân sách gói cài đặt 5 OS (`US-030`, `ADR-010`)**: Diễn tập thực nghiệm cả mẫu đạt và mẫu vượt trần trên [verify-package-budgets.ps1](file:///D:/Project/Idea/chat_videocall/scripts/packaging/verify-package-budgets.ps1) (`.exe` `10 MiB` -> `PASS`, `50 MB > 45 MB` -> `FAIL`, `app-universal-release.apk` -> `FAIL`) và [verify-package-budgets.sh](file:///D:/Project/Idea/chat_videocall/scripts/packaging/verify-package-budgets.sh) (`.deb` `<= 45 MB`, `.AppImage <= 75 MB` + cấm bundle `libpipewire`/`libwayland`/`libdrm`/`libgbm`, split-ABI `.apk <= 35 MB`); kiểm tra `chat-client.{iss,wxs}`, `Release.entitlements`, `debian/control.in`, `build.gradle.kts`, [release-5os.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/release-5os.yml) (`SHA-256` checksums + attestation).
- **iOS Notification Service Extension (`US-032` AC#4)**: Đối soát `client/ios/NotificationServiceExtension/*.swift` xác nhận **`0` tham chiếu SQLite/WAL**, bộ nhớ `< 24 MB` Jetsam-safe, sinh nonce bằng `SecRandomCopyBytes`, ghi nguyên tử `.tmp` -> `*.spool.enc` (`"NSEP" 0x01` + `ChaChaPoly`).
- **PITR WAL `RPO <= 15m` & Backup AEAD (`US-044` AC#2, `SEC-G4-M01`)**: Diễn tập [wal-archive-s3.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/wal-archive-s3.sh) `check-rpo` (`lag = 0s <= 900s` -> `PASS`, `lag = 905s > 900s` -> `FAIL`); diễn tập `chat-admin-cli.exe backup-seal` / `backup-open` (`seal_exit = 0`, `open_exit = 0`, `byte_exact = True`, lật 1 byte cuối -> `tamper_exit = 1` & xóa sạch tệp đích `bad_out_exists = False`).

---

## 5. Ma Trận Truy Vết 7 User Stories GĐ4, `CLOSE_PRODUCER` & `SEC-G2-L01..L03`

| Hạng Mục | Trạng Thái Mã Sản Xuất | Trạng Thái Kiểm Thử Tự Động / Harness | Đánh Giá Chung |
| :--- | :---: | :---: | :---: |
| **`US-030`** (Đóng gói 5 OS & Budget Gate) | **PASS** | **PASS** (`verify-package-budgets.{ps1,sh}`, Flutter E2E) | **PASS** |
| **`US-031`** (`EncryptedPageVfs`, LAN QR 60% Resume, `< 50 MiB` LRU) | **PASS** | **PASS** (`encrypted_db_and_transfer_test` `3/3`, Flutter E2E) | **PASS** |
| **`US-032`** (`X3DH` + `Double Ratchet` + `Sender Keys`, Backup Argon2id, iOS NSE Spool) | **PASS** | **PASS** (`e2ee_protocol_and_spool_test` `5/5`, `phase4_e2ee_and_telemetry_test`, `phase4_appsec_*`) | **PASS** |
| **`US-033`** (QUIC `0-RTT` Anti-Replay, WSS Fallback `<= 2s`, Smart Heartbeat `45s..300s`) | **PASS** | **PASS** (`quic_and_smart_heartbeat_test` `4/4`, `phase4_quic_region_and_close_producer_test`) | **PASS** |
| **`US-043`** (`ClusterBroker` TCP HMAC, `Singleflight 500->1`, Zero-PII Telemetry) | **PASS** | **FAIL** (`BUG-P4-001` tại `phase4_cluster_and_singleflight_test.rs:234` & `BUG-P4-002` tại `phase4_cluster_load_harness.py:259,267`) | **CẦN SỬA TEST/HARNESS** |
| **`US-044`** (`ShardRouter`, `ReadReplicaSelector`, PITR WAL `RPO <= 15m`, Geo-Region `<= 30s`) | **PASS** | **PASS** (Logic sản xuất PASS; liên đới tệp test cụm `BUG-P4-001`) | **CẦN SỬA TEST CỤM** |
| **`US-045`** (Multi-Region SFU/TURN Steering, QUIC Listener, Graceful Drain) | **PASS** | **PASS** (`phase4_quic_region_and_close_producer_test`, `sfu_close_producer_and_region_test`) | **PASS** |
| **`CLOSE_PRODUCER` (`LOW-G3-P3-01`) & `SEC-G2-L01..L03`** | **PASS** | **PASS** (`phase4_appsec_abuse_test` `4/4`, `rtp_sdp_fuzz_property_test` `4/4`) | **PASS** |

---

## 6. Kết Luận & Yêu Cầu Khắc Phục Trước Tái Kiểm Định Vòng 2

- **Thống kê lỗi mở**: **`0` Critical (`Sev-1`) | `2` Major (`Sev-2`: `BUG-P4-001`, `BUG-P4-002`) | `0` Minor (`Sev-3`)** — chi tiết đầy đủ tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md).
- **Phán quyết chính thức `WP-42` Vòng 1 (`main @ 6e6b4e4`)**: **`[FAIL - CẦN SỬA LỖI]`** — Đề nghị `@coordinator` giao `dev-wp37` sửa gọn 2 lỗi `BUG-P4-001` (cấu hình runtime/concurrency cho `phase4_cluster_and_singleflight_test.rs` tương thích Winsock Windows) và `BUG-P4-002` (sửa tag Protobuf `10/12 -> 24/26` trong `scripts/load-test/phase4_cluster_load_harness.py`), sau đó chuyển lại `@qa-wp42` tái kiểm định Vòng 2 để đóng dấu `[PASS - ĐẠT DoD]`.
