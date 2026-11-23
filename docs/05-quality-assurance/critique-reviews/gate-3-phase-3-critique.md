# Báo Cáo Phản Biện Độc Lập Gate 3 — Giai Đoạn 3 (Group Calls SFU, Screen Sharing & Adaptive Desktop/Mobile UI)

- **Mã công việc**: `WP-31` — Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 3 (`Devil's Advocate & Red-Team Audit`)
- **Người thực hiện**: `agile-critic` (`critic-wp31`)
- **Ngày kiểm toán**: `2026-11-24`
- **Nhánh & Commit kiểm chứng độc lập**: `main @ 16508b9` (`16508b947178439b43ebb9a1ec0433910ea16a9a`)
- **Đối chiếu các mốc khóa hợp đồng**:
  - Baseline Gate 3 Giai đoạn 2: `856111e`
  - Khóa kiến trúc & hợp đồng Giai đoạn 3 (`WP-22`): `4b8967e`
  - Wave 3.5 Clean Code Refactoring (`<= 400` dòng): `2cd04a3` / `54de2ab`
  - Khắc phục AppSec Vòng 1 & Vòng 2 (`WP-30` / `WP-28`): `4d1da31` → `1b5c64b` → `16508b9`
- **Tài liệu chuẩn đối chiếu**:
  - [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (`WP-22` → `WP-31`) & [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md)
  - [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-009`)
  - [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md), [security-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/security-design.md), [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md), [screen-specs.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/screen-specs.md)
  - [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`[SECURITY PASS]`) & [phase-3-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/phase-3-qa-report.md) (`[PASS - ĐẠT DoD]`)

---

## Phán Quyết Chính Thức Gate 3 (Giai Đoạn 3)

> 🔴 **PHÁN QUYẾT: `[CHANGES REQUESTED]`**
>
> Giai đoạn 3 đạt kỷ luật rất cao về **ràng buộc kiến trúc cứng, bảo mật AppSec (`SEC-G3-H01..H02`, `M01`, `L01..L02`, `SEC-G2-M01..M02`, `L03`), Clean Code `<= 400` dòng trên toàn bộ `833` tệp git-tracked, `#![forbid(unsafe_code)]` + `0` OpenSSL trên `server/sfu-node`, 5-OS Native Screen Share bridges, Adaptive UI `UI-D1`, và Load Test VPS 4 GB (`Peak RSS <= 1.127 MiB`, `SFU JOIN P95 <= 289,26 ms`, `0%` PII)**.
>
> Tuy nhiên, kiểm toán chéo mã nguồn thực tế xuyên 4 tầng (`client` ↔ `core-sdk` ↔ `server/gateway` ↔ `server/sfu-node`) phát hiện **`03` lỗi `Blocker` (`BLK-G3-P3-01` .. `BLK-G3-P3-03`) và `01` lỗi `High Risk` (`HRK-G3-P3-01`)** do lệch hợp đồng JSON/UUID và thiếu liên kết sự kiện giữa tầng Client/SDK (vốn kiểm thử qua mock server/gateway giả lập) với `chat-sfu-node` + PostgreSQL thật. Toàn bộ `04` điểm nghẽn này **đều khắc phục gọn trong nội bộ code hiện hữu mà KHÔNG cần sửa `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml` hay `client/pubspec.yaml`**. Yêu cầu điều phối subagent khắc phục triệt để và tái xác minh trước khi đệ trình Người dùng duyệt Gate 3.

---

## 1. Tóm Tắt Điều Hành & Bảng Phân Loại Mức Độ Nghiêm Trọng

| Mã phát hiện | Mức độ | Tầng ảnh hưởng | Tóm tắt vấn đề cốt lõi | Trạng thái |
| :--- | :---: | :--- | :--- | :---: |
| **`BLK-G3-P3-01`** | 🔴 **Blocker** | `gateway` ↔ `sfu-node` ↔ `core-sdk` ↔ `client` | Lệch hợp đồng `JOIN` (`json_params.call_join_token`) & bắn đúp `JOIN` khi nhận `RECONNECT_MEDIA` làm gãy `100%` phiên khôi phục SFU (`US-025` AC#4) và `sfu_join` qua FRB SDK trên `chat-sfu-node` thật | **MỞ — Cần sửa trước Gate 3** |
| **`BLK-G3-P3-02`** | 🔴 **Blocker** | `client` ↔ `core-sdk` ↔ `sfu-node` | (a) Không gọi `CONSUME` để lấy `Uuid` thật mà ghép chuỗi giả `"vc-*"`/`"video-*"`, khiến `100%` lệnh Viewport `250 ms`, Pin `SET_LAYERS`, Minimize `PAUSE/RESUME_CONSUMER` bị `sfu-node` bác bỏ (`US-027` AC#2); (b) `ScreenShareController` không gửi `PRODUCE(source_kind="screen_share")` lên SFU và chiều nhận bỏ qua `source_kind` (`US-028`/`US-029`) | **MỞ — Cần sửa trước Gate 3** |
| **`BLK-G3-P3-03`** | 🔴 **Blocker** | `client` ↔ `gateway` | (a) `CallPage._openInviteSheet` truyền nhầm `conversationId` làm `userId` khiến PG18 từ chối `100%` nâng cấp P2P → SFU từ UI; (b) Mời thêm người trong `GroupCallPage` gọi nhầm `upgradeFromP2p` rồi `_rollbackUpgrade` đánh sập phòng nhóm đang gọi; (c) Rò rỉ phiên P2P cũ trong `CallRegistry` & `CallController` sau khi nâng cấp SFU (`US-026`) | **MỞ — Cần sửa trước Gate 3** |
| **`HRK-G3-P3-01`** | 🟠 **High Risk** | `server/gateway` ↔ `sfu-node` | `GatewayWsDispatcher::on_disconnected` không thu hồi phiên SFU/P2P khi WebSocket đứt đột ngột (không gửi `LEAVE`), làm rò rỉ vĩnh viễn slot `participants` (`<= 16`) và `UdpSocket` trong phòng còn `>= 2` người | **MỞ — Cần sửa trước Gate 3** |
| **`MED-G3-P3-01`** | 🟡 **Medium** | `sfu-node` / `gateway` | `PRODUCER_CLOSED` thiếu trường `kind` + `source_kind` để tra cứu nhanh consumer/stage phía client; bộ đếm gauge `sfu_active_rooms` có độ lệch nhỏ dưới churn cao (`OBS-P3-001`) | Khuyến nghị gộp sửa cùng đợt |
| **`LOW-G3-P3-01`** | 🟢 **Low** | Toàn hệ thống / Vận hành | Các đánh đổi kiến trúc tầng Media & hạng mục `SEC-G2-L01..L03` chuyển tiếp sang Giai đoạn 4 theo `G3-P2-D1` / `ADR-009` | Minh bạch hóa trình Gate 3 |

---

## 2. Ma Trận Xác Minh Độc Lập Các Ràng Buộc Cứng & Clean Code (`main @ 16508b9`)

`agile-critic` đã trực tiếp chạy các lệnh kiểm chứng độc lập trên cây mã nguồn thực tế (không dựa vào con số tự khai của báo cáo QA/AppSec):

| Hạng mục Ràng buộc Cứng | Lệnh / Phương pháp kiểm chứng độc lập | Kết quả thực đo | Đánh giá |
| :--- | :--- | :--- | :---: |
| **1. Khóa Hợp đồng sau `4b8967e`** | `git diff --name-only 4b8967e..HEAD -- proto/v1 server/migrations client/pubspec.yaml client/pubspec.lock Cargo.toml Cargo.lock` | **`0` tệp thay đổi** | **PASS** |
| **2. Bảo toàn Dependency & `0` OpenSSL (`856111e..4b8967e`)** | `git diff 856111e..4b8967e -- Cargo.toml Cargo.lock proto/v1 server/migrations client/pubspec.yaml client/pubspec.lock` + `scripts/check-dependency-policy.{ps1,sh}` | Chỉ thêm duy nhất crate nội bộ `server/sfu-node` (`chat-sfu-node`); **`0` crate/package ngoài mới**, **`0` `openssl`/`openssl-sys`/`native-tls`** | **PASS** |
| **3. Trần `<= 400` dòng toàn kho (`833` tệp git-tracked)** | Quét Python độc lập toàn bộ `git ls-files` + `[Arch 1/5]` của `check-dependency-policy` | **`0` tệp code production, test, integration test hay load-script `> 400` dòng** (chỉ trừ generated code FRB/Protobuf và 2 script policy `473`/`505` dòng được miễn trừ hợp lệ; tệp lớn nhất: `core-sdk/src/api/sfu_bridge.rs` = `400` dòng, `core-sdk/src/sfu/session.rs` = `398` dòng) | **PASS** |
| **4. Chống "Junk-Drawer" & Inline Rust Tests** | Quét toàn bộ `833` tệp tìm tên `utils`/`util`/`helpers`/`helper` và `mod tests {` trong `**/src/**/*.rs` | **`0` tệp vi phạm tên**, **`0` inline `#[cfg(test)] mod tests`** trong production Rust | **PASS** |
| **5. Kiến trúc VSA (`server/`) & FSD 6 tầng (`client/lib/`)** | Chạy cả `scripts/check-dependency-policy.ps1` (Windows) & `bash scripts/check-dependency-policy.sh` (Linux container) | **`PASSED (0 violations)`** trên cả 5 cổng kiến trúc `[Arch 1/5]` → `[Arch 5/5]` | **PASS** |
| **6. Rust Format & Clippy nghiêm ngặt** | `cargo fmt --all -- --check` & `SQLX_OFFLINE=true cargo clippy --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **`0` lỗi định dạng**, **`0` cảnh báo Clippy** (`cognitive_complexity <= 15`, `<= 60` LOC/hàm) | **PASS** |
| **7. Kiểm thử Rust Workspace & Live PG18 Phase 3** | `cargo test --workspace --lib --bins` + `cargo test -p chat-sfu-node --tests` + `TEST_REQUIRE_LIVE_DB=1 cargo test -p chat-gateway --test phase3_*` | **`346/346` unit/bin + `11/11` `chat-sfu-node` integration + `11/11` Live PG18 Phase 3 (`phase3_sfu_and_upgrade_test`, `phase3_security_body_and_reports_test`, `phase3_appsec_abuse_test`, `phase3_appsec_sfu_hardening_test`) = `368/368` PASS (`0` failed)** | **PASS** |
| **8. Kiểm chứng Flutter Analyzer, Format, FRB Drift & Tests** | `dart format --line-length=100 --set-exit-if-changed lib test`, `flutter analyze --fatal-infos --fatal-warnings`, `flutter_rust_bridge_codegen generate && git diff --exit-code`, `flutter test` | `179` tệp chuẩn format (`0` đổi), `flutter analyze`: **`No issues found!`**, `FRB_DRIFT = 0` (`0` diff trên `core-sdk/src/frb_generated.rs` & `client/lib/src/rust/`), toàn bộ Flutter tests **PASS** | **PASS** |
| **9. Kỷ luật `100% LF` (`CR = 0`)** | Quét byte `\r` trên toàn bộ `833` tệp git-tracked | **`CR = 0`** trên mọi tệp nguồn/doc/shell (ngoại lệ duy nhất đúng quy ước Windows PowerShell: `scripts/check-dependency-policy.ps1`) | **PASS** |

---

## 3. Đối Chiếu Thực Chất Thiết Kế, Bảo Mật AppSec & Hiệu Năng VPS 4 GB

### 3.1. Các Hạng Mục Đạt Chất Lượng Cao (Đã Xác Minh Trực Tiếp Trong Mã Nguồn)
1. **`server/sfu-node` (`#![forbid(unsafe_code)]`, Pure-Rust Zero-Decryption SRTP)**:
   - [lib.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/lib.rs#L1-L26) khóa cứng `#![forbid(unsafe_code)]`; [rtp_parser.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/router/rtp_parser.rs#L53-L141) phân tích header RTP `12` byte + CSRC + RFC 8285 one-byte/two-byte extensions bằng checked arithmetic (`0` `unwrap`/`expect`/indexing), chuyển tiếp nguyên vẹn payload SRTP đầu-cuối mà không giải mã.
2. **Đóng kín toàn bộ lỗ hổng AppSec Giai đoạn 2 chuyển tiếp & Vòng 1–2 Giai đoạn 3**:
   - **`SEC-G2-M01` & `SEC-G2-M02`**: [router.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/app/router.rs#L51-L65) và [nginx.conf](file:///D:/Project/Idea/chat_videocall/deploy/nginx/nginx.conf#L131-L157) tách biệt trần `64 KiB` cho REST JSON mặc định và `26 MiB` riêng cho `PUT /api/v1/media/{media_id}/part`; [reports/repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/reports/repo.rs#L22-L108) khóa chặt quyền thành viên hội thoại và kiểm tra chéo `message.conversation_id == target_conversation_id`.
   - **`SEC-G3-H01` (Anti-Room-Squatting & Post-Reap Token Replay)**: [sfu_token.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/calls/sfu_token.rs#L36-L155) ký claim `conversation_id` vào EdDSA `call_join_token` (`typ = "call_join+jwt"`); [handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/calls/handlers.rs#L112-L129) tiền tố hóa `room_id = sfu-{conversation_id}`; [registry.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/registry.rs#L52-L87) neo `revoked_room_peers` với TTL `330s` xuyên qua cả vòng đời thu gom phòng rỗng (`60s`), triệt tiêu hoàn toàn replay token cũ của thành viên đã bị kick.
   - **`SEC-G3-H02`, `SEC-G3-M01`, `SEC-G3-L01..L02`**: [peer_addr.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/peer_addr.rs#L14-L55) chặn dải loopback/RFC1918/link-local/multicast khi ở chế độ non-loopback; áp hạn ngạch cứng `<= 4` transports, `<= 4` producers, `<= 64` consumers mỗi peer; [sfu_wiring.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/sfu_wiring.rs#L65-L89) lắng nghe `BrokerTopic::SessionRevocations` cắt tức thì phiên UDP SFU khi logout/revoke thiết bị; [udp_forwarding.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/router/udp_forwarding.rs#L186-L194) đối chiếu `src == expected` chống UDP source spoofing; [sfu_types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_types.rs#L18-L21) chặn cứng `json_params <= 16 KiB`.
3. **5-OS Native Screen Share Bridges & `SEC-G2-L03` GPU Texture Pool**:
   - Cả 5 nền tảng ([gpu_texture_pool.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/gpu_texture_pool.cpp), [MacOsGpuTexturePool.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/MacOsGpuTexturePool.swift), [linux_gpu_texture_pool.cc](file:///D:/Project/Idea/chat_videocall/client/linux/linux_gpu_texture_pool.cc), [AndroidScreenShareChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/AndroidScreenShareChannel.kt), [IosScreenShareChannel.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/IosScreenShareChannel.swift)) đều kiểm tra chặt kích thước `1..=4096` và trần `<= 64` textures.
   - Đáp ứng đúng đặc tả OS đặc thù: macOS kiểm tra `CGPreflightScreenCaptureAccess()` ở cả 3 lối vào và loại trừ `selfPid`; Linux gọi bất đồng bộ GIO D-Bus `org.freedesktop.portal.ScreenCast`, đóng phiên sạch khi người dùng bấm Cancel (`response == 1`), không bundle cứng `libpipewire`; Windows WGC khai báo `PerMonitorV2` + `dpiScalePercent` + bắt sự kiện đóng cửa sổ; Android 14+ xin lại `MediaProjection` mỗi lần và gọi `ServiceCompat.startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` trước khi ghi hình; iOS ReplayKit khóa `isMicrophoneEnabled = false` và `0` truy cập SQLite WAL để giữ trần RAM `< 50 MB`.
4. **Adaptive UI `UI-D1` & Load Test VPS 4 GB (`2 vCPU / 4 GB RAM`)**:
   - [adaptive_workspace_shell.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/chat/adaptive_workspace_shell.dart#L20-L155) triển khai chuẩn 1/2/3 cột (`< 720 px`, `720..1099 px`, `>= 1100 px`), phím tắt `Ctrl/Cmd+K`, ngăn xếp `Escape` LIFO, hover toolbar & menu chuột phải, `.adaptive` controls, và **`0` `BackdropFilter`** trên đường nóng.
   - Kết quả Load Test VPS 4 GB (`3` phòng × `12` peers = `36` luồng SFU đồng thời + `1.000` WS + tải hỗn hợp): Tổng Peak RSS toàn stack đạt **`1.104,13 – 1.126,95 MiB` (`<= 3.000 MB`, dư `> 1.870 MiB` cho OS)**, `sfu_join_p95 = 144,68 – 289,26 ms` (`<= 2.000 ms`), `ws_connect_p95 = 18,42 ms`, `0` OOM/panic, `0%` PII rò rỉ trên logs/metrics.

---

## 4. Chi Tiết Các Phát Hiện Phản Biện Cần Khắc Phục Trước Gate 3

### 🔴 `BLK-G3-P3-01` — `[Blocker]` Lệch hợp đồng Wire `JOIN` / `RECONNECT_MEDIA` (`US-025` AC#4) làm gãy `100%` phiên kết nối lại SFU và `sfu_join` qua Rust SDK

- **Vị trí mã nguồn**:
  - [signaling.proto](file:///D:/Project/Idea/chat_videocall/proto/v1/signaling.proto#L546-L551) (`SfuControlRequest`)
  - [sfu_types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_types.rs#L151-L170) & [sfu_relay.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_relay.rs#L82-L95)
  - [control.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/control.rs#L22-L26) & [registry.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/registry.rs#L184-L190)
  - [session_control.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sfu/session_control.rs#L36-L41), [session_events.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sfu/session_events.rs#L324-L328), [sfu_event_handlers.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_event_handlers.rs#L198-L220)
  - [group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L269-L289)
- **Phân tích lỗi**:
  1. `SfuControlRequest` đặt `call_join_token` ở trường Protobuf số 3 và tham số phương thức ở `json_params` (trường số 4). Tại `server/gateway`, `validate_join_request` xác thực chữ ký EdDSA trên `raw.call_join_token`, nhưng sau đó **bỏ qua trường này** và chuyển nguyên `raw.json_params` xuống `SfuRoomRegistry::join_peer`, nơi `parse_json_required::<JoinRequestParams>(json_params, "JOIN")` **bắt buộc `json_params` phải có trường JSON `"call_join_token"`**.
  2. Khi mở phòng lần đầu từ Dart (`GroupCallRoomLifecycle.openRoomSession`), client tình cờ truyền cả hai nơi (`callJoinToken` lẫn `params: {'call_join_token': ...}`) nên vượt qua. Ngược lại:
     - Hàm FRB `sfu_join` trong `core-sdk` (`session_control.rs:39`) gửi `json_params = "{}"` → thất bại `100%` trên `chat-sfu-node` thật với `InvalidInput` (`missing field call_join_token`).
     - Khi máy chủ phát sự kiện `RECONNECT_MEDIA` (`US-025` AC#4): **Cả hai tầng** cùng lúc tự động bắn `JOIN` chồng chéo — `core-sdk` (`sfu_event_handlers.rs:212-218`) gửi `{"device_id": ..., "reconnect": true}` VÀ `GroupCallController._handleReconnectMedia` (`group_call_controller.dart:280-285`) gửi `{"reconnect": true}` — **cả hai đều thiếu `"call_join_token"` trong `json_params`**!
  3. **Nguyên nhân lọt lưới kiểm thử**: `phase3_sfu_and_upgrade_test.rs:92` chỉ kiểm tra client nhận được gói `ReconnectMedia` mà không chạy bước `JOIN` lại; còn `viewport_and_reconnect.rs:272` dùng mock WebSocket server không parse `JoinRequestParams` của `chat-sfu-node`.
- **Tác động (Impact)**:
  - Trên môi trường thực tế, mỗi khi node SFU khởi động lại hoặc chuyển đổi mạng cần `RECONNECT_MEDIA`, `100%` gói `JOIN` khôi phục bị `chat-sfu-node` từ chối kèm race condition gửi đúp `JOIN`; sự kiện `MEDIA_READY` không bao giờ xảy ra và sau `5` giây `onDeadlineExceeded` tự động ngắt toàn bộ cuộc gọi nhóm (`GroupCallPhase.ended`), vi phạm trực tiếp `US-025` AC#4.
- **Khuyến nghị khắc phục (Actionable Remedy — `0` sửa `.proto`)**:
  1. Tại `server/gateway/src/signaling/sfu_types.rs` (`validate_join_request`): nếu JSON object `raw.json_params` chưa chứa khóa `"call_join_token"` (hoặc rỗng `"{}"`), tự động chèn `"call_join_token": raw.call_join_token` đã xác thực vào `json_params` trước khi chuyển xuống `SfuMediaBackend::join` (vẫn kiểm tra trần `16 KiB`).
  2. Chuẩn hóa tại `core-sdk` (`session_control.rs`, `session_events.rs`, `sfu_event_handlers.rs`) và `client` (`group_call_controller.dart:280-285`): luôn truyền `"call_join_token"` trong `json_params` và **chỉ định duy nhất một tầng chịu trách nhiệm rejoin khi nhận `RECONNECT_MEDIA`** (tránh bắn đúp 2 lệnh `JOIN` cho cùng một sự kiện), đồng thời tái thiết lập transport/producer sau rejoin để phát `MEDIA_READY` trong `< 5s`.
  3. Bổ sung kiểm thử tích hợp trong `phase3_sfu_and_upgrade_test.rs` xác minh trọn chu trình `trigger_node_restart_reconnect` → `ReconnectMedia` → `JOIN` lại thành công trên `chat-sfu-node` thật.

---

### 🔴 `BLK-G3-P3-02` — `[Blocker]` Đứt gãy Control Plane Client ↔ `chat-sfu-node` cho Viewport Subscription (`US-027` AC#2), Pin/Pause Consumer và Chia Sẻ Màn Hình Nhóm (`US-028` / `US-029`)

- **Vị trí mã nguồn**:
  - [control.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/control.rs#L97-L115), [registry.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/registry.rs#L331-L337), [media_actions.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/media_actions.rs#L148-L162) & [media_actions.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/media_actions.rs#L327-L335)
  - [group_call_session_coordinator.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_session_coordinator.dart#L37-L116), [group_call_event_handler.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_event_handler.dart#L116-L125), [group_call_media_events.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_media_events.dart#L13-L61)
  - [sfu_viewport_state.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_viewport_state.rs#L273-L290), [sfu_event_handlers.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_event_handlers.rs#L20-L36) & [sfu_event_handlers.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_event_handlers.rs#L232-L246)
  - [screen_share_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/screen_share_controller.dart#L147-L232)
- **Phân tích lỗi**:
  1. **`consumer_id` giả lập phi-UUID bị `chat-sfu-node` bác bỏ `100%`**:
     - `chat-sfu-node` yêu cầu `consumer_id: Uuid` hợp lệ (được cấp từ `CONSUME`) trong `ConsumerTargetParams` (`PAUSE_CONSUMER`, `RESUME_CONSUMER`) và `SetLayersParams` (`SET_LAYERS`).
     - Tuy nhiên, cả `GroupCallSessionCoordinator` / `GroupCallEventHandler` (Dart) lẫn `SfuViewportState` / `sfu_event_handlers.rs` (`core-sdk`) đều không đọc mảng `active_producers` từ phản hồi `JOIN` và không gọi `CREATE_TRANSPORT` + `CONSUME` khi có producer mới; thay vào đó tự gán chuỗi giả `"vc-$uid"`, `"vc-$producerId"` hoặc `"video-$uid"`.
     - Khi kết nối tới `chat-sfu-node` thật, mọi lệnh cập nhật Viewport `250 ms` debounce (`sfu_update_viewport`), tự động tắt video khi thu nhỏ ứng dụng (`on_app_lifecycle_changed`), ghim tiêu điểm (`SET_LAYERS` layer `2`) và tạm dừng/mở lại video đều trả về `ERROR_CODE_INVALID_INPUT` (`invalid UUID`).
  2. **Chia sẻ màn hình chỉ chạy cục bộ, không báo hiệu lên SFU và bên nhận bỏ qua `source_kind`**:
     - `ScreenShareController.startCapture` / `stopSharing` chỉ khởi chạy/dừng native OS capture và cập nhật state cục bộ của chính máy người phát, hoàn toàn **không gửi lệnh `PRODUCE` (`kind: "video"`, `source_kind: "screen_share"`) hay đóng producer / cập nhật `callUpdateMediaState`** qua SFU/WebSocket.
     - Ở chiều nhận, dù `chat-sfu-node` đã phát sự kiện `NEW_PRODUCER` có trường `"source_kind": "screen_share"`, cả `GroupCallMediaEvents.onNewProducer` (Dart) lẫn `core-sdk` (`sfu_event_handlers.rs:25-34`, `session_events.rs:20-26`) chỉ kiểm tra `kind == "video"` mà bỏ qua `source_kind`, coi luồng chia sẻ màn hình như camera thường và không bao giờ kích hoạt `ScreenShareStage` cho người xem từ xa.
- **Tác động (Impact)**:
  - Làm mất tác dụng thực tế của cơ chế tiết kiệm băng thông Viewport-Aware Subscription (`US-027` AC#2 — yêu cầu bắt buộc bảo vệ băng thông & CPU client cho phòng `16` người) và khiến tính năng chia sẻ màn hình nhóm (`US-028` / `US-029`) chỉ hiển thị trên máy người phát mà không tới được các thành viên còn lại trong phòng.
- **Khuyến nghị khắc phục (Actionable Remedy)**:
  1. Khi hoàn tất `JOIN` (đọc `active_producers`) và khi nhận `NEW_PRODUCER` từ peer khác: khởi tạo `recv` transport (một lần cho phiên) và gọi `CONSUME(transport_id, producer_id)` để lấy `consumer_id` (`Uuid` thật) lưu vào `GroupParticipantTile` & `SfuViewportState`; chỉ phát `PAUSE_CONSUMER` / `RESUME_CONSUMER` / `SET_LAYERS` với các `Uuid` đã được cấp.
  2. Liên kết `ScreenShareController` với `GroupCallController` (và `CallController` khi 1-1): khi bắt đầu chia sẻ màn hình trên phòng SFU thì gọi `PRODUCE(transport_id, kind: "video", source_kind: "screen_share")` và đóng producer / đồng bộ trạng thái dừng khi người dùng bấm dừng hoặc OS phát sự kiện `stopped` (window closed / user stopped).
  3. Tại `GroupCallMediaEvents` và `core-sdk`, đọc trường `source_kind` (`"screen_share"` vs `"camera"`) trên `NEW_PRODUCER` & `PRODUCER_CLOSED` để bật/tắt `ScreenShareStage` và cờ `screenShareActive` chính xác cho toàn bộ thành viên trong phòng.

---

### 🔴 `BLK-G3-P3-03` — `[Blocker]` Chuỗi lỗi Nâng cấp 1-1 P2P → SFU Make-Before-Break (`US-026`) và Mời thêm người trong cuộc gọi

- **Vị trí mã nguồn**:
  - [call_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/call/call_page.dart#L155-L173)
  - [group_call_dialogs.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/call/group_call_dialogs.dart#L95-L120) & [router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/router.dart#L186-L199)
  - [group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L106-L170) & [group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L292-L299)
  - [sfu_upgrade_flow.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_upgrade_flow.rs#L94-L175)
- **Phân tích lỗi**:
  1. **Truyền nhầm `conversationId` thay cho `userId` tại `CallPage._openInviteSheet` (`call_page.dart:158-166`)**: Hàm dựng `InviteCandidateItem(userId: item.id, ...)` từ `conversationListProvider`, trong đó `item.id` là UUID của cuộc trò chuyện `DIRECT` (`conversation_id`), **không phải** `user_id` của người thứ 3. Khi gửi `CallInviteThirdParty`, `PgSfuInviteChecker::verify_third_party_invites` truy vấn bảng `users` / `blocklist` với `conversation_id` nên bác bỏ `100%` yêu cầu nâng cấp từ giao diện người dùng (`404 NotFound` / `403 Forbidden`).
  2. **Mời thêm người trong `GroupCallPage` làm sập phòng gọi nhóm đang hoạt động (`group_call_dialogs.dart:104-112`)**: `showGroupCallInviteSheet` gọi thẳng `upgradeFromP2p(p2pCallId: callState.callId, ...)` ngay cả khi người dùng đang ở trong cuộc gọi nhóm SFU trực tiếp (không có phiên 1-1 P2P nào mang mã `callState.callId`). Máy chủ từ chối `CallInviteThirdParty`, kích hoạt `_rollbackUpgrade` gán `GroupCallPhase.idle` — đánh sập ngay lập tức phòng gọi nhóm hiện tại! Đồng thời route `/group-call` trong `router.dart:195-198` bỏ trống `inviteCandidates` (`const []`).
  3. **Rò rỉ phiên 1-1 P2P cũ sau khi cutover sang SFU thành công**:
     - Trên `server/gateway` (`sfu_upgrade_flow.rs`), sau khi 2 đầu dây P2P nhận `CallUpgradeToSfu` và gia nhập phòng SFU thành công, phiên P2P cũ không bao giờ được giải phóng khỏi `CallRegistry`, khiến cả 2 người dùng bị khóa trạng thái `is_user_in_call == true` (`Busy`) cho các cuộc gọi 1-1 về sau cho tới khi ngắt WebSocket.
     - Trên `client` (`group_call_controller.dart` / `call_controller.dart`), sau khi `GroupCallController` đạt `MEDIA_READY` trên SFU, `CallController` không được gọi dọn dẹp phiên P2P cũ nên tiếp tục giữ trạng thái `CallUiPhase.active` và giữ tài nguyên native P2P textures.
- **Tác động (Impact)**:
  - Người dùng cuối không thể nâng cấp cuộc gọi 1-1 sang nhóm từ UI thực tế, bấm mời người trong phòng nhóm sẽ tự làm rớt cuộc gọi của chính mình, và bị kẹt trạng thái `Busy` sau nâng cấp.
- **Khuyến nghị khắc phục (Actionable Remedy)**:
  1. Tại `CallPage` (và `GroupCallPage`), lấy danh sách ứng viên mời từ `contactsProvider` (hoặc `peerUserId` thực sự của danh bạ/thành viên nhóm) thay vì `ConversationSummaryView.id`.
  2. Tại `GroupCallPage` / `showGroupCallInviteSheet`, không gọi `upgradeFromP2p` (và tuyệt đối không gọi `_rollbackUpgrade` xóa phòng) khi đã ở trong phiên SFU `active`.
  3. Bảo toàn đúng nguyên lý **Make-Before-Break**: giữ nguyên phiên P2P trong suốt pha mời & thương lượng SFU (để rollback `< 0ms` gián đoạn nếu người thứ 3 từ chối/timeout), nhưng **ngay sau khi cutover SFU thành công** (`MEDIA_READY` ở Client; cả 2 peer P2P đã `JOIN` SFU hoặc khi đóng phòng SFU ở Server), giải phóng sạch phiên P2P cũ trong `CallController` và `CallRegistry`.

---

### 🟠 `HRK-G3-P3-01` — `[High Risk]` Đứt kết nối WebSocket đột ngột làm rò rỉ slot thành viên SFU (`<= 16`) và `UdpSocket` forwarding

- **Vị trí mã nguồn**:
  - [ws_dispatch/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/mod.rs#L201-L219)
  - [lifecycle.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/lifecycle.rs#L60-L82)
  - [sfu_wiring.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/sfu_wiring.rs#L76-L86)
- **Phân tích lỗi**:
  - Khi thiết bị đăng xuất hoặc bị thu hồi phiên (`SessionRevoked`), `sfu_wiring.rs` gọi `evict_device_session` dọn sạch cả peer SFU lẫn UDP forwarding. Tuy nhiên, khi một thiết bị bị sập nguồn, mất mạng hoặc force-kill ứng dụng khiến kết nối WebSocket đóng đột ngột mà không kịp gửi `SfuControlRequest(method = "LEAVE")`, `GatewayWsDispatcher::on_disconnected` chỉ gỡ kết nối khỏi `ws_registry` và dọn typing/presence mà **không thông báo cho `state.call_signaling`**.
  - Trong một phòng họp nhóm còn từ `2` thành viên trở lên, bộ quét `reap_stale_rooms` (`<= 1` thành viên sau `60s`) không kích hoạt.
- **Tác động (Impact)**:
  - Các peer đã rớt mạng vẫn chiếm chỗ trong `room.participants` (có thể làm phòng chạm trần cứng `16` người và từ chối người thật với `409 ROOM_CAPACITY_REACHED`), các thành viên còn lại không nhận được `PEER_LEFT` (treo tile video đen), và `UdpForwardingPool` tiếp tục giữ `UdpSocket` cùng bảng định tuyến consumer cho peer đã chết.
- **Khuyến nghị khắc phục (Actionable Remedy)**:
  - Tại `GatewayWsDispatcher::on_disconnected` (hoặc thông qua một grace timer ngắn `5–10s` để không cắt nhầm các pha nháy mạng WS reconnect tức thời của cùng `(user_id, device_id)` nếu thiết bị đã kết nối lại), kiểm tra nếu `(user_id, device_id)` không còn kết nối WebSocket sống trong `ws_registry` thì gọi `state.call_signaling.evict_device_session(user_id, device_id)` để giải phóng slot phòng SFU, đóng `UdpSocket` trong `UdpForwardingPool`, phát `PEER_LEFT` cho phòng và giải phóng luôn phiên P2P mồ côi (nếu có).

---

### 🟡 `MED-G3-P3-01` — `[Medium / Tech Debt]` Hoàn thiện payload `PRODUCER_CLOSED` và đồng bộ tuyệt đối gauge `sfu_active_rooms` (`OBS-P3-001`)

- **Vị trí mã nguồn**:
  - [types.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/types.rs#L198-L208) (`producer_closed_event`)
  - [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md) (`OBS-P3-001`)
- **Phân tích & Khuyến nghị khắc phục**:
  1. Bổ sung thêm `"kind"` (`"audio"` / `"video"`) và `"source_kind"` (`"camera"` / `"screen_share"` / `"microphone"`) vào sự kiện `PRODUCER_CLOSED` trong `server/sfu-node/src/room/types.rs` (tương xứng với `NEW_PRODUCER`) để client tắt đúng `ScreenShareStage` hoặc camera tile ngay cả khi sự kiện đến trễ/lệch thứ tự.
  2. Với `OBS-P3-001` (độ lệch nhỏ `<= 2` trên Prometheus gauge `sfu_active_rooms` sau churn cao): thay vì cộng/trừ rời rạc ở nhiều nhánh đóng phòng/reaper, cập nhật trực tiếp giá trị gauge từ `SfuRoomRegistry::active_room_count()` sau mỗi thao tác tạo/đóng/reap phòng để triệt tiêu hoàn toàn khả năng lệch số đo.

---

## 5. ⚖️ Các Đánh Đổi Chiến Lược & Giới Hạn Đã Biết (Trình Người Dùng Quyết Định Tại Gate 3)

Để đảm bảo tính minh bạch tuyệt đối (Zero Confirmation Bias) khi đệ trình Gate 3 sau khi hoàn tất sửa lỗi ở Mục 4, `agile-critic` ghi nhận rõ 3 nhóm giới hạn & đánh đổi kiến trúc hiện hữu:

1. **Kiến trúc `SfuRouterBackend` Pure-Rust Zero-Decryption sau trait `SfuMediaBackend` (`ADR-009` / `WP-22`)**:
   - Do chính sách **đóng băng cứng `Cargo.toml` / `Cargo.lock` và cấm OpenSSL (`0` crate ngoài mới)** xuyên suốt Giai đoạn 3, hệ thống hiện vận hành `SfuRouterBackend` (`chat-sfu-node` Pure-Rust `#![forbid(unsafe_code)]`, định tuyến gói RTP/SRTP zero-decryption qua `UdpForwardingPool`) ẩn hoàn toàn sau trait `SfuMediaBackend` thay vì nhúng binary C++ `mediasoup-worker` (vốn kéo theo chuỗi phụ thuộc C++/Meson/OpenSSL).
   - **Đánh đổi**: Đạt độ an toàn bộ nhớ tuyệt đối, biên dịch tĩnh nhẹ (`Peak RSS` toàn stack chỉ `~1,12 GiB` trên VPS 4 GB) và kiểm soát trọn vẹn BOLA/SSRF/quota bằng Rust; đổi lại chưa có tầng xử lý RTCP NACK/PLI/TWCC BWE chuyên sâu kiểu C++ `mediasoup-worker` hay WebRTC ICE/DTLS-SRTP media stack đầy đủ nếu sau này mở khóa dependency ở giai đoạn hậu-MVP. Nhờ cô lập qua trait `SfuMediaBackend`, việc cắm thêm adapter IPC C++ trong tương lai không làm thay đổi API hay kiến trúc Gateway.
2. **Nghiệm thu phần cứng vật lý Apple (`macOS` / `iOS`) & Runner `macos-latest`**:
   - Mã nguồn Swift/C++/Kotlin của 5-OS Screen Share (`ScreenCaptureKit` macOS, `ReplayKit` iOS, `WGC` Windows, `xdg-desktop-portal` Linux, `MediaProjection` Android 14+) đã hoàn thiện đầy đủ và vượt qua kiểm thử hợp đồng MethodChannel/EventChannel; workflow CI ([ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml#L57-L63)) đã cấu hình biên dịch chéo Rust `core-sdk` trên `macos-15` (`aarch64-apple-darwin`, `aarch64-apple-ios`).
   - Do môi trường kiểm thử cục bộ chạy trên Windows + Linux Docker (không có máy Mac vật lý và thiết bị iPhone thật), bước nghiệm thu E2E trực quan hộp thoại quyền TCC `ScreenCaptureKit`, Broadcast Upload Extension `< 50 MB` trên iPhone thật và soak test 24h trên Android OEM thực tế cần được nghiệm thu bổ sung trên runner `macos-latest` / thiết bị vật lý trước khi phát hành Production (Giai đoạn 4).
3. **Các hạng mục bảo mật mức Thấp chuyển tiếp sang Giai đoạn 4 theo `G3-P2-D1` & `ADR-009`**:
   - Phần đã đóng trong Giai đoạn 3: `SEC-G2-M01`, `SEC-G2-M02`, và phần GPU texture bounds `1..=4096` (`<= 64`) của `SEC-G2-L03`.
   - Phần giữ đúng lộ trình Giai đoạn 4 (Hardening, E2EE & Production Readiness): `SEC-G2-L01` (ràng buộc IP/ASN cho `turn_credentials` chống lạm dụng relay), `SEC-G2-L02` (chuyển CSPRNG sang `rand::rngs::OsRng` tại các điểm sinh khóa nhạy cảm khi mở khóa cấu hình GĐ4), và kiểm thử fuzzing parser SDP/RTP dài hạn của `SEC-G2-L03`.

---

## 6. Điều Kiện Nghiệm Thu Tái Kiểm Toán (Exit Criteria Cho Vòng Fix Ngắn)

Để `agile-critic` chuyển phán quyết từ 🔴 **`[CHANGES REQUESTED]`** sang 🟢 **`[APPROVED FOR GATE]`**, bản vá cần đáp ứng trọn vẹn:
1. Khắc phục triệt để **`BLK-G3-P3-01`**, **`BLK-G3-P3-02`**, **`BLK-G3-P3-03`** và **`HRK-G3-P3-01`** (khuyến nghị gộp luôn **`MED-G3-P3-01`**) với kiểm thử tích hợp thực chất đối chiếu trực tiếp trên `chat-sfu-node` + PostgreSQL 18 thật (không chỉ mock).
2. Giữ nguyên tuyệt đối các hàng rào cứng đã đạt: **`0` thay đổi** trên `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`, `client/pubspec.lock`; **`0` tệp `> 400` dòng**; **`0` cảnh báo `clippy` / `flutter analyze`**; **`FRB_DRIFT = 0`**; và **`CR = 0` (`100% LF`)**.
