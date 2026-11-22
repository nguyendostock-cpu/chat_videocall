# Báo Cáo Phản Biện Độc Lập Cổng Kiểm Duyệt Số 3 (Gate 3 — Phase 1: Nền Tảng Cốt Lõi & Nhắn Tin 1-1 / Nhóm)

- **Work Package**: `WP-12` — Phản Biện Độc Lập Cuối Giai Đoạn 1 (Pre-Release Gate 3 Red-Team Audit)
- **Người thực hiện**: `agile-critic` (`critic-wp12` — Independent Devil's Advocate & Principal Reviewer)
- **Ngày kiểm toán**: 2026-11-23
- **Nhánh & Commit kiểm toán**: `main` @ `9386e52` (`docs(qa): complete WP-11 Round 2 re-verification`)
- **Phạm vi kiểm toán**: Đối chiếu độc lập hộp trắng toàn bộ mã nguồn thực tế (`proto/`, `server/`, `core-sdk/`, `client/`, `deploy/`, `scripts/`, `.github/workflows/ci.yml`) với Hiến chương Dự án (`A1–A4`, Exit Criteria §3.1), Product Backlog (`23 US / 103 SP`, `G1-D1..G1-D4`), Thiết kế & Hợp đồng đã khóa ở Gate 2 (`coding-standards.md`, `system-architecture.md`, `database-design.md`, `api-design.md`, `tech-stack-decision.md`), Hồ sơ QA Round 2 (`[PASS - ĐẠT DoD]`) và kiểm chứng trực tiếp bằng lệnh thực tế trên máy trạm + Docker.
- **Phán quyết Tổng thể**: **`[REVISION REQUIRED]`** *(Bắt buộc khắc phục **02 Blocker** và **04 High-Risk** trước khi trình Người dùng ký duyệt Gate 3 Giai đoạn 1)*

---

## 1. Tóm Tắt Điều Hành & Bảng Tổng Hợp Mức Độ Nghiêm Trọng

Đợt tái cấu trúc Wave 2.5 và vòng sửa lỗi QA Round 2 (`BUG-P1-001..003`) đã đạt chất lượng kỹ thuật nền tảng rất cao ở cấp độ từng module riêng lẻ: **100% trong tổng số 244 tệp mã nguồn production (`.rs` + `.dart`) tuân thủ trần cứng `<= 400` LOC**, `cargo clippy` với `-W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` đạt **0 cảnh báo**, `174/174` unit test Rust + `30/30` test Flutter xanh tuyệt đối, và benchmark tìm kiếm tiếng Việt `FTS5` `vi_norm` trên `100,000` tin nhắn đạt **`p95 = 14.60 ms` (`< 16 ms`)** cùng cold-start **`21.18 ms` (`<= 50 ms`)**.

Tuy nhiên, đúng vai trò **Devil's Advocate độc lập (Zero Confirmation Bias)** không tin mù quáng vào kết quả test dùng mock/stub của `WP-11`, cuộc kiểm toán đường khâu tích hợp đầu-cuối (End-to-End Wiring) và vận hành thực tế đã phát hiện **02 lỗi chặn đứng khởi chạy (`🔴 Blocker`)** và **04 rủi ro nghiêm trọng về bảo mật/độ tin cậy/vận hành (`🟠 High Risk`)** bị bộ test hiện tại che khuất:

| Mã phát hiện | Mức độ | Phân vùng / WP chịu trách nhiệm | Tóm tắt lỗi cốt lõi |
| :--- | :---: | :--- | :--- |
| **`BLK-G3-01`** | 🔴 **Blocker** | Flutter Bootstrap (`WP-10`) | `client/lib/main.dart` không khởi tạo `flutter_rust_bridge` v2 (`RustLib.init()`) và không override `chatCoreSdkProvider` -> ứng dụng thật **crash `UnimplementedError` ngay ở Frame 1** trên cả 5 OS. |
| **`BLK-G3-02`** | 🔴 **Blocker** | Cold-Start & Local-First (`WP-08`, `WP-10`) | `core-sdk` và `GoRouter` không khôi phục phiên đã đăng nhập khi mở lại app -> vừa **không bao giờ tự mở lại WebSocket** trên cold-start, vừa **đẩy người dùng offline văng ra `/login`**, phá vỡ `A2`, `US-001` AC#4 & `US-008` AC#1. |
| **`HRK-G3-01`** | 🟠 **High Risk** | Media Security & Fanout (`WP-09`, `WP-04`, `WP-06`) | `SendMessage` không kiểm tra quyền sở hữu/trạng thái `READY` của `media_id`; `LEFT JOIN media_objects` thiếu `AND mo.conversation_id = m.conversation_id` gây **lộ metadata tệp chéo phòng (Cross-Conversation Metadata Leak)**; live fanout gửi `MediaMetadata` rỗng (`0 byte`). |
| **`HRK-G3-02`** | 🟠 **High Risk** | `core-sdk` WS Resilience & Sync (`WP-07`, `WP-08`) | WebSocket client thiếu hẳn vòng lặp tự động kết nối lại (`ExponentialBackoff`), vứt bỏ kết quả `GapDetected` làm **thủng `seq_id` trực tuyến không tự vá**, rơi sự kiện `ConversationEvent`/`UserBlockSyncEvent`, và không đóng WS khi xuống Background (`US-024`). |
| **`HRK-G3-03`** | 🟠 **High Risk** | Server Ops, Disk Cap & Rate-Limit (`WP-09`, `WP-06`, `WP-05`) | `SIGHUP` / `admin-cli config-reload` đọc `std::env::var` tĩnh nên **vô tác dụng với `/etc/chat-server/chat-gateway.env`**; gắn cứng `NoopDiskUsageProbe` làm tê liệt chốt chặn đầy đĩa `LocalFsStorage` (`40–50%` / `> 75%`); sai bucket rate-limit gửi tin nhắn WS (`120/phút` thay vì `30 msg/10s`). |
| **`HRK-G3-04`** | 🟠 **High Risk** | Load Test, CI 5-OS & Docker (`WP-05`, `WP-11`) | `ws_load_harness.py` gửi `b"\x08\x01"` không có `ClientHello`/JWT nên bị server đóng ngay ở frame 1 (**chưa kiểm chứng 2,000 phiên xác thực thật**); CI `.github/workflows/ci.yml` thiếu Android NDK C compiler cho `libsqlite3-sys`/`zstd-sys`/`ring`; lệch upstream `127.0.0.1:8080` khi chạy Docker Compose `app` profile. |
| **`MED-G3-01`** | 🟡 **Medium** | Runbook Khôi Phục (`WP-05`) | `rollback-plan.md` còn ghi lệnh cũ `pg_restore --clean --if-exists` lệch với `DROP SCHEMA public CASCADE` sau `BUG-P1-001` và thiếu `GRANT` tường minh cho role ít đặc quyền. |
| **`MED-G3-02`** | 🟡 **Medium** | Error Mapping (`WP-01`) | `sqlx::Error::PoolTimedOut` đang trả `500 INTERNAL` thay vì `503 SERVICE_UNAVAILABLE` (`OBS-P1-003`). |
| **`MED-G3-03`** | 🟡 **Medium** | WS Keepalive (`WP-07`) | Client WS chưa chủ động phát khung `Ping` định kỳ theo `ServerHello.heartbeat_interval_secs` (`45s`) để phát hiện sớm kết nối TCP chết âm thầm qua NAT. |
| **`LOW-G3-01`** | 🔵 **Low** | Phụ thuộc & Hồ sơ QA (`WP-11`) | Xác nhận `OBS-P1-001` (`rsa` unreachable do khóa cứng `EdDSA`) và `OBS-P1-002` (`encrypted-db` stub Phase 4) là non-blocking hợp lệ; ghi nhận rõ trong mục Strategic Trade-offs. |

---

## 2. Kết Quả Kiểm Chứng Lệnh Thực Tế Độc Lập Của `agile-critic`

Không phụ thuộc vào biên bản của QA, `critic-wp12` đã trực tiếp thực thi chuỗi kiểm chứng không phá hủy trên commit `9386e52` (`CARGO_NET_OFFLINE=true`, giữ nguyên vẹn 100% DB `chat_videocall` và cây thư mục Git):

1. **Kiểm tra chính sách kiến trúc, phụ thuộc cấm & trần 400 dòng** (`scripts/check-dependency-policy.ps1` + quét tĩnh toàn bộ mã nguồn):
   - **Kết quả**: **PASS (`0 violations`)**.
   - `244/244` tệp production `.rs` và `.dart` đều `<= 400` dòng (tệp lớn nhất là [mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/mod.rs#L1-L400) đúng `400` dòng; kế tiếp là [dispatch.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws/session/dispatch.rs) `391` dòng, [config.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/config.rs) `389` dòng).
   - `0` crate bị cấm (`openssl`, `aws-sdk-s3`, `r2d2`, `redis`, `tokio-console`); `0` lệnh `.unwrap()`, `.expect()`, `panic!`, `todo!`, `unimplemented!`, `dbg!` trong production code; `0` ký tự `CR` (`\r`) trong toàn bộ tệp `.sh`, `.sql`, `.rs`, `.dart`, `.yml`, `.service`, `.conf`.
2. **Định dạng & Phân tích tĩnh nghiêm ngặt Rust Workspace**:
   - `cargo fmt --all -- --check` -> **PASS (`Exit 0`)**.
   - `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` -> **PASS (`Exit 0`, 0 cảnh báo)** trên toàn bộ 6 crate (`<= 60` LOC/hàm, `cognitive_complexity <= 15`).
3. **Unit Tests toàn bộ Rust Workspace (`--lib --bins`)**:
   - `cargo test --workspace --lib --bins` -> **PASS (`174 passed, 0 failed`)**: `chat-admin-cli` (`3`), `chat-common` (`16`), `chat-gateway` (`72`), `chat-proto` (`2`), `chat-sync-engine` (`25`), `core-sdk` (`56`).
4. **Benchmark hiệu năng thực tế `FTS5` tiếng Việt 100,000 tin nhắn (`--release`)**:
   - `cargo test --release -p core-sdk --test fts_100k_benchmark_test -- --nocapture --test-threads=1` -> **PASS**:
     `total_msgs=100000`, `cold_start_ms=21.18 ms` (ngưỡng `<= 50 ms`), `fts_p50_ms=3.050 ms`, **`fts_p95_ms=14.600 ms`** (ngưỡng `< 16 ms`), `fts_p99_ms=15.524 ms`, `fts_max_ms=15.998 ms`.
5. **Kiểm chứng Nginx, Shell Scripts & Flutter Client trong Docker (`chat-flutter-sdk:local`)**:
   - `docker exec chat-videocall-nginx-1 nginx -t` -> **PASS (`syntax is ok`, `test is successful`)**.
   - `bash -n` trên cả 5 script vận hành/CI (`backup-persistent.sh`, `restore-with-epoch-bump.sh`, `synthetic-probe.sh`, `ci-cross-compile-5os.sh`, `check-dependency-policy.sh`) -> **PASS**.
   - `flutter analyze --fatal-infos --fatal-warnings` -> **PASS (`No issues found!`)**.
   - `flutter test` -> **PASS (`30/30` tests passed)** — đồng thời xác nhận lý do lỗi `BLK-G3-01` lọt lưới: mọi bài test (kể cả `smoke_test.dart` và `phase1_e2e_flow_test.dart`) đều tự truyền `overrides: [chatCoreSdkProvider.overrideWithValue(...)]`, bỏ qua hoàn toàn hàm `main()` thật.

---

## 3. Phân Tích Chi Tiết Các Phát Hiện Chặn Cổng (`🔴 Blocker` & `🟠 High Risk`)

### 🔴 `BLK-G3-01` — Entrypoint Production `client/lib/main.dart` Crash Tức Thì Ở Frame 1 (`UnimplementedError`) & Chưa Khởi Tạo `flutter_rust_bridge` v2 / `core-sdk`
- **Tiêu chí vi phạm**: `US-007` AC#1, `G1-D4`, `sprint-backlog.md` §6 Global DoD, `WP-10`.
- **Bằng chứng mã nguồn**:
  - [main.dart](file:///D:/Project/Idea/chat_videocall/client/lib/main.dart#L5-L8) hiện chỉ có đúng 4 dòng thực thi:
    `WidgetsFlutterBinding.ensureInitialized(); runApp(const ProviderScope(child: ChatClientApp()));` — hoàn toàn không gọi `await ensureFrbInitialized()` (`RustLib.init()`), không truyền `overrides` cho `ProviderScope`, và không gọi `initCoreSdk(CoreInitConfig(...))`.
  - [core_events_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/core_events_provider.dart#L5-L12) khai báo `chatCoreSdkProvider` mặc định `throw UnimplementedError('ChatCoreSdk provider must be overridden at app startup (WP-10).')`.
  - Ngay ở khung hình đầu tiên, `ChatClientApp` -> `appRouterProvider` ([router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/router.dart#L26-L37)) -> `authSessionProvider` -> `sessionProvider` ([session_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/entities/session/session_provider.dart#L19-L24)) đăng ký lắng nghe `coreEventsProvider` và kích hoạt `chatCoreSdkProvider`, ném thẳng `UnimplementedError`.
  - Kết quả quét toàn bộ `client/lib/**` xác nhận `ensureFrbInitialized`, `frbChatCoreSdkProvider`, `buildFrbChatCoreSdkOverride` và `initCoreSdk` tại [sdk_bridge_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/sdk_bridge_provider.dart#L81-L83) và dòng [298-318](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/sdk_bridge_provider.dart#L298-L318) **có 0 lệnh gọi trong code production**.
  - Ngoài ra, ứng dụng chưa đăng ký `WidgetsBindingObserver` để đẩy sự kiện chuyển đổi nền/tiền cảnh của OS vào `sdk.onAppLifecycleChanged(...)` (`US-024`) và chưa gắn callback `onSecretStoreSaveRequested` để lưu/xóa Refresh Token trên Keychain/Keystore của iOS/Android rồi nạp lại qua `sdk.setMobileSecretTokens(...)` (`US-005` AC#1).
- **Hệ quả thực tế (Impact)**:
  - Mở nhị phân ứng dụng Flutter thật trên bất kỳ nền tảng nào (Windows, macOS, Linux, iOS, Android) đều bị màn hình đỏ (Red Screen of Death / Crash) ngay lập tức ở giây thứ 0.
- **Đề xuất khắc phục cụ thể (`WP-10`)**:
  1. Tách hàm `bootstrapAndRunApp()` trong `client/lib/app/bootstrap.dart` (gọi từ `main.dart`): thực thi `await ensureFrbInitialized()`, khởi tạo `FrbChatCoreSdk` (kèm callback lưu trữ secret di động), xác định thư mục dữ liệu ứng dụng + `serverBaseUrl` / `wsUrl` từ `String.fromEnvironment` (`--dart-define`), gọi `await sdk.initCoreSdk(CoreInitConfig(...))`, rồi chạy `ProviderScope(overrides: [chatCoreSdkProvider.overrideWithValue(sdk)], child: const ChatClientApp())`.
  2. Bổ sung `AppLifecycleObserver` gắn vào `ChatClientApp` gọi `sdk.onAppLifecycleChanged(...)` khi `resumed` / `inactive` / `paused` / `detached` và `sdk.shutdownCoreSdk()` khi thoát hẳn.
  3. Bổ sung bài test kiểm chứng hàm bootstrap khởi tạo `ProviderScope` thành công với `buildFrbChatCoreSdkOverride(api: mockRustLibApi)` mà không cần ghi đè thủ công từ bên ngoài.

---

### 🔴 `BLK-G3-02` — Đứt Gãy Khôi Phục Phiên Cold-Start & Khóa Cứng Người Dùng Offline Ngoài Màn Hình `/login`
- **Tiêu chí vi phạm**: Triết lý cốt lõi **Local-First (`A2`)**, `US-001` AC#4, `US-007` AC#1, `US-008` AC#1, `WP-08` + `WP-10`.
- **Bằng chứng mã nguồn**:
  1. **Phía `core-sdk`**: Tại [runtime.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/runtime.rs#L261-L267) và dòng [298](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/runtime.rs#L298), `build_and_start_runtime` đọc `META_CURRENT_USER_ID` và `META_DEVICE_ID` từ SQLite `local_meta`, gán `http.set_session_credentials(None, Some(device_id))` (`access_token = None`), nhưng:
     - Không cung cấp bất kỳ hàm FRB nào (ví dụ `auth_restore_session()` / `get_cached_session()`) cho phép Flutter biết trên máy đã có phiên người dùng hợp lệ để mở thẳng màn hình danh sách hội thoại Local-First.
     - Không tự động thực hiện luồng refresh ngầm bằng Refresh Token trong `SecretStore` sau khi `init_runtime` hoàn tất; do đó `current_access_token()` luôn là `None`, khiến `spawn_connect_ws_if_ready` tại [ws_connector.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/ws_connector.rs#L40-L42) thoát sớm (`return;`) — đồng nghĩa mỗi lần tắt/mở lại app, WebSocket và đồng bộ Watermark **không bao giờ tự khởi động**!
  2. **Phía Flutter**: `SessionController.build()` tại [session_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/entities/session/session_provider.dart#L19-L26) luôn khởi tạo `AuthSessionState()` rỗng (`session == null`), dẫn tới hàm `redirect` của `GoRouter` tại [router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/router.dart#L37-L46) lập tức ép điều hướng về `/login`.
- **Hệ quả thực tế (Impact)**:
  - Người dùng đã đăng nhập cứ đóng ứng dụng rồi mở lại khi **không có Internet** (máy bay, mất sóng, hoặc server bảo trì) sẽ bị chặn cứng ở màn hình `/login`, không thể đọc lại tin nhắn cũ hay tìm kiếm `FTS5` trong SQLite cục bộ — vi phạm trực tiếp kiến trúc Local-First (`A2`) và `US-008` AC#1. Khi có mạng, người dùng cũng bị bắt đăng nhập lại thủ công mỗi lần mở app.
- **Đề xuất khắc phục cụ thể (`WP-08` + `WP-10`)**:
  1. Trong `core-sdk` (`api/auth.rs` + `api/runtime.rs`): Lưu thêm hồ sơ người dùng cục bộ (`user_id`, `device_id`, `username`, `display_name`) khi login/register/refresh, xuất hàm FRB `auth_restore_session() -> Result<Option<AuthSessionDto>, CoreError>` đọc từ SQLite cục bộ (`<= 50 ms`, hoạt động 100% offline). Nếu khôi phục được phiên và mạng đang `Online`, tự động spawn tác vụ nền làm mới `access_token` qua `SecretStore` rồi gọi `spawn_connect_ws_if_ready()` (chỉ xóa phiên cục bộ nếu server phản hồi `SESSION_REVOKED` hoặc `REFRESH_TOKEN_COMPROMISED`).
  2. Trong Flutter (`bootstrap.dart` + `session_provider.dart`): Nạp kết quả `authRestoreSession()` vào `sessionProvider` ngay khi bootstrap trước khi `GoRouter` thực thi redirect lần đầu.

---

### 🟠 `HRK-G3-01` — Lỗ Hổng Bảo Mật & Toàn Vẹn Khi Gửi Tin Nhắn `MEDIA`: Thiếu Xác Thực `media_id`, Lộ Metadata Chéo Phòng (Cross-Conversation IDOR) & Rỗng `MediaMetadata` Trên Live Fanout
- **Tiêu chí vi phạm**: `US-012` AC#1–2, Hợp đồng [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md#L345) (§2.2 `SendMessageRequest`), `WP-09` + `WP-04` + `WP-06`.
- **Bằng chứng mã nguồn**:
  1. **Không xác thực `media_objects` trước khi cấp `seq_id` và lưu `messages`**: Trong [ws_dispatch/handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L34-L48) và [seq_allocator/repo.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo.rs#L241-L256), `handle_send_message` chỉ kiểm tra cú pháp UUID của `req.media_id` mà không hề kiểm tra bản ghi tương ứng trong bảng `media_objects` có tồn tại, thuộc `uploader_id == session.user_id`, thuộc đúng `conversation_id == input.conversation_id`, có `usage_scope == 'MESSAGE'` và đã hoàn tất `/complete` (`status == 'READY'`) hay chưa.
  2. **Rò rỉ siêu dữ liệu tệp riêng tư chéo hội thoại (Cross-Conversation Metadata Leak)**: Ba câu truy vấn đồng bộ tại [watermark/repo/mod.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/watermark/repo/mod.rs#L80) (`SQL_FETCH_INLINE_MESSAGES_LATERAL`), dòng [115](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/watermark/repo/mod.rs#L115) (`SQL_FETCH_EDITED_MESSAGES_SINCE`) và dòng [163](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/watermark/repo/mod.rs#L163) (`SQL_FETCH_DELTA_RANGE`) viết `LEFT JOIN media_objects mo ON mo.id = m.media_id` **thiếu điều kiện `AND mo.conversation_id = m.conversation_id`**. Dù API tải tệp `/download-url` ([download_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/download_handlers.rs#L80-L86)) có chặn tải nội dung nhị phân, một user bất kỳ biết/đoán được `media_id` của phòng chat riêng tư khác có thể chèn `media_id` đó vào tin nhắn trong phòng của mình rồi gọi `FetchDeltaRange` để trích xuất trái phép `file_name` (có thể chứa tên khách hàng/hợp đồng nhạy cảm), `detected_mime`, `actual_size_bytes`, `width`, `height` của phòng khác.
  3. **Mất trắng `MediaMetadata` khi phát tin nhắn trực tuyến (`MessageDeliver`)**: Hàm `build_message_item` tại [ws_dispatch/handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L279-L282) tạo `proto::MediaMetadata { media_id: id.to_string(), ..proto::MediaMetadata::default() }`, khiến mọi người nhận đang online nhận được `file_name = ""`, `mime_type = ""`, `size_bytes = 0`, `width = 0`, `height = 0`, `has_thumbnail = false` và lưu đè thông tin rỗng này vào SQLite cục bộ.
- **Hệ quả thực tế (Impact)**:
  - Lỗ hổng phân quyền chéo phòng làm lộ thông tin tên tệp/kích thước tệp riêng tư; đồng thời tính năng gửi ảnh/tệp thời gian thực bị hỏng hiển thị (`0 B`, mất tên tệp, mất kích thước khung ảnh) đối với tất cả thành viên đang trực tuyến.
- **Đề xuất khắc phục cụ thể (`WP-09` + `WP-04` + `WP-06`)**:
  1. Trong `GatewayWsDeps` / `handle_send_message` (`ws_dispatch/handlers.rs`): Khi `input.media_id` có giá trị, truy vấn `MediaRepository::get_media_object(media_id)` trước khi gọi `seq_allocator.allocate_message` để xác thực: bản ghi tồn tại, `usage_scope == "MESSAGE"`, `conversation_id == Some(input.conversation_id)`, `uploader_id == session.user_id`, và `status == "READY"` (trả `NOT_FOUND` / `FORBIDDEN` / `CONFLICT` nếu vi phạm).
  2. Dùng chính bản ghi `MediaObjectRecord` vừa xác thực để điền đầy đủ `file_name`, `mime_type`, `size_bytes`, `width`, `height`, `has_thumbnail` vào `build_message_item`.
  3. Bổ sung `AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE'` vào cả 3 mệnh đề `LEFT JOIN media_objects` trong `server/sync-engine/src/watermark/repo/mod.rs` (phòng thủ chiều sâu — Defense in Depth).

---

### 🟠 `HRK-G3-02` — `core-sdk` Thiếu Vòng Lặp Tự Động Reconnect WebSocket (`ExponentialBackoff`), Bỏ Rơi `GapDetected` Trực Tuyến, Rơi Sự Kiện Nhóm/Chặn & Chưa Đóng WS Khi Xuống Background
- **Tiêu chí vi phạm**: `US-007` AC#4, `US-013` AC#3, `US-016` AC#1–2, `US-024`, `US-040` AC#1, `WP-07` + `WP-08`.
- **Bằng chứng mã nguồn**:
  1. **Không tự động kết nối lại sau khi đứt mạng hoặc server bảo trì**: Kết quả quét toàn bộ `core-sdk` cho thấy `ExponentialBackoff` ([backoff.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/backoff.rs#L40)) chỉ được dùng cho `Outbox`, **chưa từng được nối vào WebSocket**. Khi `WsClientHandle::connect` lỗi ([ws_connector.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/ws_connector.rs#L73-L83)) hoặc khi kết nối hiện hữu bị đóng (`WsPushEvent::Disconnected` tại [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L160-L171)), SDK phát trạng thái `Offline` rồi kết thúc luôn task mà không thử kết nối lại (`500ms -> 30s ±30% jitter`), cũng không tự xoay vòng `access_token` (TTL 15 phút) trước khi handshake lại. Đặc biệt, khi nhận `WsPushEvent::ServerDraining { .. }` tại [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L141-L145), trường `reconnect_delay_ms` đã được tính ở [io_loop.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/ws_client/io_loop.rs#L166-L182) bị bỏ qua hoàn toàn (`{ .. }`).
  2. **Bỏ rơi yêu cầu lấp khoảng trống `seq_id` trực tuyến (`GapDetected`)**: Hàm `WatermarkSyncEngine::apply_live_message` ([watermark_sync/apply.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/apply.rs#L55-L82)) đã tính toán chuẩn xác `LiveMessageAdvance::GapDetected(req) => Ok(Some(req))`, nhưng nơi gọi duy nhất là [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L179-L188) lại viết `if let Err(err) = runtime.sync().apply_live_message(&item, now_ms).await`, **vứt bỏ giá trị `Ok(Some(gap_req))`** thay vì gửi `FetchDeltaRangeRequest` qua WebSocket để kéo bù các tin nhắn bị khuyết!
  3. **Nuốt sự kiện hội thoại & chặn người dùng trực tuyến**: `handle_server_payload` tại [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L175-L210) dùng nhánh mặc định `_ => {}` (dòng 209), làm rơi hoàn toàn `wire_payload::Body::ConversationEvent` (thêm/xóa thành viên, đổi tên nhóm, chuyển quyền Owner) và `UserBlockSyncEvent` đẩy trực tiếp từ server.
  4. **Chưa ngắt WebSocket khi xuống Background trên Mobile (`US-024`)**: `on_app_lifecycle_changed` tại [system.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/system.rs#L59-L70) chỉ gọi `ack_batcher().flush_now()` ở nhánh `Background | Detached` mà không gọi `rt.clear_ws().await` trên nền tảng di động để giải phóng radio/pin theo đúng `US-024`.
- **Hệ quả thực tế (Impact)**:
  - Chỉ cần chập chờn mạng vài giây, hết hạn JWT sau 15 phút, hoặc server chạy `systemctl restart chat-gateway`, toàn bộ client sẽ kẹt vĩnh viễn ở trạng thái `Offline` cho tới khi người dùng tắt mở lại ứng dụng; nếu hụt gói tin trực tuyến, lịch sử hội thoại bị khuyết tin nhắn cho đến lần cold-sync tiếp theo.
- **Đề xuất khắc phục cụ thể (`WP-07` + `WP-08`)**:
  1. Thiết lập vòng lặp quản lý kết nối (WS Reconnect Supervisor) trong `ws_connector.rs`: dùng `ExponentialBackoff` (`500ms -> 30s, ±30%`), ngủ đúng `reconnect_delay_ms` khi nhận `ServerDraining`, tự động gọi refresh token nếu `access_token` thiếu/hết hạn, và dừng ngay khi `network == Offline`, `lifecycle == Background` (trên mobile) hoặc `ForceLogout`.
  2. Trong `event_bridge.rs:179-210`: Khi `apply_live_message` trả về `Ok(Some(gap_req))`, gọi ngay luồng `FetchDeltaRange` trên `ws` hiện hành để lấp khoảng trống `seq_id` và cập nhật `sync_state`; bổ sung xử lý `ConversationEvent` và `UserBlockSyncEvent` để cập nhật SQLite và phát `CoreEvent` tương ứng lên UI.
  3. Trong `system.rs:66-69`: Đóng kết nối WebSocket (`rt.clear_ws().await` sau khi `flush_now()`) khi chuyển sang `Detached` (mọi OS) hoặc `Background` (trên iOS/Android).

---

### 🟠 `HRK-G3-03` — Lỗi Vận Hành Production Trên Server: `SIGHUP` / `config-reload` Bị Vô Hiệu Với Tệp `.env`, `NoopDiskUsageProbe` Tê Liệt Chốt Chặn Đầy Đĩa & Sai Bucket Rate-Limit Tin Nhắn WS
- **Tiêu chí vi phạm**: `US-012` AC#3, `US-035` AC#1, `US-038` AC#2, `US-041` AC#2, `US-042` AC#1c, `WP-09` + `WP-06` + `WP-05`.
- **Bằng chứng mã nguồn**:
  1. **`EnvConfigReloadProvider` đọc `std::env::var` đóng băng từ lúc khởi chạy**: Tại [admin_socket/types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/admin_socket/types.rs#L106-L133), `load_updated_config` gọi `std::env::var(...)` trong bộ nhớ của chính tiến trình `chat-gateway`. Trên Linux/systemd ([chat-gateway.service](file:///D:/Project/Idea/chat_videocall/deploy/systemd/chat-gateway.service#L30-L40)), `EnvironmentFile=/etc/chat-server/chat-gateway.env` chỉ được systemd nạp lúc khởi tạo tiến trình; khi quản trị viên sửa tệp `.env` rồi gọi `systemctl reload chat-gateway` (`kill -HUP`) hoặc `chat-admin-cli config-reload`, `std::env::var` vẫn trả về giá trị cũ lúc boot! Đồng thời `AuthState.argon2_semaphore` ([auth/handlers/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/auth/handlers/mod.rs#L65-L75)) được cấp phát một lần duy nhất khi khởi động nên thay đổi `ARGON2_MAX_CONCURRENCY` không có hiệu lực thực tế.
  2. **`NoopDiskUsageProbe` gắn cứng trong mọi đường chạy Production**: Cả `AppState` ([state/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/mod.rs#L221)) lẫn `MediaState::from_pg` ([media/handlers/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/mod.rs#L66)) đều khởi tạo cứng `Arc::new(NoopDiskUsageProbe)` (hàm luôn trả về `Ok(0.0)` tại [ttl_gc/mod.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/ttl_gc/mod.rs#L44-L47)), và toàn bộ workspace chưa hề có bất kỳ struct thực tế nào đo dung lượng phân vùng đĩa. Khi chạy chế độ dự phòng `LocalFsStorage`, hạn mức chặn upload ở `40–50%` SSD (`US-012` AC#3), dọn rác khẩn cấp ở `> 75%` SSD (`US-038` AC#2) và metric `media_disk_usage_pct` (`US-041` AC#2) luôn báo `0.0%`.
  3. **Áp sai hạn mức Rate-Limit cho lệnh gửi tin nhắn WebSocket**: `handle_send_message` tại [ws_dispatch/handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L32-L33) gọi `check_user(RateLimitBucket::GeneralUser, ...)` (`120 req/phút` = trung bình `2 msg/s`, dùng chung với mọi lệnh gọi HTTP REST tại [rate_limit.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/middleware/rate_limit.rs#L46-L47)), trong khi `US-035` AC#1 và `RuntimeConfig.ws_msgs_per_10s` ([common/src/config.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/config.rs#L41)) quy định bucket riêng **`30 msg / 10s (burst 15)`**.
- **Hệ quả thực tế (Impact)**:
  - Quản trị viên không thể bật/tắt nhanh `ALLOW_PUBLIC_SIGNUP` hay hạ `SERVER_TTL_DAYS` bằng `SIGHUP` / `admin-cli` mà không phải restart tiến trình; nếu kích hoạt fallback `LocalFsStorage`, media có thể ghi tràn 100% ổ cứng 40 GB của VPS 2 GB làm sập PostgreSQL 18 WAL.
- **Đề xuất khắc phục cụ thể (`WP-09` + `WP-06` + `WP-05`)**:
  1. Nâng cấp `EnvConfigReloadProvider` đọc và phân tích trực tiếp tệp cấu hình từ đường dẫn `CHAT_CONFIG_ENV_FILE` (mặc định `/etc/chat-server/chat-gateway.env` nếu tệp tồn tại, sau đó mới fallback sang `std::env::var`), và đồng bộ lại số permit hiệu dụng của Argon2 (hoặc ghi rõ các tham số hỗ trợ hot-reload trong phản hồi).
  2. Hiện thực `LocalPathDiskUsageProbe` đo phần trăm sử dụng thực tế của phân vùng chứa `LOCAL_MEDIA_DIR` (lưu ý tuân thủ `unsafe_code = "deny"` của workspace — ví dụ đọc qua `df -Pk <path>` có timeout ngắn trên Unix và PowerShell/WMI hoặc crate an toàn không `unsafe`, cache kết quả 15–30s để không tốn syscall trên mỗi luồng upload) rồi tiêm vào `AppState` và `MediaState`.
  3. Thêm `RateLimitBucket::WsSendMessageUser` với `Quota` đúng chuẩn `30 msg / 10s, burst 15` trong `middleware/rate_limit.rs` và sử dụng tại `ws_dispatch/handlers.rs:33`.

---

### 🟠 `HRK-G3-04` — Điểm Mù Nghiêm Trọng Trong Kịch Bản Load Test 2,000 Kết Nối (`ws_load_harness.py`), Lỗi CI Cross-Compile Android NDK & Lệch Mạng Docker Compose `app` Profile
- **Tiêu chí vi phạm**: `project-charter.md` §3.1 Exit Criteria (`2,000 CCU`, `100–200 msg/s`, `Peak RSS <= 420 MB`, `p99 <= 80 ms`), `US-007` AC#2, `WP-05` + `WP-11`.
- **Bằng chứng mã nguồn**:
  1. **Load test `ws_load_harness.py` thực chất chỉ đo 2,000 kết nối chưa xác thực bị đóng ngay ở Frame 1**:
     - Tại [ws_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py#L141-L161), mỗi worker sau khi bắt tay HTTP Upgrade chỉ gửi khung nhị phân cứng `payload = b"\x08\x01"` (2 byte thô, **không phải `ClientHello` chứa JWT**) và bỏ qua hoàn toàn luồng đọc (`_ = reader`).
     - Đối chiếu với mã nguồn server tại [handshake.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws/session/handshake.rs#L215-L232), `decode_client_hello` kiểm tra bắt buộc frame đầu tiên phải là `wire_payload::Body::ClientHello`; gặp `b"\x08\x01"`, server lập tức trả `ErrorFrame(UNAUTHENTICATED)` kèm mã đóng **`1008 Policy Violation ("expected ClientHello")`** và giải phóng kết nối!
     - Vì `ws_load_harness.py` không đọc socket và ngủ `interval = 2000 / 150 = 13.33s` mới ghi lần thứ hai (lâu hơn cả thời lượng chạy `--duration 12` giây), báo cáo `connected=2000/2000, send_failures=0, Peak RSS=78.77 MiB` trong [phase-1-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/phase-1-qa-report.md#L121-L133) **chưa hề kiểm chứng 2,000 phiên đã đăng ký trong `WsHub`, hàng đợi `BoundedWsSendQueue`, broker fanout hay `PgSeqStore` thực tế**.
  2. **Pipeline CI `.github/workflows/ci.yml` gãy trên mục tiêu Android & thiếu kiểm chứng tích hợp DB / FRB drift**:
     - Job `core-sdk-5os-cross-compile` (mục `Android`) tại [ci.yml](file:///D:/Project/Idea/chat_videocall/.github/workflows/ci.yml#L54-L76) chạy `cargo check --target aarch64-linux-android` trên `ubuntu-latest` mà không cấu hình `CC_aarch64_linux_android` / `AR_aarch64_linux_android` trỏ vào Android NDK `clang`, trong khi `core-sdk` biên dịch mã C của `rusqlite` (`bundled` SQLite + FTS5), `zstd-sys` và `ring` qua crate `cc` ngay trong bước `cargo check`.
     - `ci.yml` cũng chưa có job chạy integration tests (`server/sync-engine/tests`, `server/gateway/tests`) với PostgreSQL 18 service container và chưa kiểm tra độ đồng bộ mã sinh `flutter_rust_bridge` theo [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md#L334).
  3. **Xung đột địa chỉ loopback trong Docker Compose khi bật `--profile app`**:
     - Trong [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml#L147-L221), `nginx` và `chat-gateway` là 2 container độc lập nối qua bridge `chat_net`, nhưng [nginx.conf](file:///D:/Project/Idea/chat_videocall/deploy/nginx/nginx.conf#L105-L119) lại cấu hình `upstream chat_gateway_http { server 127.0.0.1:8080; }` và `listen 127.0.0.1:8443 ssl proxy_protocol` (loopback nội bộ của riêng container `nginx`), dẫn tới `nginx` không thể nhận kết nối từ cổng ánh xạ Docker cũng như không thể proxy sang container `chat-gateway`.
- **Hệ quả thực tế (Impact)**:
  - Thiếu bằng chứng thực nghiệm đáng tin cậy cho SLO tải Gate 3 (`2,000` phiên xác thực đồng thời + `150 msg/s` ghi DB/fanout + `p99 <= 80 ms`); GitHub Actions sẽ thất bại ở job Android ngay khi đẩy lên kho lưu trữ từ xa.
- **Đề xuất khắc phục cụ thể (`WP-05` + `WP-11`)**:
  1. Cập nhật kịch bản kiểm thử tải (nâng cấp `ws_load_harness.py` hoặc bổ sung binary/test tải bằng Rust dùng `chat-proto`) thực hiện cấp phát JWT hợp lệ, hoàn tất bắt tay `ClientHello -> ServerHello`, duy trì 2,000 phiên xác thực sống trong `WsHub`, bơm lưu lượng `SendMessageRequest -> SendMessageAck` thực tế ở mức `100–200 msg/s` và đo chính xác `p50/p95/p99` RTT + `Peak RSS` + `0` panic/deadlock.
  2. Trong `.github/workflows/ci.yml`: Thiết lập biến `CC_aarch64_linux_android` & `AR_aarch64_linux_android` từ `$ANDROID_NDK_LATEST_HOME` có sẵn trên `ubuntu-latest` cho nhánh Android; bổ sung job integration test với container `postgres:18.7-alpine` và bước kiểm tra không lệch tệp sinh FRB/Protobuf (`git diff --exit-code`).
  3. Tách cấu hình `deploy/nginx/nginx.docker.conf` (lắng nghe `0.0.0.0:8443`, upstream `chat-gateway:8080`, cấu hình `TRUSTED_PROXY_CIDRS` tương ứng trên `chat-gateway`) để `docker compose --profile app up` hoạt động trơn tru, đồng thời giữ nguyên `deploy/nginx/nginx.conf` tối ưu `127.0.0.1` cho triển khai systemd trên VPS thật.

---

## 4. Các Khuyến Nghị Cải Tiến Bổ Sung (`🟡 Medium` & `🔵 Low`) & Thẩm Định Hồ Sơ QA Round 2

### 🟡 `MED-G3-01` — Đồng Bộ Tài Liệu `rollback-plan.md` Với Quy Trình Xóa Schema `public` Của `BUG-P1-001` & Quyền Database Role
- **Bằng chứng**: Sau khi sửa `BUG-P1-001`, script [restore-with-epoch-bump.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/restore-with-epoch-bump.sh#L184-L189) thực thi `DROP SCHEMA IF EXISTS public CASCADE; CREATE SCHEMA public;` trước `pg_restore`, nhưng tài liệu vận hành khẩn cấp [rollback-plan.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/rollback-plan.md#L115) vẫn ghi mô tả cũ `pg_restore --clean --if-exists`. Ngoài ra, nếu môi trường production tách biệt tài khoản superuser/migrator và tài khoản runtime ít đặc quyền `chat_app` theo [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md#L28), câu lệnh `CREATE SCHEMA public;` cần đi kèm `GRANT ALL ON SCHEMA public TO ...` (hoặc ghi rõ yêu cầu chạy restore bằng role sở hữu DB rồi cấp lại quyền cho `chat_app`).
- **Khuyến nghị (`WP-05`)**: Cập nhật `rollback-plan.md` khớp 1:1 với script và bổ sung hướng dẫn phân quyền schema `public` rõ ràng.

### 🟡 `MED-G3-02` — Ánh Xạ `sqlx::Error::PoolTimedOut` Sang `503 SERVICE_UNAVAILABLE` (`OBS-P1-003`)
- **Bằng chứng**: Trong [error.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/error.rs#L173-L186) và các repository dùng `.map_err(|err| AppError::Storage(Box::new(err)))`, lỗi hết thời gian chờ mượn kết nối từ pool 20 kết nối (`PoolTimedOut` sau `3s`) bị xếp chung vào `500 INTERNAL` thay vì `503 SERVICE_UNAVAILABLE`.
- **Khuyến nghị (`WP-01`)**: Bổ sung hàm chuyển đổi `AppError::from_sqlx(err)` ánh xạ `sqlx::Error::PoolTimedOut` sang `AppError::ServiceUnavailable` (`503`) để client tự động retry có backoff thay vì báo lỗi hệ thống không xác định.

### 🟡 `MED-G3-03` — Chủ Động Phát Khung Keepalive `Ping` Từ Phía Client WebSocket
- **Bằng chứng**: [io_loop.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/transport/ws_client/io_loop.rs#L38-L51) trả lời đầy đủ khung `Ping` do server gửi xuống, nhưng chưa sử dụng giá trị `heartbeat_interval_secs` (`45s`) trong `ServerHello` để tự phát `Ping` hoặc đặt watchdog đọc phía client nhằm phát hiện sớm kết nối TCP "nửa đóng" (half-open) khi đi qua NAT di động.
- **Khuyến nghị (`WP-07`)**: Bổ sung `tokio::time::interval` theo `heartbeat_interval_secs` trong `run_ws_io_loop` để gửi `Ping` (hoặc kiểm tra thời điểm nhận frame cuối cùng `<= 2 * heartbeat_interval_secs`) giúp kích hoạt kết nối lại nhanh hơn.

### 🔵 `LOW-G3-01` — Thẩm Định Độc Lập Các Mục `BUG-P1-001..003` & `OBS-P1-001..004` Của QA Round 2
- **`BUG-P1-001` (Restore PG18), `BUG-P1-002` (FTS5 `ORDER BY fts_messages.rowid DESC`), `BUG-P1-003` (Alert Webhook khi lỗi backup)**: Đã rà soát mã nguồn và chạy kiểm chứng độc lập — **cả 3 bản vá đều chính xác, an toàn và giải quyết tận gốc nguyên nhân** (chỉ cần cập nhật lại tài liệu `rollback-plan.md` theo `MED-G3-01`).
- **`OBS-P1-001` (Crate `rsa 0.9.10` gián tiếp qua `jsonwebtoken 11.1.0`)**: **Xác nhận Non-Blocking**. `Ed25519JwtCodec` trong `server/common/src/security.rs` khóa cứng `Algorithm::EdDSA` và từ chối mọi thuật toán khác (đã có unit test chống tấn công đổi thuật toán); nhánh mã RSA hoàn toàn không thể chạm tới ở runtime.
- **`OBS-P1-002` (Feature `encrypted-db` là stub chờ Phase 4)**: **Xác nhận Non-Blocking & đúng quyết định kiến trúc `G1-D4`** (đã kiểm chứng thêm crate `keyring 4.2.0` với feature `v1` khởi tạo đúng Windows Credential Manager, macOS Keychain và Linux Secret Service `zbus`/`crypto-rust` thuần Rust không kéo OpenSSL).
- **`OBS-P1-004` (Truy vấn tuần tự trong `handle_send_message`)**: Độ trễ tuần tự trên loopback PostgreSQL (`< 1 ms`) không gây nghẽn ở quy mô Giai đoạn 1, nhưng lưu ý khi sửa `HRK-G3-01` cần gộp kiểm tra `media_objects` gọn nhẹ chỉ khi `input.media_id.is_some()` để không phát sinh thêm query cho tin nhắn văn bản thông thường (`TEXT`).

---

## 5. ⚖️ Strategic Trade-offs / Điểm Người Dùng Cần Lưu Ý Khi Duyệt Gate 3 Giai Đoạn 1

Ngay cả sau khi đội ngũ kỹ thuật hoàn tất sửa triệt để 06 lỗi `Blocker` / `High Risk` nêu trên, Người dùng (Product Sponsor) cần nắm rõ **05 sự đánh đổi chiến lược có chủ đích** của kiến trúc Giai đoạn 1 trước khi phê duyệt đưa vào vận hành:

1. **Đánh đổi Local-First & Vòng đời lưu trữ ngắn hạn trên Server (`A2` — TTL 7–30 ngày trên VPS 2 GB)**:
   - Để vận hành bền vững trên 1 VPS 2 GB RAM / 40 GB SSD với chi phí tối thiểu, Server chỉ đóng vai trò trạm trung chuyển tạm thời (mặc định xóa các phân vùng tin nhắn & tệp đính kèm quá `14` ngày, và bản sao lưu hàng ngày chỉ chứa Tầng Dữ Liệu Bền Vững như tài khoản/danh sách phòng/thành viên).
   - **Hệ quả thực tế đối với người dùng**: Các thiết bị đã từng mở và đồng bộ sẽ giữ lại lịch sử tin nhắn **vô thời hạn** trên SQLite cục bộ. Ngược lại, một **thiết bị mới đăng nhập lần đầu** (hoặc sau khi khôi phục thảm họa Server kích hoạt `TIMELINE_EPOCH_RESET`) sẽ chỉ tải về được các tin nhắn nằm trong cửa sổ TTL còn lưu trên Server, kèm theo dải phân cách minh bạch trên giao diện (*"Một số tin nhắn cũ không còn lưu trên máy chủ"*).
2. **Mức độ bảo vệ dữ liệu lưu trữ cục bộ ở Giai đoạn 1 (`G1-D4` — OS Sandbox vs. SQLCipher/E2EE ở Giai đoạn 4)**:
   - Ở Giai đoạn 1, khóa phiên (`Refresh Token`) đã được cất trong két sắt phần cứng/hệ điều hành (Windows Credential Manager, macOS/iOS Keychain, Android Keystore, Linux Secret Service + xóa sạch RAM bằng `zeroize`), nhưng tệp cơ sở dữ liệu `chat_core.db` và bộ đệm tệp `media_cache` đang lưu ở dạng SQLite chuẩn bên trong thư mục riêng tư của ứng dụng (dựa vào phân quyền người dùng của OS và mã hóa ổ đĩa BitLocker/FileVault/FBE). Tính năng mã hóa cơ sở dữ liệu bằng SQLCipher (`encrypted-db`) và Mã hóa đầu-cuối (E2EE) nằm ở **Giai đoạn 4** theo đúng lộ trình đã duyệt.
   - Riêng trên môi trường **Linux không cài dịch vụ Keyring** (ví dụ bản distro tối giản/headless), ứng dụng tự động chuyển sang chế độ chỉ giữ phiên trên RAM (hiển thị biểu ngữ cảnh báo trong Cài đặt và yêu cầu đăng nhập lại sau khi đóng ứng dụng).
3. **Quy trình đặt lại mật khẩu không qua Email công cộng (`US-003` & `US-042` — Chi phí hạ tầng $0)**:
   - Hệ thống chủ động không tích hợp dịch vụ gửi email bên thứ ba (SendGrid/SES/SMTP) ở Giai đoạn 1 nhằm giữ chi phí vận hành bằng $0 và tránh rủi ro lộ địa chỉ/rơi vào hộp thư rác. Khi người dùng quên mật khẩu, quản trị viên hệ thống sử dụng công cụ nội bộ `chat-admin-cli reset-password-token <user_id>` trực tiếp trên máy chủ để cấp mã khôi phục dùng một lần (hết hạn sau 15 phút) cho người dùng.
4. **Chế độ đăng ký mặc định Khóa Công Khai (`ALLOW_PUBLIC_SIGNUP=false`)**:
   - Nhằm bảo vệ CPU (Argon2id) và dung lượng VPS 2 GB khỏi bot đăng ký hàng loạt trên Internet, đăng ký tự do được tắt theo mặc định. Người dùng mới tham gia thông qua mã mời (`Invite Code` tạo bởi quản trị viên/thành viên), hoặc quản trị viên chủ động bật `ALLOW_PUBLIC_SIGNUP=true` trong tệp cấu hình môi trường khi triển khai nội bộ.
5. **Giới hạn mở rộng ngang của kiến trúc Single-Node Modular Monolith (`A1`, `G2-D2`)**:
   - Bộ điều phối sự kiện nội bộ (`InProcessBroker`) và bộ nhớ đệm thu hồi phiên tức thì (`moka`) nằm chung trong một tiến trình `chat-gateway` duy nhất để đạt độ trễ dưới mili-giây và không tốn RAM nuôi Redis. Kiến trúc này phục vụ tối ưu cho 1 máy chủ VPS (`<= 2,000` kết nối đồng thời), nhưng nếu tương lai muốn chạy song song nhiều máy chủ `chat-gateway` phía sau bộ cân bằng tải, hệ thống sẽ cần gắn thêm adapter broker phân tán (qua trait `MessageBroker` đã thiết kế sẵn).

---

## 6. Điều Kiện Mở Khóa Cổng Kiểm Duyệt Số 3 (Exit Checklist Cho Vòng Sửa Lỗi)

Báo cáo này trả về trạng thái **`[REVISION REQUIRED]`**. Để chuyển sang **`[APPROVED FOR GATE]`**, đội ngũ thực thi cần hoàn tất và được QA + Critic tái xác nhận 06 hạng mục bắt buộc sau:

- [ ] **`BLK-G3-01` (`WP-10`)**: Nối hoàn chỉnh `ensureFrbInitialized()`, `initCoreSdk(...)`, `buildFrbChatCoreSdkOverride(...)`, callback lưu trữ secret di động và `WidgetsBindingObserver` vào luồng khởi chạy thật của `client/lib/main.dart`; có test kiểm chứng luồng bootstrap không crash.
- [ ] **`BLK-G3-02` (`WP-08` + `WP-10`)**: Bổ sung khôi phục phiên cục bộ từ SQLite trên cold-start (mở thẳng giao diện Local-First ngay cả khi offline `<= 50 ms`) và tự động refresh JWT + mở kết nối WebSocket chạy nền khi online.
- [ ] **`HRK-G3-01` (`WP-09` + `WP-04` + `WP-06`)**: Xác thực chặt chẽ quyền sở hữu, phòng hội thoại, phạm vi `MESSAGE` và trạng thái `READY` của `media_id` khi xử lý `SendMessage`; điền đầy đủ `MediaMetadata` cho bản tin `MessageDeliver` trực tuyến; bổ sung `AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE'` vào các câu `LEFT JOIN media_objects`.
- [ ] **`HRK-G3-02` (`WP-07` + `WP-08`)**: Hiện thực vòng lặp tự động kết nối lại WebSocket với `ExponentialBackoff` (`500ms -> 30s ±30%`), tôn trọng `reconnect_delay_ms` khi `ServerDraining`, thực thi `FetchDeltaRange` ngay khi `apply_live_message` phát hiện `GapDetected`, xử lý `ConversationEvent` / `UserBlockSyncEvent` trực tuyến và đóng WS khi xuống Background trên mobile.
- [ ] **`HRK-G3-03` (`WP-09` + `WP-06` + `WP-05`)**: Sửa `ConfigReloadProvider` đọc lại tệp `.env` thực tế trên đĩa khi nhận `SIGHUP` / `config-reload`; thay `NoopDiskUsageProbe` bằng bộ đo dung lượng phân vùng thực tế cho `LocalFsStorage`; tách riêng bucket rate-limit gửi tin nhắn WebSocket đúng ngưỡng `30 msg / 10s (burst 15)`.
- [ ] **`HRK-G3-04` (`WP-05` + `WP-11`)**: Chạy lại kiểm thử tải `2,000` kết nối WebSocket **đã xác thực `ClientHello -> ServerHello` thật** kèm lưu lượng `SendMessage -> SendMessageAck` (`100–200 msg/s`) ghi nhận số liệu thực; bổ sung cấu hình Android NDK C compiler + job integration test PostgreSQL 18 + kiểm tra FRB drift vào `.github/workflows/ci.yml`; xử lý lệch địa chỉ upstream Nginx trong chế độ Docker Compose `--profile app`.
