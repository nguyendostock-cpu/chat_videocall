# Báo Cáo Phản Biện Độc Lập Gate 3 — Giai Đoạn 3 (Group Calls SFU, Screen Sharing & Adaptive Desktop/Mobile UI)

- **Mã công việc**: `WP-31` — Phản Biện Độc Lập & Rà Soát Gate 3 Giai Đoạn 3 (`Devil's Advocate & Red-Team Audit` — Vòng 1 → **Tái Thẩm Định Vòng 2**)
- **Người thực hiện**: `agile-critic` (`critic-wp31`)
- **Ngày hoàn tất Vòng 2**: `2026-11-24`
- **Nhánh & Commit kiểm chứng độc lập**:
  - Baseline Gate 3 Giai đoạn 2: `856111e` | Khóa kiến trúc & hợp đồng Giai đoạn 3 (`WP-22`): `4b8967e`
  - Phản biện Gate 3 Vòng 1 (`[CHANGES REQUESTED]`): `main @ 16508b9` / `5bd176f`
  - Hợp nhất 3 nhánh vá lỗi Vòng 2: Flutter `53fb080` → `0f500b6`, Core-SDK `7e1187a` → `a238b84`, Server `ecb8397` → `5922baf`
  - **Tái thẩm định độc lập Vòng 2 (`[APPROVED FOR GATE]`)**: **`main @ 0783791`** (`07837918beb46a4063ee82bcffaa788219305670`, mã nguồn hợp nhất tại `5922baf`)
- **Tài liệu chuẩn đối chiếu**:
  - [sprint-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/sprint-backlog.md) (`WP-22` → `WP-31`), [agile-state.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/agile-state.md), [architecture-decision-record.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/architecture-decision-record.md) (`ADR-009`)
  - [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md), [security-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/security-design.md), [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md), [screen-specs.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/screen-specs.md)
  - [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`[SECURITY PASS]`), [phase-3-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/phase-3-qa-report.md) (`[PASS - ĐẠT DoD]`), [bug-reports.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/bug-reports.md), [dod-verification.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/dod-verification.md)

---

## Phán Quyết Chính Thức Gate 3 (Giai Đoạn 3 — Vòng 2 `@ 0783791`)

> 🟢 **PHÁN QUYẾT: `[APPROVED FOR GATE]`**
>
> Sau khi Vòng 1 (`16508b9`) phát hiện `03` lỗi `Blocker` (`BLK-G3-P3-01..03`), `01` lỗi `High Risk` (`HRK-G3-P3-01`) cùng `MED-G3-P3-01` & `OBS-P3-001`, đội ngũ phát triển đã khắc phục triệt để trên 3 nhánh cô lập (`53fb080` → `5922baf`) và vượt qua tái kiểm định QA độc lập Vòng 2 (`0783791`).
>
> `agile-critic` đã trực tiếp đối soát lại mã nguồn thực tế trên `main @ 0783791` (`842` tệp git-tracked) và chạy độc lập các bộ kiểm chứng tĩnh, Clippy, Flutter Analyzer/Tests cùng kiểm thử tích hợp Live PostgreSQL 18 + `chat-sfu-node` thật:
> - **Đóng thực chất `6/6` hạng mục phản biện Vòng 1 (`0` `Blocker` / `High Risk` / `Medium` mở)** mà **không chạm bất kỳ tệp hợp đồng đóng băng nào** (`0` diff từ `4b8967e` trên `proto/v1/*.proto`, `server/migrations/*.sql`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`, `client/pubspec.lock`).
> - **Bảo toàn `100%` các hàng rào kiến trúc & hiệu năng**: `0` OpenSSL, `#![forbid(unsafe_code)]` trên `server/sfu-node`, `0/842` tệp code/test/script nghiệp vụ `> 400` dòng, `0` tên `utils`/`helpers`, `0` inline `mod tests`, `0` cảnh báo Clippy / `flutter analyze`, `FRB_DRIFT = 0`, `CR = 0` (`100% LF`), `514/514` bài kiểm thử tự động xanh và Load Test VPS 4 GB đạt `Peak RSS = 1.121,98 MiB <= 3.000 MB`, `sfu_join_p95 = 375,37–633,36 ms <= 2.000 ms`, `sfu_active_rooms = 8` chính xác tuyệt đối, `0%` lộ PII.
> - **Đủ điều kiện đệ trình Người dùng phê duyệt đóng Gate 3 (Giai đoạn 3)** kèm các đánh đổi chiến lược được minh bạch hóa tại **Mục 5**.

---

## 1. Bảng Tổng Hợp Trạng Thái Các Phát Hiện Phản Biện (Vòng 1 → Vòng 2)

| Mã phát hiện | Mức độ gốc | Tầng ảnh hưởng | Tóm tắt vấn đề Vòng 1 & Kết quả đối soát Vòng 2 (`5922baf` / `0783791`) | Trạng thái Vòng 2 |
| :--- | :---: | :--- | :--- | :---: |
| **`BLK-G3-P3-01`** | 🔴 **Blocker** | `gateway` ↔ `sfu-node` ↔ `core-sdk` ↔ `client` | Gateway tự chuẩn hóa chèn `"call_join_token"` vào `JOIN` `json_params` (`<= 16 KiB`); `core-sdk` luôn đính kèm token và là tầng duy nhất gửi `JOIN` + khôi phục `CONSUME`/`PRODUCE` khi `RECONNECT_MEDIA` (`GroupCallController` bỏ bắn đúp `JOIN`); Live PG18 test xác nhận chu trình restart → rejoin thật | ✅ **`VERIFIED / CLOSED`** |
| **`BLK-G3-P3-02`** | 🔴 **Blocker** | `client` ↔ `core-sdk` ↔ `sfu-node` | `SfuMediaTransportSession` & `sfu_media_sync.rs` đọc `active_producers`/`NEW_PRODUCER`, gọi `CREATE_TRANSPORT(recv)` + `CONSUME` lấy `consumer_id` UUID thật (xóa sạch chuỗi giả `"vc-*"`/`"video-*"`); `ScreenShareController` phát `PRODUCE(source_kind="screen_share")` và bên nhận bật/tắt `ScreenShareStage` theo `source_kind` | ✅ **`VERIFIED / CLOSED`** |
| **`BLK-G3-P3-03`** | 🔴 **Blocker** | `client` ↔ `gateway` | `callInviteCandidatesProvider` cấp `member.userId` thật (loại trừ `conversationId`); `showGroupCallInviteSheet` gọi `inviteToActiveGroupCall` không phá phòng đang `active`; giải phóng sạch phiên P2P cũ sau MBB cutover tại cả `CallController.releaseAfterSfuCutover` lẫn `CallRegistry::release_upgraded_call` | ✅ **`VERIFIED / CLOSED`** |
| **`HRK-G3-P3-01`** | 🟠 **High Risk** | `server/gateway` ↔ `sfu-node` | `GatewayWsDispatcher::on_disconnected` hẹn `schedule_call_disconnect_cleanup` (`grace = 3s`, tôn trọng reconnect & server drain) → `disconnect_device_session` dọn slot `<= 16`, đóng `UdpSocket` và phát `PRODUCER_CLOSED` + `PEER_LEFT` mà vẫn cho phép thiết bị rejoin | ✅ **`VERIFIED / CLOSED`** |
| **`MED-G3-P3-01` & `OBS-P3-001`** | 🟡 **Medium / Info** | `sfu-node` / `gateway` | `build_producer_closed_events` đính kèm đủ `"kind"` & `"source_kind"`; gauge `sfu_active_rooms` ghi trực tiếp từ `active_room_count()` bên trong `Mutex<SfuRoomRegistry>` (`0` sau reap, `8` dưới tải 5.000 WS) | ✅ **`VERIFIED / CLOSED`** |
| **`LOW-G3-P3-01`** | 🟢 **Low** | Toàn hệ thống / Vận hành | Các đánh đổi kiến trúc tầng Media (9 lệnh `SfuControlAction` đóng băng, `SfuRouterBackend` Pure-Rust), nghiệm thu thiết bị Apple thật & hạng mục `SEC-G2-L01..L03` chuyển tiếp GĐ4 theo `G3-P2-D1` / `ADR-009` | ℹ️ **Minh bạch hóa trình Gate 3 (§5)** |

---

## 2. Ma Trận Xác Minh Độc Lập Các Ràng Buộc Cứng & Clean Code (`main @ 0783791`)

`agile-critic` đã chạy trực tiếp bộ lệnh spot-check độc lập trên `main @ 0783791`:

| Hạng mục Ràng buộc Cứng | Lệnh / Phương pháp kiểm chứng độc lập của `agile-critic` | Kết quả thực đo Vòng 2 (`0783791`) | Đánh giá |
| :--- | :--- | :--- | :---: |
| **1. Khóa Hợp đồng sau `4b8967e`** | `git diff --name-only 4b8967e..HEAD -- proto/v1 server/migrations client/pubspec.yaml client/pubspec.lock Cargo.toml Cargo.lock` | **`0` tệp thay đổi (`0` dòng)** | **PASS** |
| **2. Bảo toàn Dependency & `0` OpenSSL** | `scripts/check-dependency-policy.ps1` + đối chiếu `856111e..4b8967e` | **`PASSED (0 violations)`**; chỉ thêm nội bộ `server/sfu-node`, **`0` crate/package ngoài mới**, **`0` OpenSSL**, `#![forbid(unsafe_code)]` giữ nguyên | **PASS** |
| **3. Trần `<= 400` dòng toàn kho (`842` tệp git-tracked)** | Quét Python độc lập toàn bộ `git ls-files` (`OVER_400`) + cổng `[Arch 1/5]` | **`OVER_400 = []` (`0` tệp code production, test, integration test hay load-script `> 400` dòng)** trên toàn bộ `842` tệp | **PASS** |
| **4. Chống "Junk-Drawer" & Inline Rust Tests** | Quét toàn bộ `842` tệp tìm `utils`/`util`/`helpers`/`helper` và `mod tests {` trong `**/src/**/*.rs` | **`JUNK_NAMES = []` (`0`)**, **`INLINE_MOD_TESTS = []` (`0`)** | **PASS** |
| **5. Kiến trúc VSA (`server/`) & FSD 6 tầng (`client/lib/`)** | Chạy `scripts/check-dependency-policy.ps1` (`[Arch 1/5]` → `[Arch 5/5]`) | **`PASSED (0 violations)`** | **PASS** |
| **6. Rust Format & Strict Clippy** | `cargo fmt --all -- --check` & `SQLX_OFFLINE=true cargo clippy --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **`0` lỗi định dạng**, **`0` cảnh báo Clippy** (`cognitive_complexity <= 15`, `<= 60` LOC/hàm) | **PASS** |
| **7. Kiểm thử Rust, SFU & Live PG18 Vòng 2** | Spot-check độc lập `core-sdk --lib phase3_sfu`, `chat-sfu-node --tests` (`11/11`) & Live PG18 `phase3_sfu_and_upgrade_test` (`3/3`) + đối chiếu `514/514` QA R2 | **PASS `100%` (`0` failed)** — xác minh trực tiếp cả 3 kịch bản Live PG18 (`restart_sfu_worker` rejoin thiếu token JSON, MBB cutover không `Busy`, rớt WS đột ngột phòng 3 người) | **PASS** |
| **8. Kiểm chứng Flutter Format, Analyzer, FRB Drift & Tests** | Docker `chat-flutter-sdk:local`: `dart format` (`184` tệp), `flutter analyze --fatal-infos --fatal-warnings`, `flutter test` trên các tệp SFU/ScreenShare/MBB mới & E2E (`108/108` toàn bộ) | `184` tệp **`0` đổi**, `flutter analyze`: **`No issues found!`**, `FRB_DRIFT = 0` (`CONTENT_HASH = 1725927215`), toàn bộ bài test mới & E2E **PASS** | **PASS** |
| **9. Kỷ luật `100% LF` (`CR = 0`)** | Quét byte `\r` trên toàn bộ `842` tệp git-tracked (gồm cả 3 tài liệu QA vừa cập nhật ở `0783791`) | **`CR_FILES = []` (`CR = 0`)** trên toàn bộ tệp nguồn/doc/shell | **PASS** |

---

## 3. Hồ Sơ Đối Soát Đóng `6/6` Phát Hiện Vòng 1 Trong Mã Nguồn Thực Tế (`main @ 0783791`)

### ✅ `BLK-G3-P3-01` (`VERIFIED / CLOSED`) — Chuẩn hóa `JOIN` `call_join_token` & Đơn nhất hóa chủ thể `RECONNECT_MEDIA` (`US-025` AC#4)
- **Mã nguồn đã xác minh**:
  - Server: `ValidatedSfuControl::parse` và `normalize_join_json_params` tại [sfu_types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_types.rs#L150-L219) tự động chèn `"call_join_token"` (từ trường Protobuf đã xác thực chữ ký EdDSA) vào JSON object `json_params` khi rỗng hoặc thiếu, đồng thời kiểm tra chặt trần `MAX_SFU_JSON_PARAMS_BYTES = 16 KiB` cả trước và sau khi chuẩn hóa.
  - Rust SDK: `inject_join_token_param` ([session_transitions.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sfu/session_transitions.rs)) và `renegotiate_join_after_reconnect` ([sfu_event_handlers.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_event_handlers.rs#L199-L272)) luôn đính kèm `"call_join_token"`, tự động gọi `consume_active_producers` + `restore_send_media_after_reconnect` ([sfu_media_sync.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_media_sync.rs#L56-L106)) rồi phát `MEDIA_READY`.
  - Flutter Client: `GroupCallController._scheduleReconnectWatchdog` ([group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L288-L300)) đã loại bỏ hoàn toàn lệnh `JOIN` trùng lặp, chỉ reset cache transport và đặt hẹn giờ `5s` chờ `MEDIA_READY` từ `core-sdk`.
  - Kiểm thử thực chất: [phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L94-L123) kiểm chứng trực tiếp `restart_sfu_worker` → `ReconnectMedia` → `join_with_header_token(..., json!({"device_id": ..., "reconnect": true}))` → `CREATE_TRANSPORT` → `PRODUCE` thành công trên `chat-sfu-node` + PG18 thật.

### ✅ `BLK-G3-P3-02` (`VERIFIED / CLOSED`) — `CONSUME` UUID thực cho Viewport/Pin/Pause (`US-027` AC#2) & Báo hiệu `ScreenShare` xuyên SFU (`US-028` / `US-029`)
- **Mã nguồn đã xác minh**:
  - UUID thật cho Consumer: Cả [sfu_media_sync.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_media_sync.rs#L44-L68) (`core-sdk`) và [sfu_media_transport_session.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/sfu_media_transport_session.dart#L87-L233) + [group_call_session_coordinator.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_session_coordinator.dart#L66-L246) (`client`) đều parse `active_producers` từ `JOIN` và `NEW_PRODUCER`, cấp phát `recv` transport một lần/phiên qua `CREATE_TRANSPORT(direction: "recv")`, gọi `CONSUME` để lưu `consumer_id` UUID RFC-4122 thật, và chặn không gửi lệnh `PAUSE_CONSUMER`/`RESUME_CONSUMER`/`SET_LAYERS` nếu chưa có UUID hợp lệ (`isValidSfuUuid` / `has_valid_uuid_consumer_id`).
  - Báo hiệu Chia sẻ màn hình nhóm: [screen_share_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/screen_share_controller.dart#L214-L282) nối trực tiếp vào [group_call_local_media_actions.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_local_media_actions.dart#L94-L157) gọi `PRODUCE(kind: "video", source_kind: "screen_share")` trên `send` transport; ở chiều nhận, [group_call_media_events.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_media_events.dart#L21-L165) phân biệt chính xác `source_kind == "screen_share"` vs `"camera"` vs `"microphone"` để mở/đóng `ScreenShareStage` mà không làm tắt nhầm camera của người phát ([sfu_consume_and_screen_share_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_consume_and_screen_share_test.dart#L29-L270)).

### ✅ `BLK-G3-P3-03` (`VERIFIED / CLOSED`) — Chuẩn hóa `userId` mời gọi, Bảo vệ phòng nhóm đang `active` & Giải phóng P2P sau MBB Cutover (`US-026`)
- **Mã nguồn đã xác minh**:
  - Ứng viên mời chuẩn `userId`: [call_invite_candidates_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_invite_candidates_provider.dart#L10-L80) trích xuất `member.userId` thật từ `getConversationDetails` + `userSearchProvider` (loại bỏ triệt để `conv.id`), được nối đồng bộ vào [call_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/call/call_page.dart#L154-L194), [router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/router.dart) và `ChatRoomPage`.
  - Chống làm sập phòng SFU đang hoạt động: [group_call_dialogs.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/call/group_call_dialogs.dart#L92-L146) phân nhánh rõ `isActiveGroup` → gọi `inviteToActiveGroupCall` (kiểm tra trần `16` người, không bao giờ gọi `upgradeFromP2p`), đồng thời `_rollbackUpgrade` ([group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L302-L313)) khóa bảo vệ khi `phase` đang `active` hoặc `reconnectingMedia`.
  - Giải phóng sạch P2P sau cutover Make-Before-Break: Phía Client, khi nhận `MEDIA_READY`, `GroupCallController` gọi `CallController.releaseAfterSfuCutover` ([call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L281-L300)) giải phóng native P2P textures mà không bắn `CallHangup`; phía Server, `sync_room_membership_on_control` ([sfu_relay.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_relay.rs#L231-L261)) gọi `release_upgraded_call` ngay khi cả 2 peer P2P đã `JOIN` phòng SFU (và khi đóng/reap phòng), được chứng minh bằng bài test gọi lại P2P ngay sau nâng cấp không bị `Busy` tại [phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L207-L220) và [sfu_invite_and_cutover_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_invite_and_cutover_test.dart#L47-L258).

### ✅ `HRK-G3-P3-01`, `MED-G3-P3-01` & `OBS-P3-001` (`VERIFIED / CLOSED`) — Dọn dẹp khi đứt WS đột ngột, Hoàn thiện `PRODUCER_CLOSED` & Đồng bộ `sfu_active_rooms`
- **Mã nguồn đã xác minh**:
  - `GatewayWsDispatcher::on_disconnected` ([ws_dispatch/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/mod.rs#L234-L285)) kích hoạt `schedule_call_disconnect_cleanup` với khoảng đệm `3s` (tự hủy nếu thiết bị đã kết nối lại qua `hub.is_device_online(user_id, device_id)` hoặc khi server đang `drain`), gọi `SfuMediaBackend::disconnect_device_session` ([backend/mod.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/backend/mod.rs#L75-L83) & [sfu_events.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_events.rs#L93-L113)) để giải phóng slot `<= 16`, đóng `UdpSocket`, dọn P2P mồ côi và phát `PRODUCER_CLOSED` + `PEER_LEFT` mà không cấm thiết bị rejoin khi mạng phục hồi — đã kiểm chứng thực nghiệm trên Live PG18 + UDP thật tại [phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L226-L327).
  - `build_producer_closed_events` ([room/types.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/types.rs#L215-L236)) đính kèm đầy đủ `"kind"` và `"source_kind"`; `SfuRouterBackend` ([router_backend.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/backend/router_backend.rs#L74-L96)) và `RouterSfuProbe` ([probes/repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/probes/repo.rs#L117-L119)) ghi đồng bộ `sfu_active_rooms` trực tiếp từ `active_room_count()` bên trong mutex lock.

---

## 4. Điểm Sáng Kiến Trúc, Bảo Mật AppSec & Hiệu Năng VPS 4 GB Được Bảo Toàn

1. **Bảo mật AppSec Đa Tầng (`[SECURITY PASS]`)**: Giữ vững `100%` các chốt chặn `SEC-G2-M01` (`64 KiB` JSON vs `26 MiB` upload-stream), `SEC-G2-M02` (chống BOLA báo cáo chéo hội thoại), `SEC-G2-L03` (GPU Texture Pool `1..=4096`, `<= 64` textures trên 5 OS), `SEC-G3-H01` (ràng buộc `conversation_id` trong EdDSA `call_join_token`, tiền tố `sfu-{conversation_id}` & chống replay token `330s` hậu reap), `SEC-G3-H02` (chặn UDP SSRF + hạn ngạch `4/4/64` mỗi peer), `SEC-G3-M01` (ngắt tức thì UDP SFU khi `SessionRevoked`), `SEC-G3-L01..L02` (lọc `src == expected` + `json_params <= 16 KiB`).
2. **Hiệu năng Thực nghiệm VPS 4 GB (`2 vCPU / 4 GB RAM`)**: Dưới tải hỗn hợp đồng thời `5.000` kết nối Binary WebSocket + `40` cuộc gọi P2P + `8` phòng SFU × `16` thành viên (`128` joins, `25.262` gói SRTP UDP zero-decryption chuyển tiếp), tổng Peak RSS cụm cốt lõi đạt **`1.121,98 MiB` (`1.176,48 MB <= 3.000 MB`, dư `> 60%` ngân sách)**, `sfu_join_p95_ms = 375,37–633,36 ms <= 2.000 ms`, `cpu_core_pct = 9,80%` (gateway đỉnh `65,34% <= 70%`), `errors = 0`, `pii_leak_count = 0`.

---

## 5. ⚖️ Các Đánh Đổi Chiến Lược & Giới Hạn Đã Biết (Trình Người Dùng Quyết Định Tại Gate 3)

Để đảm bảo tính minh bạch tuyệt đối (Zero Confirmation Bias) khi trình Người dùng nghiệm thu đóng Gate 3, `agile-critic` ghi nhận rõ 3 nhóm giới hạn & đánh đổi kiến trúc hiện hữu:

1. **Kiến trúc `SfuRouterBackend` Pure-Rust Zero-Decryption & Tập 9 lệnh `SfuControlAction` đóng băng (`ADR-009` / `WP-22`)**:
   - Do chính sách **đóng băng cứng `Cargo.toml` / `Cargo.lock`, `proto/v1/signaling.proto` và cấm OpenSSL (`0` crate ngoài mới)** xuyên suốt Giai đoạn 3, hệ thống vận hành `SfuRouterBackend` (`chat-sfu-node` Pure-Rust `#![forbid(unsafe_code)]`, định tuyến gói RTP/SRTP zero-decryption qua `UdpForwardingPool`) ẩn sau trait `SfuMediaBackend` thay vì nhúng C++ `mediasoup-worker`.
   - **Đánh đổi**: Đạt độ an toàn bộ nhớ tuyệt đối, biên dịch tĩnh gọn nhẹ (`Peak RSS` cụm `~1,12 GiB` trên VPS 4 GB) và kiểm soát trọn vẹn BOLA/SSRF/quota bằng Rust; đổi lại chưa có tầng xử lý RTCP NACK/PLI/TWCC BWE chuyên sâu kiểu C++ `mediasoup-worker`, và tập `9` lệnh `SfuControlAction` khóa cứng từ `WP-22` chưa có lệnh riêng `CLOSE_PRODUCER` giữa phiên (sự kiện `PRODUCER_CLOSED` hiện phát tự động khi thành viên rời phòng, bị kick hoặc rớt mạng; có thể mở rộng thêm `CLOSE_PRODUCER` / đồng bộ dừng chia sẻ màn hình giữa phiên khi mở khóa `.proto` ở giai đoạn sau). Nhờ cô lập hoàn toàn qua trait `SfuMediaBackend`, việc gắn adapter IPC C++ trong tương lai không làm xáo trộn Gateway.
2. **Nghiệm thu phần cứng vật lý Apple (`macOS` / `iOS`) & Runner `macos-latest`**:
   - Mã nguồn Swift/C++/Kotlin của 5-OS Screen Share (`ScreenCaptureKit` macOS, `ReplayKit` iOS, `WGC` Windows, `xdg-desktop-portal` Linux, `MediaProjection` Android 14+) đã hoàn thiện đầy đủ và vượt qua kiểm thử hợp đồng MethodChannel/EventChannel; workflow CI ([ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml#L57-L63)) đã cấu hình biên dịch chéo Rust `core-sdk` trên `macos-15` (`aarch64-apple-darwin`, `aarch64-apple-ios`).
   - Do môi trường kiểm thử cục bộ chạy trên Windows + Linux Docker (chưa có máy Mac vật lý và iPhone thật), bước nghiệm thu trực quan hộp thoại quyền TCC `ScreenCaptureKit`, Broadcast Upload Extension `< 50 MB` trên iPhone thật và đo pin/soak test 24h trên Android OEM thực tế cần được thực hiện trên runner `macos-latest` / thiết bị vật lý trước khi phát hành Production (Giai đoạn 4).
3. **Các hạng mục bảo mật mức Thấp chuyển tiếp sang Giai đoạn 4 theo `G3-P2-D1` & `ADR-009`**:
   - Đã đóng hoàn toàn trong Giai đoạn 3: `SEC-G2-M01`, `SEC-G2-M02`, và phần giới hạn GPU texture `1..=4096` (`<= 64`) của `SEC-G2-L03`.
   - Giữ đúng lộ trình Giai đoạn 4 (Hardening, E2EE & Production Readiness): `SEC-G2-L01` (ràng buộc IP/ASN nâng cao cho `turn_credentials`), `SEC-G2-L02` (chuẩn hóa CSPRNG `OsRng` tại các điểm sinh khóa E2EE/nhạy cảm), và kiểm thử fuzzing dài hạn parser SDP/RTP của `SEC-G2-L03`.
