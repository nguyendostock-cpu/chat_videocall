# Báo Cáo Kiểm Định Độc Lập Toàn Diện — Giai Đoạn 2 (`phase-2-qa-report.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Giai đoạn**: Giai đoạn 2 (`GĐ2` — 10 User Stories, 52 SP: `US-006`, `US-017`..`US-024`, `US-037` + đóng `LOW-G3-R2-01`)
- **Gói công việc**: `WP-20` / Wave 4B — Kiểm định Độc lập Toàn diện Giai đoạn 2 & Load Test VPS 2 GB
- **Người thực hiện**: `qa-wp20` (`agile-qa` — Senior QA Automation & AppSec Engineer)
- **Đầu vào kiểm toán bảo mật**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-19` / Wave 4A đạt **`[SECURITY PASS]`**, `0` Critical/High)
- **Ngày hoàn thành**: 2026-11-23
- **PHÁN QUYẾT CUỐI CÙNG**: **`[FAIL - CẦN SỬA LỖI]`**

---

## 1. Tóm Tắt Điều Hành (Executive Summary)

Thực hiện kiểm định độc lập toàn diện Giai đoạn 2 trên đầy đủ **4 Nhóm Kiểm Chứng Bắt Buộc** với dịch vụ sống (**PostgreSQL 18.7**, **MinIO/Silo S3**, **Nginx 1.30.7 L4 SNI + L7**, **`coturn` 4.6.3**, **Rust 1.94**, **Flutter 3.41.5 / FRB v2**):

1. **Những trụ cột đã đạt xuất sắc (`100% PASS`)**:
   - **Phân tích Tĩnh, Kiến trúc & Cross-Compile**: `0` thay đổi trên 5 nhóm tệp khóa cứng (`proto/v1`, `server/migrations`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`); `cargo fmt`, Strict Clippy (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`), `SQLX_OFFLINE=true cargo check`, 5 cổng VSA/FSD (`check-dependency-policy.{ps1,sh}`), cross-compile Windows MSVC + Linux GNU, FRB v2 codegen (`0` drift), `dart format` (`100` files), `flutter analyze --fatal-infos --fatal-warnings`, và chuẩn `100% LF` (`CR = 0`) đều xanh tuyệt đối.
   - **Toàn bộ Unit, Benchmark & Live Integration Tests**: **`348/348` bài kiểm thử tự động PASS `100%`** (`259` Rust unit tests + `30` Rust integration/benchmark/battery-proxy tests trên PG18 & MinIO thật + `59` Flutter tests). FTS5 `vi_norm` 100k tin đạt **`P50 = 3,036 ms`, `P95 = 14,944 ms`** (`cold_start = 21,31 ms`); `mobile_battery_proxy_test` chứng minh **`0` khung mạng trong 30s chạy nền mobile** + giữ kết nối khi đang gọi P2P.
   - **Đo Tải Hỗn Hợp VPS 2 GB GĐ2 & Zero-PII Logs**: Trên bản `--release` (`DB_MAX_CONNECTIONS=20`), hệ thống chịu tải đồng thời **`2.000` WS xác thực Ed25519 JWT + `150 msg/s` (`2.961/2.961` ACK = `100%`, `error_frames = 0`) + `30/30` cuộc gọi 1-1 P2P hoàn tất trọn vòng đời signaling (`CALL_EVENT = 30`, `setup_p95 = 867,15 ms <= 1.500 ms`)**, STUN/TURN HMAC-SHA1 trên `coturn:3478` cấp phát thành công và chặn cứng SSRF `403` cho cả `127.0.0.1` lẫn `10.0.0.1`. Tổng Peak RSS cụm cốt lõi (`chat-gateway` `391,16 MiB` + `postgres` `165,90 MiB` + `nginx` `26,41 MiB` + `coturn` `14,43 MiB`) chỉ chiếm **`597,90 MiB` (`~626,9 MB <= 1.400 MB`)**, quét `5.183` dòng JSON log (gồm `210` dòng debug signaling) ghi nhận **`0,00%` rò rỉ PII/bí mật**.
   - **Đóng hạng mục tồn đọng GĐ1**: Đã xác minh đóng **`LOW-G3-R2-01`** (`PlatformStorageChannel.kt` cấp `context.filesDir` qua `chat.videocall/platform_storage` khớp 1:1 với `platform_storage_paths.dart`).

2. **Lý do trả phán quyết `[FAIL - CẦN SỬA LỖI]` (`4` lỗi thực tế được phát hiện bởi kiểm thử hộp đen & đối soát xuyên lớp)**:
   - **`BUG-P2-001` (`[Sev-1 / Blocker]` — Hạ tầng `WP-17` / `agile-devops`)**: Container `coturn` (`uid=65534(nobody)`) không đọc được `/etc/coturn/certs/privkey.pem` (`0600 root:root` tạo bởi container `nginx`), nên không khởi chạy listener TLS `:5349`, làm gãy hoàn toàn luồng vượt tường lửa `turns:turn.example.com:443?transport=tcp` qua Nginx L4 SNI `127.0.0.1:9443 -> coturn:5349` (`ConnectionResetError` / Nginx `111: Connection refused`). Đồng thời `deployment-checklist.md` dùng symlink trực tiếp tới `/etc/letsencrypt/live/.../privkey.pem` (vốn nằm trong `archive/` `0700 root:root`).
   - **`BUG-P2-002` (`[Sev-1 / Blocker]` — Client `WP-18a` ↔ `WP-18b` / `agile-developer`)**: Lệch hoàn toàn hợp đồng `MethodChannel('chat.videocall/webrtc_media')` — Dart gọi 10 phương thức WebRTC/media (`createOffer`, `createAnswer`, `setRemoteDescription`, `addIceCandidate`, `setMicMuted`, `setCameraEnabled`, `switchCamera`, `setAudioRoute`, `createIceRestartOffer`, `disposeSession`), nhưng cả 5 OS native chỉ cài đặt `createRendererTexture` và `disposeRendererTexture` (trả `NotImplemented` cho cả 10 lệnh trên).
   - **`BUG-P2-003` (`[Sev-1 / Blocker]` — iOS `WP-18a` ↔ `WP-18b` / `agile-developer`)**: `CallKitBridge.dart` gọi `'reportCallConnected'` và `'reportOutgoingCall'` trong khi `PushKitCallBridge.swift` chỉ xử lý `'markCallConnected'` và `'startOutgoingCall'`, khiến bộ đếm `startConnectWatchdog` 10 giây trên iOS luôn nổ và ngắt cưỡng bức mọi cuộc gọi sau 10s đàm thoại; đồng thời Swift phát sự kiện trên `EventChannel('chat.videocall/callkit_events')` nhưng Dart lại chờ trên `MethodChannel('chat.videocall/callkit')`.
   - **`BUG-P2-004` (`[Sev-2 / Major]` — Android & Desktop `WP-18a` ↔ `WP-18b` / `agile-developer`)**: `AndroidCallBridge.dart` gọi `'hasPostNotificationsPermission'` lệch với `'hasNotificationPermission'` trong `AndroidCallChannel.kt` (khiến `PermissionHealthWizardCard` luôn báo thiếu quyền thông báo trên thiết bị thật), và chưa có subscriber bên Dart cho `EventChannel('chat.videocall/android_call_events')` lẫn `EventChannel('chat.videocall/desktop_notify_events')`.

---

## 2. Kết Quả Thực Thi Nhóm (1) & Nhóm (2) — Tĩnh, Kiến Trúc, Cross-Compile & Bộ Test Tự Động

| Hạng Mục Kiểm Chứng | Lệnh Thực Thi Thực Tế | Kết Quả | Số Liệu Chi Tiết |
| :--- | :--- | :---: | :--- |
| **Khóa 5 nhóm tệp hợp đồng** | `git diff --name-only 805c590..HEAD -- proto/v1 server/migrations Cargo.toml Cargo.lock client/pubspec.yaml` | **PASS** | **`0` tệp thay đổi**. |
| **Kiến trúc 5 cổng VSA/FSD & `100% LF`** | `check-dependency-policy.ps1` (Win) + `bash check-dependency-policy.sh` (Linux) + quét `CR` | **PASS** | **`0` vi phạm** trên cả 5 cổng `[Arch 1/5]`..`[Arch 5/5]`; `CR = 0` trên toàn bộ tệp tạo/sửa. |
| **Rust Format, Strict Clippy & Offline SQLx** | `cargo fmt --check` + `cargo clippy ... -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` + `SQLX_OFFLINE=true cargo check --workspace --all-targets` | **PASS** | **`0` warnings, `0` errors**; `SQLX_OFFLINE=true` hoàn tất trong `11,34s`. |
| **Cross-Compile 5-OS Gate (Win + Linux)** | `scripts/ci-cross-compile-5os.ps1` + `bash scripts/ci-cross-compile-5os.sh x86_64-unknown-linux-gnu` | **PASS** | Windows MSVC: `11,95s`; Linux GNU: `1m 44s`. |
| **FRB v2 Codegen, Dart Format, Analyze & Flutter Test** | Docker `chat-flutter-sdk:local`: `flutter_rust_bridge_codegen generate` + `dart format` + `flutter analyze --fatal-infos --fatal-warnings` + `flutter test` | **PASS** | **`0` dòng drift codegen**; `100` tệp Dart đúng format; `No issues found!`; **`59/59` bài `flutter test` PASS** (gồm [phase2_call_and_lifecycle_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase2_call_and_lifecycle_e2e_test.dart)). |
| **Rust Unit & Doc Tests (6 Crates)** | `cargo test --workspace --lib --bins` + `cargo test --workspace --doc` | **PASS** | **`259/259` passed (`100%`)**: `chat-admin-cli` (`3`), `chat-common` (`21`), `chat-gateway` (`117`), `chat-proto` (`2`), `chat-sync-engine` (`31`), `core-sdk` (`85`); Doc-tests: `0` lỗi. |
| **`core-sdk` Benchmark 100k, Tombstone & Battery Proxy** | `sync_epoch_and_tombstone_test` + `--release fts_100k_benchmark_test` + `mobile_battery_proxy_test` | **PASS** | **`5/5` passed**: `sync_epoch_and_tombstone` (`2/2`); `fts_100k` (`cold_start = 21,31 ms`, **`P50 = 3,036 ms`, `P95 = 14,944 ms`, `P99 = 16,110 ms`**); `mobile_battery_proxy` (`2/2`, `50,16s`). |
| **`chat-sync-engine` Live PG 18.7 Tests** | `TEST_REQUIRE_LIVE_DB=1 cargo test -p chat-sync-engine --tests` | **PASS** | **`4/4` passed**: `partition_ttl_and_idempotency_test` (`3/3`, `3,26s`), `ttl_drop_and_tombstone_test` (`1/1`, `1,32s`). |
| **`chat-gateway` Live PG 18.7 + MinIO Tests (12 bộ GĐ1 + GĐ2 + AppSec)** | `TEST_REQUIRE_LIVE_DB=1 cargo test -p chat-gateway --tests -- --test-threads=1` | **PASS** | **`22/22` passed (`100%`)**: `auth_test` (`1`), `calls_and_turn_test` (`2`), `conversations_test` (`2`), `load_and_drain_test` (`2`: `ack_p50=55,75 ms`, `ack_p95=108,78 ms`, `0,00%` drain loss), `media_security_and_zero_pii_test` (`1`), `media_test` (`2`), `ops_test` (`1`), `phase2_appsec_abuse_test` (`4`), `push_and_signaling_test` (`1`), `security_and_quota_test` (`3`), `store_safety_test` (`2`), `sync_test` (`1`). |

---

## 3. Kết Quả Thực Thi Nhóm (3) — Load Test VPS 2 GB GĐ2 (`2.000 WS + 150 msg/s + 30 P2P Calls + coturn`)

> [!IMPORTANT]
> **Môi trường đo thực tế**: `chat-gateway.exe` (`--release`, `DB_MAX_CONNECTIONS=20`, `TURN_SHARED_SECRET=CHANGE_ME_TURN_HMAC_SECRET`, `RUST_LOG=info,chat_gateway::signaling=debug`) chạy native trên Windows 11 kết nối cụm Docker Desktop WSL2 (`postgres:18.7-alpine`, `nginx:1.30.7-alpine`, `coturn:4.6.3-alpine`, `pgsty/silo`) qua công cụ mới [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) (`391` dòng, Python 3 `asyncio` thuần).

### 3.1. Bảng Đối Chiếu Số Liệu Đo Tải & Ngân Sách RAM VPS 2 GB

| Hạng Mục / Chỉ Số SLO Giai Đoạn 2 | Ngưỡng Mục Tiêu (SLO) | Kết Quả Đo Thực Tế (`WP-20`) | Đánh Giá |
| :--- | :--- | :--- | :---: |
| **Kết nối & Xác thực đồng thời WebSocket Ed25519 JWT** | `2.000 / 2.000` kết nối | `connected = 2000`, **`authenticated = 2000`**, `/metrics` đỉnh `ws_active_connections = 2000` | **PASS** |
| **Thông lượng Chat Nhóm dưới tải hỗn hợp (`150 msg/s`, `20s`)** | `acks == frames_sent`, `error_frames = 0` | **`frames_sent = 2961`, `acks_received = 2961` (`100,00%`)**, PG `messages(TEXT) = 2961`, **`error_frames = 0`**, `close_1008 = 0`, `early_closes = 0` | **PASS** |
| **Độ trễ Chat RTT dưới tải hỗn hợp (`7.500` gói fanout/s + 30 Calls + WSL2 `ext4.vhdx`)** | Không nghẽn `PgPool(20)`, `0` `SERVICE_UNAVAILABLE` | `p50 = 247,86 ms`, `p95 = 731,48 ms`, `p99 = 1.091,19 ms`, `max = 1.327,63 ms` (`0` lỗi pool) | **PASS** |
| **30 Cuộc gọi 1-1 P2P Đồng thời (`60` user tạo phòng `DIRECT` + `ice-servers` + Signaling)** | `30/30` hoàn tất `Invite -> Ringing -> Answer -> ICE -> MediaUpdate -> Hangup`, `setup_p95 <= 1.500 ms` | `ice_http_ok = 31`, **`invited = 30`, `ringing = 30`, `answered = 30`, `ice_relayed = 60`, `media_updates = 30`, `hungup = 30`, `failures = 0`**, **`setup_p95_ms = 867,15 ms`**, PG `conversations(DIRECT) = 30`, **`messages(CALL_EVENT) = 30`** | **PASS** |
| **RAM `chat-gateway.exe` (`--release`) ở đỉnh tải GĐ2** | Peak RSS `<= 420 MiB`, giải phóng sạch về `0` WS khi đóng | Idle: `19,89 MiB` WS (`2,79 MiB` Priv) → **Đỉnh: `391,16 MiB` Working Set (`375,29 MiB` Private `<= 420 MiB`)**; sau khi đóng: `ws_active_connections = 0`, `ws_global_send_buffer_bytes = 0` | **PASS** |
| **RAM `coturn` (`coturn:4.6.3-alpine`) & Cấu hình [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf)** | Peak RSS `<= 150 MB`; `use-auth-secret`, `max-bps=3000000`, `total-quota=120` | **`14,43 MiB / 150 MiB`** (`0,08%` CPU); cấu hình thực tế khớp chuẩn: `use-auth-secret`, `max-bps=3000000`, `user-quota=12`, `total-quota=120`, `stale-nonce=600`, `no-multicast-peers`, `no-loopback-peers` | **PASS** |
| **Tổng Peak RSS Toàn Cụm Dịch Vụ trên Ngân sách VPS 2 GB** | Tổng cụm `<= 1.400 MB` | `chat-gateway` (`391,16 MiB`) + `postgres:18.7` (`165,90 MiB`) + `nginx:1.30.7` (`26,41 MiB`) + `coturn:4.6.3` (`14,43 MiB`) = **`597,90 MiB` (`~626,9 MB <= 1.400 MB`, dư `55,2%` ngân sách)** *(cộng cả `minio` local `107,60 MiB` = `705,50 MiB`)* | **PASS** |
| **STUN Binding, TURN Allocate HMAC-SHA1 `:3478` & Anti-SSRF `denied-peer-ip`** | Cấp phát relay thật trên `:3478`; từ chối `403` tới `127.0.0.1` & `10.0.0.1` | `udp_stun = True`, **`udp_alloc = True` (`172.19.0.5:56873`)**, `tcp_stun = True`, **`udp_ssrf_403(127.0.0.1 = True, 10.0.0.1 = True)`** | **PASS** |
| **TURN-TLS 443 L4 SNI (`127.0.0.1:9443` `SNI=turn.example.com` -> `coturn:5349`)** | Bắt tay TLS SNI & cấp phát TURN qua cổng `443` thông suốt | **`FAIL`**: `tls_sni_stun = False`, `ConnectionResetError` (Nginx stream báo `connect() failed (111: Connection refused) ... upstream: "172.19.0.5:5349"` do `coturn` không đọc được `privkey.pem` `0600 root:root`) | **FAIL** (`BUG-P2-001`) |
| **Kiểm toán Zero-PII trên JSON Log Thực Tế Dưới Tải** | `0%` lộ HMAC secret, SDP, ICE IP, JWT, mật khẩu, email | Quét **`5.183` dòng log JSON** (gồm **`210` dòng `chat_gateway::signaling` mức `DEBUG`**): `0` xuất hiện cho cả 7 mẫu nhạy cảm (`CHANGE_ME_TURN_HMAC_SECRET`, `CHANGE_ME_LOCAL_DEV_PASSWORD`, `P2P_LOAD_OFFER_PII_SENTINEL`, `P2P_LOAD_ANSWER_PII_SENTINEL`, `P2P_LOAD_ICE_PII_SENTINEL`, `@loadtest.invalid`, `eyJ`) | **PASS** |
| **Vệ sinh hậu kiểm (Process, Tệp tạm & PostgreSQL Temp DBs)** | `0` tiến trình / tệp tạm / DB tạm sót lại | `remaining_gateway_procs = 0`; đã xóa toàn bộ tệp token/log tạm; đã `DROP DATABASE ... WITH (FORCE)` sạch cả `chat_videocall_qa_wp20_int` và `chat_videocall_qa_wp20_load` (chỉ còn `chat_videocall` & `postgres`) | **PASS** |

---

## 4. Kết Quả Thực Thi Nhóm (4) — Đối Soát Native 5-OS, Store Safety & Quy Trình Đo Pin 24h

### 4.1. Bảng Đối Soát Chi Tiết Mã Native 5 Hệ Điều Hành & Store Compliance

| Hạng mục / Story | Thành phần đã đạt chuẩn (`VERIFIED`) | Khiếm khuyết phát hiện cần khắc phục (`OPEN BUGS`) |
| :--- | :--- | :--- |
| **`LOW-G3-R2-01` (Private Storage 5 OS)** | [PlatformStorageChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/PlatformStorageChannel.kt) (`context.filesDir`), iOS/macOS (`Application Support` + `isExcludedFromBackup = true`), Linux (`g_get_user_data_dir()` `0700`), Windows (`FOLDERID_LocalAppData`) khớp 1:1 `chat.videocall/platform_storage` (`getAppFilesDir`) với [platform_storage_paths.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/platform_storage_paths.dart). | **Không có (`VERIFIED / CLOSED`)**. |
| **`US-006` (Store Safety: Report & Delete Account)** | Backend `POST /api/v1/reports` (GCRA `10/h`, chống tự báo cáo) & `POST /api/v1/users/me/delete` (xác thực mật khẩu, chuyển nguyên tử `OWNER`, thu hồi mọi thiết bị, ẩn danh hóa `"Người dùng đã xóa"`, giải phóng PII) + UI [report_abuse_dialog.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/safety/report_abuse_dialog.dart) & [delete_account_dialog.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/safety/delete_account_dialog.dart) hoạt động đồng bộ 100%. | **Không có (`PASS`)**. |
| **`US-018`, `US-019` (WebRTC Media & 0-Copy Texture 5 OS)** | Rust `call_fsm` kiểm soát tốt Opus 20ms/DTX/FEC/RED, VP9/H.264, Audio-First BWE Fallback (5s/10s), ICE cache 80% TTL; cả 5 OS native đã đăng ký `FlutterTexture` 0-copy (`SurfaceTexture`, `CVPixelBuffer`, `FlPixelBufferTexture`, `FlutterDesktopPixelBuffer`). | **`BUG-P2-002` (`Sev-1`)**: `WebRtcMediaBridge.dart` gọi 10 method WebRTC/media không tồn tại ở cả 5 OS native (`NotImplemented`), rơi về SDP giả `127.0.0.1` và chưa gọi `createRendererTexture`/`disposeRendererTexture`. |
| **`US-020`, `US-021` (iOS PushKit + CallKit + 10s Watchdog)** | [Info.plist](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/Info.plist) khai báo đủ `UIBackgroundModes` (`voip`, `audio`, `remote-notification`) + quyền Mic/Cam; `PushKitCallBridge.swift` gọi `provider.reportNewIncomingCall` đồng bộ ngay trong callback PushKit; Server gửi APNs VoIP Zero-PII và tôn trọng `user_blocks`. | **`BUG-P2-003` (`Sev-1`)**: Dart gọi `'reportCallConnected'`/`'reportOutgoingCall'` lệch với `'markCallConnected'`/`'startOutgoingCall'` bên Swift (làm nổ watchdog 10s ngắt mọi cuộc gọi sau 10s); Swift phát trên `EventChannel('chat.videocall/callkit_events')` nhưng Dart chờ trên `MethodChannel('chat.videocall/callkit')`. |
| **`US-022` (Android 14+ FGS, Telecom, Full-Screen Intent & Wizard)** | [AndroidManifest.xml](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/AndroidManifest.xml) khai báo chuẩn `FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_CAMERA`, `USE_FULL_SCREEN_INTENT`, `MANAGE_OWN_CALLS`; `CallForegroundService.kt` truyền động kiểu FGS theo trạng thái Mic/Cam trên API 34+. | **`BUG-P2-004` (`Sev-2`)**: `AndroidCallBridge.dart` gọi `'hasPostNotificationsPermission'` lệch với `'hasNotificationPermission'` của `AndroidCallChannel.kt`; chưa subscribe `EventChannel('chat.videocall/android_call_events')`. |
| **`US-023` (Desktop Native Notifications Win/macOS/Linux)** | macOS `UNUserNotificationCenter` (`.timeSensitive`), Linux D-Bus `org.freedesktop.Notifications` + Wayland `XDG_ACTIVATION_TOKEN` + urgency fallback khi thiếu daemon, Windows `Shell_NotifyIconW` + `FlashWindowEx`; Dart `shouldNotify` chặn chuẩn DND & phòng active foreground; [Release.entitlements](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/Release.entitlements) & [runner.exe.manifest](file:///D:/Project/Idea/chat_videocall/client/windows/runner/runner.exe.manifest) đầy đủ. | **`BUG-P2-004` (`Sev-2`)**: Chưa có subscriber bên Dart lắng nghe `EventChannel('chat.videocall/desktop_notify_events')` để xử lý sự kiện `call_accepted`, `call_declined`, `notification_clicked`. |

### 4.2. Hướng Dẫn Release Gate Đo Pin 24h Trên Thiết Bị Thật (`US-024` AC#2b)

Bên cạnh bài kiểm thử tự động [mobile_battery_proxy_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/mobile_battery_proxy_test.rs) đã chứng minh **`0` khung mạng & `0` timer đánh thức radio trong suốt 30 giây chạy nền**, trước khi phát hành bản Store thương mại (Release Gate), kỹ sư QA/Release thực hiện quy trình đo kiểm thực địa 24 giờ trên thiết bị vật lý như sau:
1. **Chuẩn bị thiết bị chuẩn**: 01 iPhone (iOS 17+, bật PushKit/APNs thật) và 01 điện thoại Android 14+ (Pixel/Samsung/Xiaomi, cài bản `--release` APK/IPA, đăng nhập sẵn 1 tài khoản đang tham gia 10 phòng chat có lưu lượng nền ~50 tin/ngày và 2 cuộc gọi thử nghiệm).
2. **Đặt mốc đo sạch**:
   - **Android**: Sạc đầy 100%, chạy `adb shell dumpsys batterystats --reset`, rút cáp, khóa màn hình để thiết bị đi vào Doze Mode tự nhiên trong 24 giờ (chỉ mở sáng màn hình 2 lần để nhận cuộc gọi thử).
   - **iOS**: Sạc đầy 100%, bật ghi log năng lượng trong *Settings → Developer → Logging → Power* (hoặc Xcode Organizer / MetricKit `MXBatteryMetric`), để chạy nền 24 giờ qua 4G/Wi-Fi.
3. **Thu thập & Tiêu chí nghiệm thu cứng (`PASS` Gate)**:
   - **Android**: Xuất `adb bugreport` → phân tích bằng Battery Historian / `dumpsys batterystats com.chatvideocall.client`: xác nhận **`Computed power use <= 2,0%` tổng dung lượng pin / 24h**, `WakeLock` ngoài thời gian đàm thoại = `0s`, `Mobile radio wakeup` từ tiến trình nền khi không có FCM push = `0`.
   - **iOS**: Kiểm tra *Settings → Battery (24 Hours)* và `MXAppRunTimeMetric.backgroundTime`: xác nhận **mức tiêu hao nền `< 2,0%` / 24h** và không phát sinh cảnh báo CPU wakeups vượt ngưỡng của iOS watchdog.

---

## 5. Kết Luận & Điều Kiện Tái Kiểm Định Đóng Cổng `WP-20`

Căn cứ nguyên tắc độc lập và tiêu chí chất lượng không khoan nhượng của `agile-qa`, gói công việc `WP-20` kết luận phán quyết: **`[FAIL - CẦN SỬA LỖI]`**.

### Lộ trình khắc phục đề xuất để tái kiểm định nhanh (`Wave 4B.1`):
1. **`agile-devops` (`BUG-P2-001`)**:
   - Trong [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml), đảm bảo chứng chỉ tự ký sinh ra trong volume `nginx_certs` cấp quyền đọc hợp lệ cho container `coturn` (hoặc đồng bộ group/quyền `0644`/`0640` với gid của `coturn`) và bổ sung kiểm tra cổng TLS `:5349` vào `healthcheck` của `coturn`.
   - Trong [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md), thay `ln -sf` trực tiếp vào `/etc/letsencrypt/live/...` bằng Certbot `--deploy-hook` dùng `install -m 0640 -o root -g turnserver` sao chép `fullchain.pem` & `privkey.pem` sang `/etc/coturn/certs/` rồi reload `coturn`.
2. **`agile-developer` (`BUG-P2-002`, `BUG-P2-003`, `BUG-P2-004`)**:
   - Thống nhất 100% hợp đồng kênh `chat.videocall/webrtc_media` giữa [webrtc_media_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/webrtc_media_bridge.dart) và 5 OS native (bao gồm cấp phát/giải phóng `Texture` ID thực tế qua `createRendererTexture`/`disposeRendererTexture` và xử lý phiên SDP/ICE/media controls).
   - Đồng bộ [callkit_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/callkit_bridge.dart) với [PushKitCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/PushKitCallBridge.swift) (`markCallConnected`, `startOutgoingCall`, và subscribe `EventChannel('chat.videocall/callkit_events')`).
   - Đồng bộ [android_call_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/android_call_bridge.dart) (`hasNotificationPermission` + subscribe `EventChannel('chat.videocall/android_call_events')`) và nối `EventChannel('chat.videocall/desktop_notify_events')` vào [desktop_notification_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/desktop_notification_bridge.dart) / [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart), kèm integration test giả lập đúng tên method/event của native.
