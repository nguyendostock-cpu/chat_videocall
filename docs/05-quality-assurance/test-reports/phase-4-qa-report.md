# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 4 (`phase-4-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)
- **Giai đoạn**: Giai đoạn 4 (`GĐ4` — Sprint 7–8: **7 User Stories / 53 SP** `US-030`..`US-033`, `US-043`..`US-045` + **`CLOSE_PRODUCER` `LOW-G3-P3-01`** + đóng nợ bảo mật **`SEC-G2-L01..L03`** + **`0%` hồi quy 38 US GĐ1–GĐ3**)
- **Gói công việc**: `WP-42` (Wave 5 Vòng 1 `@ 6e6b4e4` → **Wave 4B.2 Tái Kiểm Định Độc Lập Vòng 2 `@ 7153e06`**) — Kiểm Định QA Độc Lập Giai Đoạn 4 & Multi-Node Cluster Load Test
- **Đơn vị thực hiện độc lập**: `qa-wp42` (`agile-qa` — tách biệt 100% khỏi nhóm phát triển/vá lỗi, tuân thủ nghiêm ngặt *Zero Self-Review* & *Zero Production/Test/Script Edits*)
- **Baseline mã nguồn kiểm định**:
  - **Vòng 1**: `main @ 6e6b4e4` (sau khi `WP-41` Vòng 2 đạt **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`** tại `40aecfe` / `93d5aa9`; phát hiện `BUG-P4-001` & `BUG-P4-002`, commit hồ sơ QA tại `b495c77`)
  - **Nghiệm thu Vòng 2**: **`main @ 7153e06`** (sau khi hợp nhất nhánh Wave 4B.1 `f759c2f` sửa đúng 2 tệp `server/gateway/tests/phase4_cluster_and_singleflight_test.rs` & `scripts/load-test/phase4_cluster_load_harness.py`)
- **Tài liệu đối chiếu bắt buộc**:
  - [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (§9.1–§9.4 `WP-32`..`WP-42`), [product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md) (`US-030`..`US-033`, `US-043`..`US-045`)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-010`), [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md), [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md), [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md), [screen-specs.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/screen-specs.md)
  - [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-41` Vòng 2 `[SECURITY PASS]`)
  - [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py) & [verify-package-budgets.ps1](file:///D:/Project/Idea/chat_videocall/scripts/packaging/verify-package-budgets.ps1)
- **Ngày hoàn thành Vòng 2**: `2026-11-24`
- **PHÁN QUYẾT CUỐI CÙNG (`WP-42` VÒNG 2 @ `7153e06`)**: **`[PASS - ĐẠT DoD]`**

---

## 1. Tóm Tắt Điều Hành (Executive Summary — Nghiệm Thu Vòng 2 @ `7153e06`)

`qa-wp42` (`agile-qa`) đã thực thi kiểm định độc lập Vòng 1 (`main @ 6e6b4e4`) và tái kiểm định Vòng 2 (`main @ 7153e06`) trên cụm dịch vụ thật (**PostgreSQL `18.7-alpine`**, **MinIO/Silo S3**, **Nginx `1.30.7-alpine`**, **`coturn` `4.6.3-alpine`**, **Rust `1.94.1`**, **Docker `chat-flutter-sdk:local` Flutter `3.41.5` / Dart `3.11.3` / `flutter_rust_bridge_codegen`**, **Python `3.14`**), xác minh đóng triệt để cả 2 lỗi `BUG-P4-001` và `BUG-P4-002`:

1. **Nhóm 1 — Tĩnh, Kiến trúc 5 Cổng, Khóa Hợp Đồng `48fa039..HEAD` & Hạ Tầng (`100% PASS`)**:
   - **Phạm Vi Bản Vá Wave 4B.1**: `git diff --name-only b495c77..HEAD` chỉ chứa đúng 2 tệp [phase4_cluster_and_singleflight_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase4_cluster_and_singleflight_test.rs) (`347 <= 360` dòng, `CR = 0`) và [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py) (`310 <= 400` dòng, `CR = 0`); **`CONTRACT_DIFF_COUNT = 0`** (`48fa039..HEAD` trên toàn bộ `.proto`, `server/migrations`, `Cargo.*`, `client/pubspec.*`).
   - **Quét Kho Git (`1.050` tệp)**: **`0` tệp production/test/packaging `> 400` dòng**; **`0` tệp `utils`/`util`/`helpers`/`helper`**; **`0` inline `#[cfg(test)] mod tests {`**; **`CR = 0` (`100% LF`)**; **`0` `openssl`/`openssl-sys`/`native-tls`** trong `Cargo.lock`.
   - **Chính Sách Kiến Trúc & Linter**: [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1) & Linux `bash scripts/check-dependency-policy.sh` đạt **`PASSED (0 violations)`**; `cargo fmt --all -- --check` (`Exit 0`); `SQLX_OFFLINE=true cargo clippy -j 1 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` đạt **`0` warnings, `0` errors** trên toàn 7 crate (bao gồm tái kiểm tra clippy trên `phase4_cluster_and_singleflight_test` ở Vòng 2 = `0` warnings); `scripts/ci-cross-compile-5os.ps1` (`23,30s`, `Exit 0`); `FRB_DRIFT = 0`; `dart format` (`230` tệp, `0` changed); `flutter analyze --fatal-infos --fatal-warnings` (`No issues found!`, `62,3s`); `docker compose config -q` (default, `--profile turn --profile app`, fail-closed `--profile cluster`) và `bash -n deploy/backup/*.sh scripts/packaging/*.sh` đều **`PASS`**.
2. **Nhóm 2 — Toàn Bộ `664/664` Bài Kiểm Thử Tự Động Toàn Workspace (`100% PASS`, `0` Failed)**:
   - **Workspace Unit Tests (`--workspace --lib --bins`)**: **`456/456` passed (`0` failed)**: `chat-admin-cli` (`4`), `chat-common` (`37`), `chat-gateway` (`166`), `chat-proto` (`3`), `chat-sfu-node` (`22`), `chat-sync-engine` (`43`), `core-sdk` (`181`).
   - **`chat-sfu-node --tests` (`6/6` binaries)**: **`17/17` passed (`0` failed)**, gồm `rtp_sdp_fuzz_property_test` (`4/4` — `4.000` gói RTP ngẫu nhiên + cắt cụt mọi độ dài + `2.000` SDP thù địch, `0` panic) và `sfu_close_producer_and_region_test` (`2/2` — `CLOSE_PRODUCER` anti-BOLA + `RegionMediaDirectory` failover `<= 30s`).
   - **`core-sdk` Integration & Release Benchmark**: `e2ee_protocol_and_spool_test` (`5/5`), `encrypted_db_and_transfer_test` (`3/3`), `quic_and_smart_heartbeat_test` (`4/4`), `sync_epoch_and_tombstone_test` (`2/2`), `mobile_battery_proxy_test` (`2/2`, `50,12s`), và `--release fts_100k_benchmark_test` (`1/1`: **`cold_start_ms = 36,97 ms <= 800 ms`**, **`P50 = 3,948 ms`**, **`P95 = 16,383 ms <= 30,0 ms` Desktop / `<= 50,0 ms` Gate**, `P99 = 17,525 ms`, `Max = 20,584 ms`).
   - **Flutter Unit, Widget & Phase 4 E2E**: **`130/130` passed (`0` failed, `53s`)**, gồm [phase4_e2ee_backup_and_packaging_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart).
   - **Live PG18 + MinIO (`TEST_REQUIRE_LIVE_DB=1`)**: `chat-sync-engine --tests` **`4/4` passed**; `chat-gateway --tests` đạt **`22/22` binaries (`44/44` tests) passed `100%`**, trong đó `phase4_cluster_and_singleflight_test` vượt qua **`3/3` lượt chạy liên tiếp trên Live PG18** (`7,78s`, `7,18s`, `9,60s`, **`0` lỗi Winsock `10061`** — đóng hoàn toàn **`BUG-P4-001`**).
3. **Nhóm 3 — Multi-Node Cluster Live Load Test (`2` Node `chat-gateway.exe --release`, Lệnh Chuẩn Không Chỉnh Sửa — `100% PASS`) & Kiểm Toán 5-OS Packaging / Backup**:
   - Thực thi trực tiếp lệnh chuẩn [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py) (`--nodes http://127.0.0.1:18081,http://127.0.0.1:18082 --singleflight-burst 500 --telemetry-batches 5 --concurrency 64`) trên cụm 2 tiến trình `gateway-1` & `gateway-2` nối qua `ClusterBroker` TCP HMAC-SHA256 (`connected_peers = 1`, `healthy = true`, `dropped_outbound_frames = 0`):
     - **`HARNESS_EXIT_CODE = 0`**, **`passed = true`**, **`errors = []`** (đóng hoàn toàn **`BUG-P4-002`**).
     - **`ws_fanout_ms = 122,87 ms <= 200 ms`** (kèm probe 10 tin 2 chiều `gw1 <-> gw2`: `ws_fanout_p50_ms = 83,65 ms`, `ws_fanout_p95_ms = 147,52 ms <= 200 ms`, `PG18_MESSAGES_ROWS = 13`).
     - **`singleflight_ok = 500/500` (`100%`)**, **`singleflight_p95_ms = 50,15 ms <= 200 ms`** (`p99 = 57,19 ms`); `/admin/v1/cluster/status` ghi nhận **`468/500` (`93,6%`) request được gộp Singleflight** (`gw1 = 235/250`, `gw2 = 233/250`; cộng thêm unit test `500 -> 1` DB query).
     - **`telemetry_rejected_pii = true` (`HTTP 400`)**, **`telemetry_accepted = 10`** (`PG18_TELEMETRY_ROWS = 10`), **`regions_discovered = 2`** (`ap-southeast`, `eu-central`), **`turn_ip_bound = true`**, Peak RAM `gw1 = 49,27 MiB` WS (`5,39 MiB` Priv) & `gw2 = 48,44 MiB` WS (`5,16 MiB` Priv), quét `100%` (`46/46`) dòng JSON log 2 node = **`0` rò rỉ PII/secret**.
   - Kiểm toán đóng gói 5 OS (`verify-package-budgets.{ps1,sh}`, iOS NSE Swift `0` SQLite WAL `< 24 MB`, `release-5os.yml`) và PITR WAL `RPO <= 15m` / `chat-admin-cli backup-seal/open` AEAD đều **`PASS 100%`**; dọn dẹp hậu kiểm sạch tuyệt đối (`REMAINING_GATEWAY_PROCS = 0`, `REMAINING_DBS = chat_videocall,postgres`, `TEMP_DIR_EXISTS = False`, `PYCACHE_EXISTS = False`).

---

## 2. Kết Quả Nhóm 1 — Phân Tích Tĩnh, Kiến Trúc, Khóa Hợp Đồng & Hạ Tầng (`main @ 7153e06`)

| Hạng Mục Kiểm Chứng | Lệnh Thực Thi Độc Lập | Kết Quả | Số Liệu Thực Đo Vòng 2 (`main @ 7153e06`) |
| :--- | :--- | :---: | :--- |
| **Khóa Hợp Đồng Đóng Băng `48fa039..HEAD`** | `git diff --name-only 48fa039..HEAD -- proto/v1 server/migrations Cargo.toml Cargo.lock server/*/Cargo.toml core-sdk/Cargo.toml client/pubspec.{yaml,lock}` | **PASS** | **`CONTRACT_DIFF_COUNT = 0`** (`0` tệp thay đổi); `b495c77..7153e06` chỉ sửa đúng 2 tệp của Wave 4B.1. |
| **Quét Trần `<= 400` Dòng, Anti-Junk-Drawer, Inline Test & `CR = 0`** | Quét toàn bộ `1.050` tệp `git ls-files` + kiểm tra `Cargo.lock` | **PASS** | `OVER400_CODE = []` (`0` tệp); `JUNK_FILES = []` (`0` tệp `utils`/`helpers`); `INLINE_MOD_TESTS = []` (`0` tệp); `CR_VIOLATIONS = []` (`CR = 0`); **`0` `openssl`/`openssl-sys`/`native-tls`**. |
| **Chính Sách Phụ Thuộc & 5 Cổng VSA/FSD** | `scripts/check-dependency-policy.ps1` + Docker `bash scripts/check-dependency-policy.sh` | **PASS** | **`PASSED (0 violations)`** trên cả Windows lẫn Linux. |
| **Rust Format & Strict Offline Clippy** | `cargo fmt --all -- --check` + `SQLX_OFFLINE=true cargo clippy -j 1 --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS** | **`CLIPPY_EXIT = 0`** (`0` warnings, `0` errors trên toàn bộ 7 crate + tái kiểm tra `phase4_cluster_and_singleflight_test` Vòng 2 = `0` warnings). |
| **5-OS Cross-Compile Gate** | `scripts/ci-cross-compile-5os.ps1` | **PASS** | `x86_64-pc-windows-msvc` **`PASSED` (`23,30s`)**; `ci.yml` & `release-5os.yml` khóa cứng SHA 40 ký tự + `permissions: contents: read`. |
| **FRB v2 Zero-Drift, Dart Format & Flutter Analyze** | Docker `chat-flutter-sdk:local`: `flutter_rust_bridge_codegen generate` + `dart format` + `flutter analyze --fatal-infos --fatal-warnings` | **PASS** | **`FRB_DRIFT = 0`**; **`230` tệp Dart chuẩn format (`0` changed, `5,93s`)**; **`No issues found!` (`62,3s`)**. |
| **Docker Compose Profiles & Shell Syntax** | `docker compose --env-file .env.example -f deploy/docker-compose.yml config -q` + `--profile cluster` + `bash -n` | **PASS** | Default & `--profile turn --profile app`: **`Exit 0`**; `--profile cluster` thiếu `CLUSTER_SHARED_SECRET`: **`Exit 1` (fail-closed)**, có secret `>= 32` ký tự hợp lệ: **`Exit 0`**; `bash -n deploy/backup/*.sh scripts/packaging/*.sh`: **`Exit 0`**. |

---

## 3. Kết Quả Nhóm 2 — Toàn Bộ `664/664` Bài Kiểm Thử Tự Động (`main @ 7153e06`)

| Bộ Kiểm Thử | Lệnh Thực Thi | Kết Quả | Số Lượng & Chỉ Số Đo Thực Nghiệm Vòng 2 |
| :--- | :--- | :---: | :--- |
| **Workspace Unit Tests (7 Crates)** | `cargo test -j 1 --workspace --lib --bins` | **PASS** | **`456/456` passed (`0` failed)**: `chat-admin-cli` (`4`), `chat-common` (`37`), `chat-gateway` (`166`), `chat-proto` (`3`), `chat-sfu-node` (`22`), `chat-sync-engine` (`43`), `core-sdk` (`181`). |
| **`chat-sfu-node` Fuzz, Region & `CLOSE_PRODUCER`** | `cargo test -j 1 -p chat-sfu-node --tests` | **PASS** | **`17/17` passed (`6/6` binaries, `0` failed)**: `rtp_sdp_fuzz_property_test` (`4/4` — `4.000` RTP + `2.000` SDP, `0` panic), `sfu_close_producer_and_region_test` (`2/2`), `sfu_forwarding_and_bwe_test` (`2/2`), `sfu_lifecycle_and_capacity_test` (`4/4`), `sfu_security_hardening_test` (`4/4`), `smoke_test` (`1/1`). |
| **`core-sdk` AEAD VFS, E2EE, QUIC, Battery & FTS5 100k** | `encrypted_db_and_transfer_test` + `e2ee_protocol_and_spool_test` + `quic_and_smart_heartbeat_test` + `sync_epoch_and_tombstone_test` + `mobile_battery_proxy_test` + `--release fts_100k_benchmark_test` | **PASS** | **`17/17` passed (`0` failed)**: `encrypted_db_and_transfer_test` (`3/3`, `1,47s`), `e2ee_protocol_and_spool_test` (`5/5`, `0,23s`), `quic_and_smart_heartbeat_test` (`4/4`, `0,37s`), `sync_epoch_and_tombstone_test` (`2/2`), `mobile_battery_proxy_test` (`2/2`, `50,12s`), `fts_100k_benchmark_test` (`--release`): **`cold_start_ms = 36,97 ms <= 800 ms`**, **`P50 = 3,948 ms`**, **`P95 = 16,383 ms <= 30,0 ms`**, `P99 = 17,525 ms`, `Max = 20,584 ms`. |
| **`chat-sync-engine` Live PG 18.7** | `TEST_REQUIRE_LIVE_DB=1 cargo test -j 1 -p chat-sync-engine --tests -- --test-threads=1` | **PASS** | **`4/4` passed (`0` failed)**: `partition_ttl_and_idempotency_test` (`3/3`), `ttl_drop_and_tombstone_test` (`1/1`). |
| **`chat-gateway` Live PG 18.7 + MinIO (`22/22` Binaries)** | `TEST_REQUIRE_LIVE_DB=1 cargo test -j 1 -p chat-gateway --tests -- --test-threads=1` | **PASS** | **`44/44` tests passed trên `22/22` binaries (`0` failed)**: `phase4_cluster_and_singleflight_test` (**`3/3` lượt liên tiếp PASS**: `7,78s`, `7,18s`, `9,60s`, `0` lỗi `10061` — đóng `BUG-P4-001`), `phase4_appsec_abuse_test` (`4/4`), `phase4_appsec_round2_test` (`2/2`), `phase4_e2ee_and_telemetry_test` (`1/1`), `phase4_quic_region_and_close_producer_test` (`1/1`), `load_and_drain_test` (`2/2`: `ack_p50=52,21ms`, `ack_p95=65,63ms`, `loss=0,00%`), và toàn bộ 16 binaries GĐ1–GĐ3. |
| **Flutter Unit, Widget & Phase 4 E2E** | Docker `chat-flutter-sdk:local`: `flutter test --reporter expanded` | **PASS** | **`130/130` passed (`0` failed, `53s`)**, bao gồm [phase4_e2ee_backup_and_packaging_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase4_e2ee_backup_and_packaging_e2e_test.dart). |

---

## 4. Kết Quả Nhóm 3 — Multi-Node Cluster Live Load Test (Vòng 1 vs Vòng 2) & Kiểm Toán 5 OS / Backup

### 4.1. Bảng Số Liệu Cụm 2 Node `chat-gateway.exe --release` (`gateway-1 :18081` ↔ `ClusterBroker` TCP ↔ `gateway-2 :18082`)

| Chỉ Số / Hạng Mục Kiểm Chứng | Ngưỡng Bắt Buộc (SLO / Gate) | Vòng 1 (`6e6b4e4`) | Vòng 2 (`7153e06` — Lệnh Chuẩn) | Đánh Giá |
| :--- | :--- | :--- | :--- | :---: |
| **Mã thoát `phase4_cluster_load_harness.py` & `passed`** | `exit_code == 0`, `passed == true`, `errors == []` | `exit 1` (`BUG-P4-002`: tag `10/12`) | **`HARNESS_EXIT_CODE = 0`**, **`passed = true`**, **`errors = []`** | **PASS** |
| **Sức khỏe cụm `/readyz` & `ClusterBroker` TCP** | `200 OK`, `connected_peers >= 1`, `healthy == true` | `32,12 / 11,18 ms`, `peers=1` | `gw1 = 29,37 ms`, `gw2 = 12,90 ms`; cả 2 node: `connected_peers = 1`, `dropped_outbound_frames = 0`, `healthy = true` | **PASS** |
| **Fanout WS Xuyên Node (`ws_fanout_ms`)** | **`<= 200,0 ms`** | `0.0` (probe phụ `24->26`: `p95=66,76 ms`) | **`ws_fanout_ms = 122,87 ms <= 200 ms`** *(probe 10 tin 2 chiều: `p50 = 83,65 ms`, `p95 = 147,52 ms <= 200 ms`, `PG18_MESSAGES_ROWS = 13`)* | **PASS** |
| **Singleflight Burst (`--singleflight-burst 500 --concurrency 64`)** | `singleflight_ok == 500/500`, `singleflight_p95_ms <= 200 ms` | `500/500`, `p95 = 52,25 ms` (`456/500` gộp) | **`singleflight_ok = 500/500` (`100%`)**, **`singleflight_p95_ms = 50,15 ms <= 200 ms`**, `p99 = 57,19 ms`; **`468/500` (`93,6%`) request được gộp** (`gw1 = 235/250`, `gw2 = 233/250`; unit test `500 -> 1` DB query) | **PASS** |
| **Zero-PII Telemetry (`--telemetry-batches 5`)** | `telemetry_rejected_pii == true`, `telemetry_accepted > 0` | `true` (`400`), `accepted = 10` | **`telemetry_rejected_pii = true` (`HTTP 400`)**, **`telemetry_accepted = 10`** (`PG18_TELEMETRY_ROWS = 10`, `dropped = 0`) | **PASS** |
| **Geo-Region Directory & TURN IP-Binding (`SEC-G2-L01`)** | `regions_discovered >= 1`, `turn_ip_bound == true` | `regions = 2`, `ip_bound = true` | **`regions_discovered = 2`** (`ap-southeast`, `eu-central`), **`turn_ip_bound = true`** (`ice_ap = 200`, `ice_eu = 200`) | **PASS** |
| **RAM Đỉnh & Quét `100%` JSON Log 2 Node** | `0` rò rỉ PII / secret | `49,61 / 48,91 MiB`, `0` PII | `gw1`: **`49,27 MiB` WS (`5,39 MiB` Priv)**, `gw2`: **`48,44 MiB` WS (`5,16 MiB` Priv)**; quét `46/46` dòng JSON log = **`pii_secret_leak_count = 0`** | **PASS** |
| **Vệ Sinh Hậu Kiểm Bắt Buộc (`finally`)** | `0` proc, `DROP DATABASE WITH (FORCE)`, `0` tệp tạm/`__pycache__` | Sạch `100%` | `REMAINING_GATEWAY_PROCS = 0`, `REMAINING_DBS = chat_videocall,postgres`, `TEMP_DIR_EXISTS = False`, `PYCACHE_EXISTS = False` | **PASS** |

### 4.2. Kiểm Toán Đóng Gói Thương Mại 5 OS, iOS NSE Swift & PITR Backup (`100% PASS`)

- **Ngân sách gói cài đặt 5 OS (`US-030`, `ADR-010`)**: Diễn tập thực nghiệm cả mẫu đạt và mẫu vượt trần trên [verify-package-budgets.ps1](file:///D:/Project/Idea/chat_videocall/scripts/packaging/verify-package-budgets.ps1) (`.exe` `10 MiB` -> `PASS`, `50 MB > 45 MB` -> `FAIL`, `app-universal-release.apk` -> `FAIL`) và [verify-package-budgets.sh](file:///D:/Project/Idea/chat_videocall/scripts/packaging/verify-package-budgets.sh) (`.deb <= 45 MB`, `.AppImage <= 75 MB` + cấm bundle `libpipewire`/`libwayland`/`libdrm`/`libgbm`, split-ABI `.apk <= 35 MB`); kiểm tra `chat-client.{iss,wxs}`, `Release.entitlements`, `debian/control.in`, `build.gradle.kts`, [release-5os.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/release-5os.yml) (`SHA-256` checksums + attestation).
- **iOS Notification Service Extension (`US-032` AC#4)**: Đối soát `client/ios/NotificationServiceExtension/*.swift` xác nhận **`0` tham chiếu SQLite/WAL**, bộ nhớ `< 24 MB` Jetsam-safe, sinh nonce bằng `SecRandomCopyBytes`, ghi nguyên tử `.tmp` -> `*.spool.enc` (`"NSEP" 0x01` + `ChaChaPoly`).
- **PITR WAL `RPO <= 15m` & Backup AEAD (`US-044` AC#2, `SEC-G4-M01`)**: Diễn tập [wal-archive-s3.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/wal-archive-s3.sh) `check-rpo` (`lag = 0s <= 900s` -> `PASS`, `lag = 905s > 900s` -> `FAIL`); diễn tập `chat-admin-cli.exe backup-seal` / `backup-open` (`seal_exit = 0`, `open_exit = 0`, `byte_exact = True`, lật 1 byte cuối -> `tamper_exit = 1` & xóa sạch tệp đích `bad_out_exists = False`).

---

## 5. Ma Trận Truy Vết 7 User Stories GĐ4, `CLOSE_PRODUCER` & `SEC-G2-L01..L03` (Vòng 2 @ `7153e06`)

| Hạng Mục | Trạng Thái Mã Sản Xuất | Trạng Thái Kiểm Thử Tự Động & Cluster Harness Vòng 2 | Đánh Giá Chung |
| :--- | :---: | :---: | :---: |
| **`US-030`** (Đóng gói 5 OS & Budget Gate) | **PASS** | **PASS** (`verify-package-budgets.{ps1,sh}`, Flutter E2E) | **PASS** |
| **`US-031`** (`EncryptedPageVfs`, LAN QR 60% Resume, `< 50 MiB` LRU) | **PASS** | **PASS** (`encrypted_db_and_transfer_test` `3/3`, FTS5 `P95=16,38ms`) | **PASS** |
| **`US-032`** (`X3DH` + `Double Ratchet` + `Sender Keys`, Backup Argon2id, iOS NSE Spool) | **PASS** | **PASS** (`e2ee_protocol_and_spool_test` `5/5`, `phase4_e2ee_and_telemetry_test`, `phase4_appsec_*`) | **PASS** |
| **`US-033`** (QUIC `0-RTT` Anti-Replay, WSS Fallback `<= 2s`, Smart Heartbeat `45s..300s`) | **PASS** | **PASS** (`quic_and_smart_heartbeat_test` `4/4`, `phase4_quic_region_and_close_producer_test`) | **PASS** |
| **`US-043`** (`ClusterBroker` TCP HMAC, `Singleflight 500->1`, Zero-PII Telemetry) | **PASS** | **PASS** (`phase4_cluster_and_singleflight_test` `3/3` PASS & `phase4_cluster_load_harness.py` `exit 0` — đã đóng `BUG-P4-001..002`) | **PASS** |
| **`US-044`** (`ShardRouter`, `ReadReplicaSelector`, PITR WAL `RPO <= 15m`, Backup AEAD) | **PASS** | **PASS** (`phase4_cluster_and_singleflight_test` `3/3` PASS, `wal-archive-s3.sh`, `backup-seal/open`) | **PASS** |
| **`US-045`** (Multi-Region SFU/TURN Failover `<= 30s`, QUIC Listener, Graceful Drain) | **PASS** | **PASS** (`phase4_quic_region_and_close_producer_test`, `sfu_close_producer_and_region_test`) | **PASS** |
| **`CLOSE_PRODUCER` (`LOW-G3-P3-01`) & `SEC-G2-L01..L03`** | **PASS** | **PASS** (`phase4_appsec_abuse_test` `4/4`, `rtp_sdp_fuzz_property_test` `4/4`) | **PASS** |

---

## 6. Kết Luận & Kiến Nghị Trình Duyệt Gate 3 Giai Đoạn 4 (`WP-43`)

- **Tình trạng khuyết tật tồn đọng**: **`0` Critical (`Sev-1`) | `0` Major (`Sev-2`) | `0` Minor (`Sev-3`) | `0` Observation mở** (toàn bộ `10/10` hạng mục AppSec & QA Giai đoạn 4, gồm `BUG-P4-001` và `BUG-P4-002`, đều đạt `VERIFIED / CLOSED` tại [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md)).
- **Phán quyết chính thức của `agile-qa` (`qa-wp42`) cho `WP-42` Vòng 2 (`main @ 7153e06`)**: **`[PASS - ĐẠT DoD]`** — Đủ 100% điều kiện bàn giao sang `WP-43` (`agile-critic` phản biện độc lập cuối dự án) và đệ trình Người dùng nghiệm thu đóng **Gate 3 (Giai đoạn 4 — Toàn Dự Án 45/45 User Stories)**.
