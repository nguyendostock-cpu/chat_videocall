# Báo Cáo Lỗi & Quan Sát Kỹ Thuật — Giai Đoạn 1 (`bug-reports.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` / Wave 4.6 — Tái Kiểm Định Độc Lập Vòng 4 Sau Kiểm Toán Gate 3 (`qa-reverify` / `agile-qa`)
- **Baseline Vòng 1**: `e2ecf54` | **Vòng 2**: `7c61d9a` | **Vòng 3**: `cc01ae7` | **Nghiệm thu Vòng 4**: `036b579`
- **Ngày cập nhật**: 2026-11-23

---

## 1. Tổng Hợp Thống Kê Lỗi Sau Tái Kiểm Định Vòng 4 (Defect Summary @ `036b579`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | **3** (`BLK-G3-01`, `BLK-G3-02`, `BUG-P1-005`) | Toàn bộ `2.968/2.968` tin dưới tải thật `2.000` WS xác thực @ `150 msg/s` được ACK & lưu bền vững (`error_frames = 0`, `Peak RAM = 382,43 MiB <= 420 MiB`). |
| **Major (`Sev-2` / High)** | **0** | **7** (`BUG-P1-001`, `BUG-P1-002`, `BUG-P1-004`, `HRK-G3-01..04`) | Strict Clippy (`cognitive_complexity <= 15`, `too_many_lines <= 60`, `-D warnings`) đạt `0` cảnh báo, `0` lỗi trên toàn 6 crate. |
| **Minor (`Sev-3` / Medium)** | **0** | **4** (`BUG-P1-003`, `MED-G3-01..03`) | Đồng bộ `rollback-plan.md`, `map_sqlx_error` (`503`), WS client keepalive `Ping` + watchdog, và cảnh báo Webhook Zero-PII. |
| **Cosmetic / Observation (`Sev-4` / Info)** | **0** *(2 quan sát Non-Blocking)* | **2** (`OBS-P1-003`, `OBS-P1-004` → đã giải quyết ở `MED-G3-02` & `BUG-P1-005`) | Còn `OBS-P1-001` (`rsa` unreachable do khóa cứng `EdDSA`) & `OBS-P1-002` (`encrypted-db` stub Phase 4) đã được `agile-critic` xác nhận hợp lệ (`LOW-G3-01`). |
| **TỔNG LỖI MỞ (`OPEN DEFECTS`)** | **0** | **14** | **Phán quyết Vòng 4 (`036b579`): `[PASS - ĐẠT DoD]` — `0` lỗi mở, đủ điều kiện trình duyệt đóng cổng Gate 3 Giai đoạn 1.** |

---

## 2. Hồ Sơ Các Lỗi Phát Hiện Ở Vòng 3 Đã Khắc Phục & Nghiệm Thu Tại Vòng 4 (`VERIFIED / CLOSED`)

### `BUG-P1-004` — `[Sev-2 / Major]` Hồi quy cổng phân tích tĩnh Strict Clippy: `handle_live_message_deliver` vượt trần `clippy::cognitive_complexity` (`20/15`)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 3 `cc01ae7` → Khắc phục & Nghiệm thu độc lập tại Vòng 4 `036b579`)*
- **Thành phần**: [event_bridge.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/event_bridge.rs#L246-L276)
- **Tóm tắt lỗi Vòng 3**: Hàm `handle_live_message_deliver` mở rộng macro `tracing::warn!` trực tiếp trong nhiều nhánh `async`, khiến `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` báo lỗi `cognitive_complexity (20/15)`.
- **Giải pháp đã áp dụng (`036b579`)**: Tách hàm chuyên biệt `fill_detected_live_gap` và tái sử dụng helper đồng bộ `log_live_err` mà hoàn toàn không dùng `#[allow(clippy::cognitive_complexity)]`.
- **Bằng chứng tái kiểm định độc lập Vòng 4 (`qa-reverify`)**:
  - `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` → **`Exit 0` (`0` warnings, `0` errors trên toàn bộ 6 crate)**.
  - `cargo test -p core-sdk --lib` → **`66/66` passed**.

---

### `BUG-P1-005` — `[Sev-1 / Blocker]` Nghẽn `PgPool(20)` trên đường nóng `SendMessage` dưới tải thật `2.000` WS xác thực @ `150 msg/s` (`HRK-G3-04`)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 3 `cc01ae7` → Khắc phục & Nghiệm thu độc lập tại Vòng 4 `036b579`)*
- **Thành phần**:
  - [send_access_repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/conversations/repo/send_access_repo.rs) (`check_send_permission`, `list_member_ids`)
  - [batch_writer.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo/batch_writer.rs) & [batch_sql.rs](file:///D:/Project/Idea/chat_videocall/server/sync-engine/src/seq_allocator/repo/batch_sql.rs) (`PgSeqStore` 4-shard micro-batched atomic CTE)
  - [handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L23-L108) (`spawn_post_commit_fanout` + `fanout_semaphore(8)` + `hub.track_in_flight()`)
  - [ws_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/ws_load_harness.py#L234-L382) (`LoadBarrier` + steady-rate pacing)
- **Tóm tắt lỗi Vòng 3**: Dưới tải thật `2.000` WS xác thực @ `150 msg/s` (`DB_MAX_CONNECTIONS=20`), mỗi lệnh `SendMessage` thực hiện 4–5 lượt mượn pool / 15 SQL RTT / 2 WAL commits (gồm cả `get_detail` kéo 100 hồ sơ `JOIN users`), làm cạn pool sau `5s` (`1.513/3.002` lỗi `SERVICE_UNAVAILABLE`, `p99 = 9.072,87 ms`).
- **Giải pháp đã áp dụng (`036b579`, giữ nguyên `DB_MAX_CONNECTIONS = 20`)**:
  1. Thay `get_detail` trên đường gửi bằng `check_send_permission` **1-RTT không mở transaction, không `JOIN users`** (kiểm tra đồng thời tư cách thành viên và chặn hai chiều `DIRECT`).
  2. Hiện thực bộ ghi lô vi mô 4 phân mảnh (`PG_SEQ_SHARDS = 4`, `MAX_BATCH_SIZE = 64`) trong `PgSeqStore`: gom các yêu cầu đồng thời, khóa `conversations` theo thứ tự `id ASC` chống deadlock, thực thi **1 câu CTE nguyên tử** (`ROW_NUMBER() OVER (PARTITION BY conversation_id ORDER BY ord)`) vừa kiểm tra idempotency, cấp `seq_id` không hở, ghi `messages` phân vùng, vừa tiến con trỏ `conversation_members.last_read_seq_id` của người gửi trong **1 lần `COMMIT` duy nhất** (tối đa chỉ dùng 4/20 kết nối pool cho toàn bộ luồng ghi).
  3. Chuyển `fanout_committed_message` sang hậu COMMIT bất đồng bộ có giới hạn (`Semaphore(8)`) và gắn `hub.track_in_flight()` để bảo toàn `0%` mất tin khi Graceful Shutdown; đồng thời bổ sung `LoadBarrier` + giãn nhịp đều trong `ws_load_harness.py`.
- **Bằng chứng tái kiểm định độc lập Vòng 4 (`qa-reverify`)**:
  1. **Tải chính `2.000` WS xác thực @ `150 msg/s` trong `20s` (`chat_videocall_qa_2k`, `DB_MAX_CONNECTIONS=20`) — PASS (`exit_code = 0`)**:
     - `connected = 2000`, **`authenticated = 2000`**, `/metrics`: **`ws_active_connections = 2000`**, **`ws_sessions_authenticated_total = 2000`**.
     - **`frames_sent = 2968`**, **`acks_received = 2968` (`100,00%`)**, `SELECT COUNT(*) FROM messages;` = **`2968` (`100,00%` khớp tuyệt đối)**, `send_failures = 0`, **`error_frames = 0`**, **`close_1008 = 0`**, **`early_closes = 0`**.
     - **RAM `chat-gateway.exe` (`--release`)**: Idle `11,79 MiB` Working Set (`2,59 MiB` Private) → **Đỉnh tải = `382,43 MiB` Working Set (`373,65 MiB` Private `<= 420 MiB`)**; `global_ws_send_buffer_bytes` đỉnh = `5.771 B` (`~5,6 KiB << 64 MiB`).
     - **Độ trễ RTT qua cầu TCP Windows 11 ↔ WSL2 Docker NAT + `ext4.vhdx` `fdatasync` + fanout 7.500 gói/giây**: `p50 = 295,00 ms`, `p95 = 529,93 ms`, `p99 = 642,70 ms`, `max = 1.001,82 ms` (**nhanh hơn `14,1×` ở `p99`** so với Vòng 3 và giảm từ `1.513` lỗi xuống **`0` lỗi**).
  2. **Thăm dò `100` WS xác thực @ `100 msg/s` trong `10s` — PASS (`exit_code = 0`)**:
     `frames_sent = 999`, **`acks_received = 999` (`100%`)**, `error_frames = 0`, **`rtt_ms(p50 = 59,52, p95 = 181,13, p99 = 249,62, max = 311,51)`**; tổng bản ghi PG xuyên 2 bài = `3.967` (`2968 + 999`).
  3. **Kiểm thử đồng thời `concurrent_batch_allocation_200_msgs_and_retries_across_4_rooms_on_pg_pool_20`**: **PASS** (`seq_id` `1..=50` liên tục mỗi phòng, `0` lỗi, idempotency chuẩn).

---

## 3. Tổng Hợp Các Hạng Mục Đã Đóng Từ Vòng 2 & Kiểm Toán Gate 3 (`VERIFIED / CLOSED`)

- **Từ Kiểm toán Gate 3 (`WP-12`)**: Toàn bộ **9/9 phát hiện** (`BLK-G3-01`, `BLK-G3-02`, `HRK-G3-01`, `HRK-G3-02`, `HRK-G3-03`, `HRK-G3-04`, `MED-G3-01`, `MED-G3-02`, `MED-G3-03`) đã được sửa tận gốc và xác minh thực nghiệm đạt 100% ở Vòng 3–4.
- **Từ QA Vòng 1–2 (`7c61d9a`)**: `BUG-P1-001` (khôi phục in-place PG18 có phân vùng `messages_*`), `BUG-P1-002` (tối ưu FTS5 `ORDER BY fts_messages.rowid DESC` — ở Vòng 4 đạt **`P50 = 2,870 ms`, `P95 = 14,319 ms <= 30 ms`**), và `BUG-P1-003` (cảnh báo `ALERT_WEBHOOK_URL` Zero-PII) tiếp tục xanh 100%.

---

## 4. Các Quan Sát Kỹ Thuật Không Chặn Cổng (`OBSERVATIONS / NON-BLOCKING`)

| Mã Quan Sát | Phân Loại | Nội Dung & Đánh Giá Rủi Ro Thực Tế |
| :--- | :--- | :--- |
| **`OBS-P1-001`** | Chuỗi cung ứng (`Cargo.lock`) | `jsonwebtoken v11.1.0` kéo phụ thuộc bắc cầu `rsa v0.9.10` (`RUSTSEC-2023-0071`). **Không thể khai thác (`0%` reachable)** vì `Ed25519JwtCodec` khóa cứng duy nhất `Algorithm::EdDSA` (`LOW-G3-01`). |
| **`OBS-P1-002`** | Lộ trình Giai đoạn 4 (`G1-D4`) | Feature `encrypted-db` là stub chờ Giai đoạn 4 (SQLCipher + E2EE); ở Giai đoạn 1, Refresh Token lưu trong két sắt OS (`keyring` / `Keychain` / `Keystore`) + `zeroize` theo đúng quyết định `G1-D4` (`LOW-G3-01`). |

---

# Phần II — Báo Cáo Lỗi & Quan Sát Kỹ Thuật Giai Đoạn 2 (`WP-20` / Wave 4B)

- **Gói công việc**: `WP-20` (Wave 4B) — Kiểm định Độc lập Toàn diện Giai đoạn 2 & Load Test VPS 2 GB (`qa-wp20` / `agile-qa`)
- **Đối chiếu kiểm toán bảo mật**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-19` / Wave 4A đạt `[SECURITY PASS]`, `0` Critical/High; các mục `SEC-G2-M01..M02` và `SEC-G2-L01..L03` đã phân loại gia cố GĐ3)
- **Ngày cập nhật**: 2026-11-23

## 5. Tổng Hợp Thống Kê Lỗi Giai Đoạn 2 (`WP-20`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **3** (`BUG-P2-001`, `BUG-P2-002`, `BUG-P2-003`) | **0** | Chặn trực tiếp luồng `turns:443` L4 SNI (`coturn:5349`), luồng media WebRTC thực tế trên 5 OS, và làm rớt mọi cuộc gọi iOS sau 10s do lệch MethodChannel/EventChannel. |
| **Major (`Sev-2` / High)** | **1** (`BUG-P2-004`) | **0** | Sai tên method kiểm tra `POST_NOTIFICATIONS` trên Android và chưa nối `EventChannel` nhận thao tác thông báo hệ thống trên Android & Desktop (Win/macOS/Linux). |
| **Minor / Low (`Sev-3`)** | **0** | **1** (`LOW-G3-R2-01`) | Đã đóng `LOW-G3-R2-01`: `PlatformStorageChannel.kt` (`context.filesDir`) nối chuẩn với `platform_storage_paths.dart` (`getAppFilesDir`). |
| **Cosmetic / Observation (`Sev-4`)** | **0** *(1 quan sát Non-Blocking `OBS-P2-001`)* | **0** | Ghi nhận sai số ghi chép thông số văn bản trong `security-audit-report.md` §1.4 so với `deploy/coturn/turnserver.conf` thực tế. |
| **TỔNG LỖI MỞ GĐ2 (`OPEN DEFECTS`)** | **4** (`3 Sev-1` + `1 Sev-2`) | **1** (`LOW-G3-R2-01`) | **Phán quyết `WP-20`: `[FAIL - CẦN SỬA LỖI]` — Cần `agile-devops` xử lý `BUG-P2-001` và `agile-developer` xử lý `BUG-P2-002..004`.** |

---

## 6. Hồ Sơ Chi Tiết Các Lỗi Mở Giai Đoạn 2 (`OPEN`)

### `BUG-P2-001` — `[Sev-1 / Blocker]` `coturn` không thể khởi tạo cổng TLS `:5349` do quyền tệp `privkey.pem` (`0600 root:root`), làm gãy hoàn toàn luồng TURN-TLS 443 L4 SNI (`US-018` AC#3, `US-037` AC#1)

- **Trạng thái**: **`OPEN`**
- **Phân công xử lý**: `agile-devops` (`WP-17`)
- **Thành phần bị ảnh hưởng**:
  - [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml#L161-L220)
  - [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md#L50-L55)
- **Bước tái lập**:
  1. Khởi chạy cụm `deploy/docker-compose.yml` (`nginx` + `coturn`).
  2. Chạy [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) thực hiện bắt tay TLS với `SNI = turn.example.com` tới `127.0.0.1:9443` (ánh xạ cổng `443` của Nginx `stream` `ssl_preread` -> `coturn:5349`) để gửi gói STUN Binding / TURN Allocate HMAC-SHA1.
- **Kết quả mong đợi**: `coturn` đọc được chứng chỉ & khóa riêng TLS, mở cổng `:5349`, và Nginx L4 SNI chuyển tiếp thông suốt luồng `turns:turn.example.com:443?transport=tcp` tới `coturn:5349`.
- **Kết quả thực tế & Bằng chứng**:
  - Kết nối TLS SNI tới `127.0.0.1:9443` bị ngắt ngay lập tức (`ConnectionResetError` / EOF), trong khi `coturn:3478` (UDP STUN + HMAC-SHA1 TURN Allocate + `denied-peer-ip` `403` cho `127.0.0.1` & `10.0.0.1` + TCP `:3478`) vẫn hoạt động hoàn hảo.
  - Log `chat-videocall-nginx-1` ghi nhận: `connect() failed (111: Connection refused) while connecting to upstream, client: 127.0.0.1, server: 127.0.0.1:5348, upstream: "172.19.0.5:5349"`.
  - Log `chat-videocall-coturn-1` ghi nhận nguyên nhân gốc: container `nginx` chạy `openssl req` dưới quyền `root` tạo `/etc/nginx/certs/privkey.pem` với mode **`0600` (`-rw------- root:root`)**, trong khi container `coturn/coturn:4.6.3-alpine` chạy dưới **`uid=65534(nobody) gid=65533(nogroup)`** mount `nginx_certs:/etc/coturn/certs:ro` nên bị từ chối quyền đọc:
    `WARNING: cannot find private key file: /etc/coturn/certs/privkey.pem (1)` → `WARNING: cannot start TLS and DTLS listeners because private key file is not set properly`.
  - Ngoài ra: (a) `healthcheck` của `coturn` tại [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml#L215-L217) chỉ kiểm tra cổng `3478` nên báo giả `(healthy)` dù `:5349` không lắng nghe; (b) hướng dẫn sản xuất tại [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md#L53) dùng `ln -sf /etc/letsencrypt/live/<TURN_DOMAIN>/privkey.pem /etc/coturn/certs/privkey.pem` trỏ xuyên qua `/etc/letsencrypt/archive/` (`0700 root:root`), khiến user `turnserver` không phải root trên Ubuntu cũng sẽ gặp lỗi `EACCES` tương tự nếu không sao chép bằng `install -m 0640 -o root -g turnserver` trong Certbot `--deploy-hook`.

---

### `BUG-P2-002` — `[Sev-1 / Blocker]` Lệch hoàn toàn hợp đồng `MethodChannel('chat.videocall/webrtc_media')` giữa Dart và 5 OS Native: 10/10 lệnh WebRTC & điều khiển Media trả `NotImplemented` (`US-018` AC#1–2, `US-019` AC#1–3)

- **Trạng thái**: **`OPEN`**
- **Phân công xử lý**: `agile-developer` (`WP-18a` ↔ `WP-18b`)
- **Thành phần bị ảnh hưởng**:
  - Dart: [webrtc_media_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/webrtc_media_bridge.dart#L28-L125), [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L58-L62)
  - Native 5 OS: [CallKitAudioController.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/CallKitAudioController.swift#L166-L195), [WebRtcMediaChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/WebRtcMediaChannel.kt#L25-L50), [DesktopCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/DesktopCallBridge.swift#L252-L281), [platform_media_channels.cc](file:///D:/Project/Idea/chat_videocall/client/linux/platform_media_channels.cc#L109-L146), [desktop_call_bridge.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/desktop_call_bridge.cpp#L239-L280)
- **Mô tả & Bằng chứng**:
  - Tầng Dart (`WebRtcMediaBridge`) gọi 10 phương thức trên kênh `chat.videocall/webrtc_media`: `createOffer`, `createAnswer`, `setRemoteDescription`, `addIceCandidate`, `setMicMuted`, `setCameraEnabled`, `switchCamera`, `setAudioRoute`, `createIceRestartOffer`, `disposeSession`.
  - Ngược lại, cả 5 trình xử lý native của `chat.videocall/webrtc_media` trên iOS, Android, macOS, Linux và Windows chỉ cài đặt duy nhất 2 phương thức quản lý bộ đệm khung hình (`createRendererTexture`, `disposeRendererTexture`) và trả `FlutterMethodNotImplemented` / `result.notImplemented()` cho tất cả 10 phương thức trên.
  - Hệ quả trực tiếp: Khi chạy ngoài môi trường mock unit test, `WebRtcMediaBridge` nuốt `MissingPluginException` và rơi về chuỗi SDP giả cố định `'v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\n'` với `localTextureId = null` và `remoteTextureId = null`, đồng thời không bao giờ gọi `createRendererTexture`/`disposeRendererTexture` để cấp phát `Texture(textureId: ...)` 0-copy.

---

### `BUG-P2-003` — `[Sev-1 / Blocker]` Lệch hợp đồng `CallKitBridge.dart` ↔ `PushKitCallBridge.swift` khiến watchdog 10 giây tự ngắt mọi cuộc gọi iOS sau khi nhấc máy và liệt điều khiển CallKit/PushKit (`US-020` AC#1, `US-021` AC#1, AC#4)

- **Trạng thái**: **`OPEN`**
- **Phân công xử lý**: `agile-developer` (`WP-18a` ↔ `WP-18b`)
- **Thành phần bị ảnh hưởng**:
  - Dart: [callkit_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/callkit_bridge.dart#L35-L131), [call_signal_handler.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_signal_handler.dart#L110-L114), [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L34-L36)
  - iOS Swift: [PushKitCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/PushKitCallBridge.swift#L48-L108), [CallKitAudioController.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/CallKitAudioController.swift#L86-L124)
- **Mô tả & Bằng chứng (3 điểm gãy hợp đồng kênh iOS)**:
  1. **Rớt cuộc gọi cưỡng bức sau 10 giây**: Khi cuộc gọi kết nối media, `CallKitBridge.reportCallConnected` (`callkit_bridge.dart:74`) gọi method `'reportCallConnected'`, trong khi `PushKitCallBridge.swift:95` chỉ xử lý `'markCallConnected'`. Vì `audioController.markCallConnected(callId:)` không bao giờ được kích hoạt, bộ hẹn giờ `startConnectWatchdog` 10,0s (`CallKitAudioController.swift:86-114`) luôn nổ sau 10 giây kể từ lúc người dùng bấm trả lời trên CallKit, tự động tắt `AVAudioSession` và báo `provider.reportCall(with: callUUID, endedAt: Date(), reason: .failed)` (`network_lost_timeout`) làm đứt mọi cuộc gọi đang đàm thoại!
  2. **Sai tên method gọi đi**: `CallKitBridge.reportOutgoingCall` (`callkit_bridge.dart:67`) gọi `'reportOutgoingCall'`, trong khi `PushKitCallBridge.swift:83` chỉ nhận `'startOutgoingCall'`.
  3. **Ngược cơ chế kênh sự kiện chiều Native -> Dart**: `CallKitBridge` (`callkit_bridge.dart:45,110-130`) gắn `setMethodCallHandler` trên `MethodChannel('chat.videocall/callkit')` chờ `'onAnswer'`, `'onDecline'`, `'onEndCall'`, `'onMuteToggled'`, `'onAudioRouteChanged'`. Trong khi đó `PushKitCallBridge.swift:55-59,331-352` lại phát Map sự kiện (`"call_accepted"`, `"call_declined"`, `"call_ended"`, `"call_muted"`, `"incoming_push"`, `"voip_token_updated"`) qua **`FlutterEventChannel(name: "chat.videocall/callkit_events")`** — kênh này hoàn toàn không có subscriber bên Dart, khiến cả thao tác nhấc/từ chối trên màn hình khóa iOS lẫn luồng đồng bộ VoIP PushKit token không tới được `CallController` / `core-sdk`.

---

### `BUG-P2-004` — `[Sev-2 / Major]` Sai tên method kiểm tra quyền `POST_NOTIFICATIONS` trên Android và chưa nối `EventChannel` sự kiện cuộc gọi/thông báo trên Android & Desktop 3 OS (`US-022` AC#2, AC#4, `US-023` AC#1, AC#2)

- **Trạng thái**: **`OPEN`**
- **Phân công xử lý**: `agile-developer` (`WP-18a` ↔ `WP-18b`)
- **Thành phần bị ảnh hưởng**:
  - Android: [android_call_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/android_call_bridge.dart#L40-L45) vs [AndroidCallChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/AndroidCallChannel.kt#L54-L59) & [MainActivity.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/MainActivity.kt#L51-L72)
  - Desktop: [desktop_notification_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/desktop_notification_bridge.dart#L12-L94) & [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L30-L41) vs [DesktopCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/DesktopCallBridge.swift#L60-L65), [desktop_call_bridge.cc](file:///D:/Project/Idea/chat_videocall/client/linux/desktop_call_bridge.cc#L352-L357), [desktop_call_bridge.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/desktop_call_bridge.cpp#L118-L134)
- **Mô tả & Bằng chứng**:
  1. **Lệch tên method quyền thông báo Android 13/14+**: `AndroidCallBridge.hasPostNotificationsPermission()` (`android_call_bridge.dart:44`) gọi `'hasPostNotificationsPermission'`, trong khi `AndroidCallChannel.kt:54` cài đặt `'hasNotificationPermission'`. Trên thiết bị thật, Kotlin trả `result.notImplemented()`, Dart nhận `MissingPluginException -> null ?? false`, khiến `PermissionHealthWizardCard` vĩnh viễn hiển thị trạng thái thiếu quyền thông báo ngay cả sau khi người dùng đã cấp quyền.
  2. **Bỏ rơi `EventChannel` thao tác thông báo hệ thống trên Android & Desktop**:
     - Trên Android, `IncomingCallPushService`, `ChatConnectionService` và `MainActivity` đẩy các sự kiện `call_accepted`, `call_declined`, `call_ended`, `incoming_ui_opened` vào `EventChannel('chat.videocall/android_call_events')`, nhưng không có lớp Dart nào subscribe kênh này (đồng thời `AndroidCallBridge` cũng chưa gọi `registerTelecomConnection` / `endTelecomConnection`).
     - Trên Windows, macOS và Linux, cả 3 bản native `DesktopCallBridge` đều đẩy sự kiện `call_accepted`, `call_declined`, `notification_clicked` vào `EventChannel('chat.videocall/desktop_notify_events')`, nhưng `DesktopNotificationBridge` và `CallController` không subscribe kênh này, khiến việc bấm nút Accept/Decline hoặc nhấp vào banner thông báo tin nhắn trên Desktop không kích hoạt hành động tương ứng trong Flutter UI.

---

## 7. Hạng Mục Đã Đóng & Quan Sát Kỹ Thuật Giai Đoạn 2 (`CLOSED` & `NON-BLOCKING`)

| Mã Hạng Mục | Phân Loại | Nội Dung & Kết Quả Kiểm Chứng |
| :--- | :--- | :--- |
| **`LOW-G3-R2-01`** | Hạng mục tồn đọng từ Gate 3 GĐ1 (`Android filesDir`) | **`VERIFIED / CLOSED`**: [PlatformStorageChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/PlatformStorageChannel.kt) đã đăng ký trong `MainActivity.configureFlutterEngine` trên đúng kênh `chat.videocall/platform_storage` và trả `context.filesDir.absolutePath` cho method `getAppFilesDir`, khớp chính xác 1:1 với [platform_storage_paths.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/platform_storage_paths.dart#L10-L127) (đồng thời có mặt đồng nhất trên iOS, macOS, Linux, Windows). |
| **`OBS-P2-001`** | Đồng bộ số liệu tài liệu (`Non-Blocking`) | Tệp cấu hình thực tế [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf) đặt `use-auth-secret` (không bật `lt-cred-mech` tĩnh), `max-bps=3000000`, `user-quota=12`, `total-quota=120`, `stale-nonce=600` đúng chuẩn bảo mật VPS 2 GB; đoạn mô tả tóm tắt tại `security-audit-report.md` §1.4 ghi nhầm chữ `lt-cred-mech, total-quota=1200, max-bps=1500000`. Không ảnh hưởng runtime nhưng lưu ý để đồng bộ khi cập nhật tài liệu. |
