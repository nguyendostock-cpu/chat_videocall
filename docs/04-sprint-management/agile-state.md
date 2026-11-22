# Trạng Thái Điều Phối Dự Án (`agile-state.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Không gian làm việc**: `D:\Project\Idea\chat_videocall`
- **Cập nhật lần cuối**: 2026-11-22
- **Chặng hiện tại**: `Chặng 3: Thực Thi Giai Đoạn 1 (GĐ1a + GĐ1b: Wave 3 DONE → Wave 4 WP-11 + WP-12)`

## 1. Trạng thái các Cổng Duyệt (Gates)

| Gate | Nội dung | Trạng thái | Ghi chú |
| :--- | :--- | :--- | :--- |
| **Gate 1** | Discovery, Phased Roadmap & Product Backlog | `APPROVED (2026-11-21)` | Người dùng đã duyệt Gate 1 & chốt 4 quyết định `G1-D1`..`G1-D4` (giải quyết `OQ-01`..`OQ-06`) |
| **Gate 2** | Tech Stack, Architecture, Contracts & Sprint Plan | `APPROVED (2026-11-22)` | Người dùng đã duyệt Gate 2 & 5 Đánh đổi Chiến lược (`G2-D1`..`G2-D3`); `agile-critic` chấm `[APPROVED FOR GATE]` (10/10 phát hiện đã đóng) |
| **Gate 3** | Implementation, QA Verification & Production Readiness | `IN_PROGRESS (Phase 1: Wave 3 DONE → Wave 4 WP-11 + WP-12)` | Đã chốt Wave 3 (`WP-09` + `WP-10`): `172` Rust unit + `7` Live PG18/MinIO integration + `29` Flutter tests = **`208` tests xanh**, `0` FRB drift, `0` vi phạm Policy; đang mở khóa Wave 4 (`WP-11` → `WP-12`) |

## 2. Mục tiêu & Quyết định Đã Chốt (`A1`–`A4`, `G1-D1`..`G1-D4`, `G2-D1`..`G2-D3`)

- **5 Hệ điều hành Client mục tiêu**: Windows, macOS, Linux (Ubuntu/Debian `.deb` & `AppImage`), Android, iOS.
- **Triết lý kỹ thuật cốt lõi**: Hiệu năng tối đa, tiêu thụ CPU/RAM/băng thông/pin thấp nhất có thể, kế thừa tinh hoa từ WhatsApp, Facebook Messenger (LightSpeed/MSYS/Iris), Telegram (TDLib/MTProto/tgcalls), Discord (Rust/Request Coalescing), Signal (`libsignal`/`RingRTC`/Rust SFU), WeChat (`Mars`/`WCDB`) và Zalo (`RocksDB`/Call Core).

### 4 Quyết định nền tảng (`A1`–`A4`):
1. **A1 — Triển khai & Quy mô (Hybrid Phân tầng Phần cứng Trung thực)**:
   - Khởi chạy **GĐ1–GĐ2** (Chat + 1-1 P2P/`coturn`, ≤ 2.000 WS online, 100–150 msg/s) trên **1 VPS 2 GB RAM / 2 vCPU** (Peak RSS ≤ 1.400 MB / 68.4%).
   - Nâng lên **1 VPS 4 GB RAM / 2–4 vCPU** từ **GĐ3** khi bật SFU 5–10 phòng (≤ 5.000 WS online, 150–300 msg/s, Peak RSS ≤ 3.000 MB / 73.2%).
   - Sẵn sàng mở rộng ngang lên **100.000+ người dùng** ở **GĐ4**.
2. **A2 — Lưu trữ & Đồng bộ tin nhắn (Local-First + Tiered TTL Server)**:
   - **Client**: **SQLite (`WAL` + `FTS5` external content hỗ trợ tiếng Việt `đ/Đ ↔ d`)** do lõi Rust sở hữu độc quyền trong private sandbox (cấm iOS NSE mở ghi chung WAL) là *Single Source of Truth*.
   - **Server**: Tách bảng trạng thái bền vững (`conversations` gồm `head_seq_id`/`min_retained_seq_id`/`timeline_epoch`, `conversation_members` gồm `last_read_seq_id`, và `message_tombstones` 90–180 ngày) khỏi bảng tin nhắn phân vùng theo ngày (**TTL mặc định 14 ngày**, chỉnh động 7–30 ngày, `DROP PARTITION < 50 ms`). Hỗ trợ chuẩn `SYNC_GAP_EXPIRED` và `TIMELINE_EPOCH_RESET`.
3. **A3 — Phạm vi Voice & Video Call (Hybrid P2P + SFU + Screen Share)**:
   - **Gọi 1-1**: **WebRTC P2P trực tiếp** qua STUN (~80–85% media 0 qua server; fallback `coturn` UDP/TCP 3478 & TURN-TLS 443 qua L4 SNI multiplexing trên 1 IPv4).
   - **Gọi nhóm vừa (3–16 người) + Chia sẻ màn hình (Screen Share)**: SFU không giải mã (`mediasoup-rs`), Opus (DTX + In-band FEC/RED), VP9/AV1 SVC + Viewport-aware Subscription + Audio-first Fallback, hỗ trợ Wayland PipeWire, macOS TCC, Windows WGC DPI v2, Android 14+ `mediaProjection`.
4. **A4 — Kiến trúc Client Đa nền tảng (Shared Rust Core + Flutter)**:
   - **Lõi dùng chung (`core-sdk` Rust)** gắn với **Flutter** qua **`flutter_rust_bridge` v2** (Control Plane) + **`flutter-webrtc`** (Native Media Plane), không dùng Electron.

### 4 Quyết định chiến lược được Người dùng chốt tại Gate 1 (`G1-D1`..`G1-D4`):
1. **`G1-D1` (Phê duyệt Gate 1)**: Phê duyệt lộ trình 4 giai đoạn (`GĐ1a` → `GĐ1b` → `GĐ2` → `GĐ3` → `GĐ4`) và Product Backlog (9 Epics, 45 Stories, 258 SP), chuyển sang Chặng 2.
2. **`G1-D2` (TTL Mặc định & Lưu trữ Media S3/R2 — Chốt `OQ-02`, `OQ-03`)**:
   - TTL mặc định trên Server = **14 ngày** (cấu hình động 7–30 ngày qua `SIGHUP`/CLI).
   - Tách lưu Ảnh/Tệp đính kèm (≤ 25 MB/tệp, quota ≤ 100 MB/ngày/user) lên **Object Storage tương thích S3 (Cloudflare R2 / MinIO ngoài) qua Presigned URL ngay từ `GĐ1b`** để giải phóng hoàn toàn ổ đĩa SSD và I/O cho VPS 2 GB RAM.
3. **`G1-D3` (Định danh, Đăng ký & Chống Quấy rối — Chốt `OQ-01`, `OQ-04`)**:
   - Đăng ký/Đăng nhập bằng **Username/Email + Mật khẩu**; kết bạn/vào phòng qua **Username hoặc Mã mời**, kèm `ALLOW_PUBLIC_SIGNUP=true|false`.
   - Đưa bảng & API **`user_blocks`** vào `GĐ1b` để an toàn khi bật `ALLOW_PUBLIC_SIGNUP=true`.
4. **`G1-D4` (Lộ trình SQLCipher/E2EE & Nghiệm thu 5 OS — Chốt `OQ-05`, `OQ-06`)**:
   - **GĐ1–GĐ3**: TLS 1.3 + DTLS-SRTP + OS Keychain; **GĐ4**: SQLCipher (`DbConnectionFactory` + `PRAGMA key`) + E2EE Signal/SFrame.
   - **CI Cross-Compile Check**: Đủ 5 OS ngay từ `GĐ1a`; nghiệm thu máy thật ưu tiên Windows + Ubuntu Desktop + Android ở GĐ1, mở rộng macOS + iOS CallKit từ GĐ2.

### 3 Quyết định thực thi được Người dùng chốt tại Gate 2 (`G2-D1`..`G2-D3`):
1. **`G2-D1` (Phê duyệt Gate 2 & 5 Đánh đổi Chiến lược)**: Chấp thuận Nginx `1.30.7+` SNI + Certbot hook, `SqliteReadOnlyPool` nội bộ + duy nhất 1 module C-FFI `unsafe` (`fts_vi.rs`), Media 3 bước S3/R2/MinIO Presigned URL + Bucket Rule `nosniff`, thu hồi phiên 0ms qua `moka` + `revoked_device_events`, và Native Swift/Kotlin Call Bridges ở GĐ2.
2. **`G2-D2` (Biên độ thực thi Chặng 3)**: Triển khai trọn vẹn **Giai đoạn 1 (`GĐ1a` + `GĐ1b`: `WP-00` → `WP-12`, 23 Stories / 103 SP)** qua Wave 0 → Wave 4 trước khi trình duyệt **Gate 3 - GĐ1**.
3. **`G2-D3` (Môi trường kiểm chứng Windows)**: Dùng Docker Compose local (`postgres:18.7` `PGDATA=/var/lib/postgresql/18/docker` + `MinIO` S3 local), dùng `protoc-bin-vendored` + sandbox fallback cho `chat-proto` và dựng `deploy/ci/Dockerfile.flutter-sdk` cho kiểm chứng Flutter/FRB.

## 3. Danh sách Swarm Workers & Model Ghim Đơn Pha (Chặng 3 — Phase 1)

| Tên Worker | Vai trò | Model ghim | Workspace | Trạng thái | Gói việc & Phạm vi sở hữu |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `dev-wp02` | `agile-developer` (Chuẩn) | `gemini-4-hydrogen-high` | `share` | `DONE (Wave 2A)` | Tiền-Wave-2.5 `routes/{auth,devices,users,invites,probes}`, `audit`, `admin_socket`, `admin-cli` (đã tái cấu trúc VSA ở Wave 2.5) |
| `dev-wp07` | `agile-developer` (Lõi) | `gemini-4-neon-high` | `share` | `DONE (Wave 2A)` | Tiền-Wave-2.5 `core-sdk/src/{transport,sync,media}` (đã tái cấu trúc mô-đun ≤ 400 dòng ở Wave 2.5) |
| `devops-release` | `agile-devops` | `gemini-4-hydrogen-high` | `share` | `DONE (Wave 2A)` | `docs/06-release-deployment/{release-plan,deployment-checklist,rollback-plan}.md`, `clippy.toml` |
| `devops-compose` | `agile-devops` | `gemini-4-hydrogen-high` | `share` | `DONE (Wave 2B)` | `deploy/docker-compose.yml`, `.env.example` (PG18.7 `:15432` + `pgsty/silo` `:9000` + Nginx) |
| `dev-wp06` | `agile-developer` (Lõi) | `gemini-4-neon-high` | `share` | `DONE (Wave 2B)` | Tiền-Wave-2.5 `routes/{conversations,blocks,media}`, `sync-engine/{tombstone,group_fanout}` (đã tái cấu trúc VSA ở Wave 2.5) |
| `tech-lead` & `architect` | `agile-tech-lead` / `agile-architect` | `gemini-4-neon-high` / `xhigh` | `share` | `DONE (Wave 2.5-A)` | Cập nhật `coding-standards.md`, `system-architecture.md`, `sprint-backlog.md`, `clippy.toml`, `check-dependency-policy.{ps1,sh}`, `ci.yml` (`8b237a4`) |
| `ref-common-sync`, `ref-gateway-domains`, `ref-gateway-ws`, `ref-core-sdk` | `agile-developer` (Lõi) | `gemini-4-neon-high` | `share` | `DONE (Wave 2.5-B)` | Refactor toàn bộ Rust Workspace sang VSA `mod.rs`/`types`/`domain`/`repo`/`handlers`, tách test riêng, `≤ 400` dòng prod, `152` tests PASS |
| `ref-flutter-fsd` | `agile-developer` (Chuẩn) | `gemini-4-hydrogen-high` | `share` | `DONE (Wave 2.5-B)` | Refactor `client/lib/**` sang Flutter FSD 6 tầng (`app → pages → widgets → features → entities → shared`), `23` tests PASS trong Docker |
| `critic-w25` | `agile-critic` | `gemini-4-carbon-high` | `inherit` | `DONE (Wave 2.5-C)` | Kiểm toán độc lập toàn cục tại `docs/05-quality-assurance/critique-reviews/wave-2.5-refactor-critique.md` — Phán quyết **`[APPROVED FOR GATE]`** |
| `dev-wp09` | `agile-developer` (Lõi) | `gemini-4-neon-high` | `share` | `DONE (Wave 3)` | Đấu nối `chat-gateway` (`app/`, `state/`, `ws_dispatch/`, `modules/mod.rs`, `main.rs`), `sync-engine/lib.rs`, S3 SigV4 PUT headers & 5 bộ live PG18/MinIO integration tests (`7/7` PASS) |
| `dev-wp10` | `agile-developer` (Lõi) | `gemini-4-neon-high` | `share` | `DONE (Wave 3)` | Đấu nối `core-sdk/src/api/**` FRB v2 facade (`0` drift), `sdk_bridge_provider.dart` + mappers/events, `sdk_bridge_test.dart` (`6` tests), `ci-cross-compile-5os` Windows/Linux PASS |
| `qa-wp11` | `agile-qa` | `gemini-4-carbon-medium` | `inherit` | `IN_PROGRESS (Wave 4)` | Xuất bản 5 tài liệu QA chuẩn `docs/05-quality-assurance/` & chạy kiểm định tích hợp/E2E/Security/Concurrency/Load VPS 2 GB toàn GĐ1 (`WP-11`) |
| `critic-wp12` | `agile-critic` | `gemini-4-carbon-high` | `inherit` | `PENDING (Wave 4)` | Phản biện độc lập & kiểm toán Gate 3 GĐ1 tại `docs/05-quality-assurance/critique-reviews/gate-3-phase-1-critique.md` (`WP-12`) |

## 4. Nhật ký Dự Án

- **2026-11-21 (Chặng 1 → Gate 1)**: Hoàn thành 8 tài liệu Discovery & Product Backlog (9 Epics, 45 Stories, 258 SP); Người dùng phê duyệt Gate 1 (`G1-D1`..`G1-D4`).
- **2026-11-21 (Chặng 2)**: Hoàn thành 13 tài liệu & cấu hình Tech Stack, ADRs, C4, DB, API, Sprint Plan; `critic` chấm `[APPROVED FOR GATE]` Vòng 2 (10/10 phát hiện đã đóng).
- **2026-11-22 (Gate 2 → Mở khóa Chặng 3)**: Người dùng phê duyệt Gate 2 & khóa `G2-D1`..`G2-D3`. Đã dọn `tech-lead`, `architect`, `scrum-master`, giữ `critic` cho `WP-12`, khởi tạo Git `main` (`7b6689c`) và bật Docker Desktop `28.3.2`.
- **2026-11-22 (Wave 0 — `WP-00` DONE)**: Commit `337fc30` lên `main`; Rust + Policy + Docker Flutter SDK PASS 100%.
- **2026-11-22 (Wave 1a — `WP-01`, `WP-04`, `WP-05` DONE)**: Commit `b6733a8` lên `main` (`18 + 15` Rust tests PASS, `SQLITE_BUSY=0`, Docker/Nginx PASS).
- **2026-11-22 (Wave 1b phần 1 — `WP-03`, `WP-08` DONE)**: Commit `893bf22` lên `main`; kiểm chứng `WP-03` (`26/26` WS & CircuitBreaker tests PASS) và `WP-08` (`dart format` 28 files, `flutter analyze` 0 lỗi, `19/19` Widget & Provider tests PASS).
- **2026-11-22 (Wave 2A — `WP-02`, `WP-07`, `devops-release` DONE)**: Đã gộp `WP-02` (`50+3` tests PASS), `WP-07` (`39/39` tests PASS), `clippy.toml` và bộ tài liệu `docs/06-release-deployment/{release-plan,deployment-checklist,rollback-plan}.md`; kiểm chứng toàn workspace `cargo fmt` + `cargo clippy --all-targets --all-features -- -D warnings` (0 warnings) + `128` Rust unit tests + `check-dependency-policy.ps1` đều PASS.
- **2026-11-22 (Wave 2B — `devops-compose`, `WP-06` DONE)**: Đã gộp `deploy/docker-compose.yml` + `.env.example` (`postgres:18.7-alpine` `:15432`, `pgsty/silo` `:9000-9001`, `nginx:1.30.7-alpine` `:8443/:9443`) và 5 tệp `WP-06`; kiểm chứng toàn workspace đạt `cargo fmt` (`0`), `cargo clippy --all-targets --all-features -- -D warnings` (`0`), `146` Rust unit tests PASS (`chat-admin-cli` 3, `chat-common` 16, `chat-gateway` 61, `chat-proto` 2, `chat-sync-engine` 25, `core-sdk` 39) và `check-dependency-policy.ps1` (`0` vi phạm).
- **2026-11-22 (Wave 2.5 — Rà soát Thiết kế, Khóa Linter Kiến Trúc & Refactor VSA/FSD `<= 400` dòng DONE)**:
  - Đợt 2.5-A (`8b237a4`): `tech-lead` & `architect` cập nhật `coding-standards.md`, `system-architecture.md`, `sprint-backlog.md`, `clippy.toml` (`cognitive_complexity <= 15`, `too_many_lines <= 60`), `.github/workflows/ci.yml` và nâng cấp `scripts/check-dependency-policy.{ps1,sh}` khóa cứng `<= 400` dòng prod, cấm inline `mod tests {`, cấm junk-drawer, khóa ranh giới VSA Backend & Flutter FSD 6 tầng.
  - Đợt 2.5-B & C: 5 workers refactor song song và gộp sạch lên `main`; bật `cognitive_complexity = "warn"` & `too_many_lines = "warn"` trong `Cargo.toml`. Toàn bộ **214** tệp prod (176 Rust + 38 Dart) đều `<= 400` dòng (max **391** dòng tại `server/gateway/src/ws/session/dispatch.rs`), giữ nguyên `core-sdk/src/storage/fts_vi.rs` (`370` dòng, `fts_vi_tests.rs` tách riêng).
  - Kiểm chứng toàn cục sau sửa cuối: `cargo fmt` PASS, `cargo clippy --workspace --all-targets --all-features -- -D warnings` (`0` warnings), `cargo test --workspace --lib --bins` (**`152` passed, `0` failed**: `chat-admin-cli` 3, `chat-common` 16, `chat-gateway` 62, `chat-proto` 2, `chat-sync-engine` 25, `core-sdk` 44), `cargo test --workspace --doc` PASS, Docker `chat-flutter-sdk:local` (`dart format` 44 files `0` changed, `flutter analyze --fatal-infos --fatal-warnings` `0` issues, `flutter test` **`23/23` passed**), `scripts/check-dependency-policy.ps1` (`0` violations).
  - `critic-w25` hoàn tất kiểm toán độc lập tại `docs/05-quality-assurance/critique-reviews/wave-2.5-refactor-critique.md` với phán quyết **`[APPROVED FOR GATE]`** (`0` Blocker, `0` High Risk). Đã đóng toàn bộ Swarm workers và sẵn sàng sang **Wave 3 (`WP-09` + `WP-10`)**.
- **2026-11-22 (Wave 3 — `WP-09` + `WP-10` DONE)**:
  - Merge nhánh `swarm-dev-wp09` (`926d873`) & `swarm-dev-wp10` (`e75b87e`) vào `main` (`fd6e821`); hoàn tất tinh chỉnh hậu gộp (`core-sdk/src/api/{event_bridge,ws_connector}.rs`, `server/common/src/storage/s3.rs` SigV4 `content-length` + `UNSIGNED-PAYLOAD`, miễn trừ `frb_generated*.rs` trong `coding-standards.md` & `scripts/check-dependency-policy.{ps1,sh}`), dọn `client/android/app/.gradle/` + 4 worktrees cũ.
  - Kiểm chứng toàn diện sau sửa cuối: `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` (`0` warnings); `SQLX_OFFLINE=true cargo check --workspace --all-targets` PASS; `scripts/ci-cross-compile-5os.{ps1,sh}` PASS cho `x86_64-pc-windows-msvc` & `x86_64-unknown-linux-gnu`; `cargo test --workspace --lib --bins` (**`172` passed, `0` failed**: `chat-admin-cli` 3, `chat-common` 16, `chat-gateway` 72, `chat-proto` 2, `chat-sync-engine` 25, `core-sdk` 54); `cargo test --workspace --doc` PASS; `TEST_REQUIRE_LIVE_DB=1 cargo test --workspace --tests` với PG 18.7 (`:15432`) + MinIO (`:9000`) (**`7/7` passed, `0` failed**: `auth_test` 1, `conversations_test` 2, `media_test` 2, `ops_test` 1, `sync_test` 1); Docker `chat-flutter-sdk:local` (`dart format` 65 files `0` changed, `flutter analyze --fatal-infos --fatal-warnings` `0` issues, `flutter test` **`29/29` passed**, `flutter_rust_bridge_codegen generate` `0` drift); `scripts/check-dependency-policy.{ps1,sh}` (`0` violations). Mở khóa **Wave 4 (`WP-11` → `WP-12`)**.
