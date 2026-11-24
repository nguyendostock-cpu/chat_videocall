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

# Phần II — Báo Cáo Lỗi & Quan Sát Kỹ Thuật Giai Đoạn 2 (`WP-20` / Wave 4B.2 → Wave 4C.2 — Nghiệm Thu Vòng 3 @ `a5eb3ac`)

- **Gói công việc**: `WP-20` (Wave 4B → Wave 4B.2 → **Wave 4C.2 Nghiệm Thu Độc Lập Vòng 3**) — Tái Kiểm Định Độc Lập Toàn Diện Giai Đoạn 2 & Load Test VPS 2 GB (`qa-wp20` → `qa-reverify-p2` → **`qa-reverify-p2-r3` / `agile-qa`**)
- **Baseline Vòng 1**: `8b2504c` / `7cb0d8f` | **Vòng 2**: `bbd1f9e` | **Phản biện Gate 3 Vòng 1**: `2688940` | **Nghiệm thu Vòng 3**: **`a5eb3ac`** (sau khi gộp 4 nhánh Wave 4C.1: `e5fc90c`, `f571389`, `f5cbb56`, `7fec1f0`)
- **Đối chiếu kiểm toán bảo mật & phản biện Gate 3**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`WP-19` / Wave 4A đạt `[SECURITY PASS]`, `0` Critical/High) & [gate-3-phase-2-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-3-phase-2-critique.md) (`WP-21` / Wave 4C Vòng 1)
- **Ngày cập nhật**: 2026-11-23

## 5. Tổng Hợp Thống Kê Lỗi Giai Đoạn 2 Sau Tái Kiểm Định Vòng 3 (`WP-20` @ `a5eb3ac`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | **6** (`BUG-P2-001..003`, `BLK-G3-P2-01..03`) | Đã khắc phục triệt để và nghiệm thu thực nghiệm cả 3 Blocker Vòng 1 (`BUG-P2-001..003`) lẫn 3 Blocker phản biện Gate 3 (`BLK-G3-P2-01` chặn dội `CallAnsweredElsewhere`/`CallReject`, `BLK-G3-P2-02` mount `AppCallCoordinator` ở gốc & tự điều hướng `CallPage`, `BLK-G3-P2-03` chuyển `Connecting -> Active` & hủy đúng hẹn watchdog `10s` CallKit). |
| **Major (`Sev-2` / High)** | **0** | **4** (`BUG-P2-004`, `HRK-G3-P2-01..03`) | Đã đóng `BUG-P2-004` và cả 3 High Risk phản biện Gate 3 (`HRK-G3-P2-01` nối `NIF_MESSAGE` Windows tray callback, `HRK-G3-P2-02` đồng bộ alias biến môi trường `.env.example`/`docker-compose.yml` & CIDR `TrustedProxies`, `HRK-G3-P2-03` sync cached VoIP token, truyền `caller_user_id` & replay `CallInvite` khi callee thức dậy nối `/v1/ws`). |
| **Minor / Low (`Sev-3`)** | **0** | **5** (`LOW-G3-R2-01`, `SEC-G2-L01` IPv6 SSRF, `SEC-G2-L03` Texture Clamp, `MED-G3-P2-01`, `LOW-G3-P2-01`) | Đã đóng `LOW-G3-R2-01` (`context.filesDir`), `SEC-G2-L01` IPv6 SSRF parity, `SEC-G2-L03` clamp `1..=4096`, `MED-G3-P2-01` (hiển thị tên đối phương thật khi gọi đi từ `ChatRoomPage`), và `LOW-G3-P2-01` (`install -m 0640 -o root -g turnserver` trong `release-plan.md`, `rollback-plan.md`, `nginx.conf`). |
| **Cosmetic / Observation (`Sev-4`)** | **0** | **1** (`OBS-P2-001`) | Đã đồng bộ câu chữ §1.4 trong `security-audit-report.md` khớp 100% với `deploy/coturn/turnserver.conf` thực tế (`use-auth-secret`, `user-quota=12`, `total-quota=120`, `max-bps=3000000`, `13` dải `denied-peer-ip`). |
| **TỔNG LỖI MỞ GĐ2 (`OPEN DEFECTS`)** | **0** | **16** | **Phán quyết `WP-20` Vòng 3 (`a5eb3ac`): `[PASS - ĐẠT DoD]` — `0` lỗi mở, `377/377` bài test tự động & Load Test VPS 2 GB + TURN-TLS `:9443` đạt `100%`, đủ điều kiện trình duyệt đóng cổng Gate 3 Giai đoạn 2.** |

---

## 6. Hồ Sơ Chi Tiết Các Lỗi Phát Hiện Ở Vòng 1 Đã Khắc Phục & Nghiệm Thu Tại Vòng 2 (`VERIFIED / CLOSED`)

### `BUG-P2-001` — `[Sev-1 / Blocker]` `coturn` không thể khởi tạo cổng TLS `:5349` do quyền tệp `privkey.pem` (`0600 root:root`), làm gãy hoàn toàn luồng TURN-TLS 443 L4 SNI (`US-018` AC#3, `US-037` AC#1)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `7cb0d8f` → Khắc phục tại `192f14d` & Nghiệm thu độc lập tại Vòng 2 `bbd1f9e`)*
- **Phân công xử lý**: `agile-devops` (`devops-fix-p2` / `WP-17`)
- **Thành phần đã khắc phục**:
  - [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml#L161-L230) (`286` dòng, `CR = 0`)
  - [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf#L64-L77) (`80` dòng, `CR = 0`)
  - [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md#L46-L60) (`203` dòng, `CR = 0`)
- **Tóm tắt lỗi Vòng 1**: Container `nginx` sinh `/etc/nginx/certs/privkey.pem` dưới quyền `0600 root:root`, khiến container `coturn` (`uid=65534(nobody) gid=65533(nogroup)`) bị từ chối quyền đọc khi mount `nginx_certs:/etc/coturn/certs:ro` và không thể mở listener TLS `:5349` (`ConnectionResetError` khi kết nối qua Nginx L4 SNI `127.0.0.1:9443`); đồng thời `deployment-checklist.md` dùng `ln -sf` trực tiếp vào `/etc/letsencrypt/live/.../privkey.pem`.
- **Giải pháp đã áp dụng (`192f14d`)**:
  1. Trong [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml#L161-L226): `nginx` entrypoint sinh chứng chỉ kèm SAN `-addext "subjectAltName=DNS:chat.local,DNS:turn.local,DNS:turn.example.com,DNS:chat.example.com,IP:127.0.0.1"` (có fallback) và **luôn chạy bên ngoài khối `if [ ! -f ... ]`** lệnh `chown 0:65533 /etc/nginx/certs/fullchain.pem /etc/nginx/certs/privkey.pem && chmod 0644 /etc/nginx/certs/fullchain.pem && chmod 0640 /etc/nginx/certs/privkey.pem`; service `coturn` khai báo tường minh `user: "65534:65533"` (đọc an toàn `privkey.pem` mode `0640`, không mở `0644` world-readable) và nâng cấp `healthcheck` kiểm tra đồng thời cả `:3478` lẫn cổng TLS `:5349` (`(turnutils_stunclient 127.0.0.1 >/dev/null 2>&1 || nc -z 127.0.0.1 3478) && nc -z 127.0.0.1 5349`).
  2. Trong [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf#L72-L75): bổ sung `denied-peer-ip=::` và `denied-peer-ip=::ffff:0:0-::ffff:ffff:ffff` (đủ 13 dải `denied-peer-ip` khớp 1:1 với `is_forbidden_turn_peer_ip`, đóng mục IPv6 SSRF parity của `SEC-G2-L01`).
  3. Trong [deployment-checklist.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/deployment-checklist.md#L48-L59): thay `ln -sf` sang `/etc/coturn/certs/` bằng Certbot `--deploy-hook` dùng `install -d -m 0750 -o root -g turnserver /etc/coturn/certs`, `install -m 0644` (`fullchain.pem`), `install -m 0640` (`privkey.pem`) và `systemctl reload nginx && systemctl reload coturn`.
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-reverify-p2`)**:
  - `docker exec chat-videocall-nginx-1 nginx -t` → `syntax is ok / test is successful`; `docker exec chat-videocall-coturn-1 ls -ln /etc/coturn/certs/` → `-rw-r--r-- 1 0 65533 1115 fullchain.pem` & **`-rw-r----- 1 0 65533 1704 privkey.pem` (`0640`)**; cả `nginx` và `coturn` đều đạt trạng thái **`Up (healthy)`**.
  - Thực thi [phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py) (`--turns-host 127.0.0.1 --turns-port 9443 --turns-sni turn.example.com --insecure`):
    **`udp_stun=True`**, **`udp_alloc=True(172.19.0.5:59841)`**, **`udp_ssrf_403(127.0.0.1=True,10.0.0.1=True)`**, **`tcp_stun=True`**, **`tls_sni_stun=True`**, **`tls_sni_alloc=True(172.19.0.5:58727)`**, **`tls_sni_ssrf_403(127.0.0.1=True,10.0.0.1=True)`**, **`err=none`**, **`exit_code = 0`**.

---

### `BUG-P2-002` — `[Sev-1 / Blocker]` Lệch hoàn toàn hợp đồng `MethodChannel('chat.videocall/webrtc_media')` giữa Dart và 5 OS Native: 10/10 lệnh WebRTC & điều khiển Media trả `NotImplemented` (`US-018` AC#1–2, `US-019` AC#1–3)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `7cb0d8f` → Khắc phục tại `4e1fdc0` & `cdd31f3`, Nghiệm thu độc lập tại Vòng 2 `bbd1f9e`)*
- **Phân công xử lý**: `agile-developer` (`dev-fix-native-p2` & `dev-fix-flutter-p2`)
- **Thành phần đã khắc phục**:
  - Dart: [webrtc_media_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/webrtc_media_bridge.dart) (`296` dòng), [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart) (`349` dòng)
  - Native 5 OS: [IosWebRtcMediaChannel.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/IosWebRtcMediaChannel.swift) (`265` dòng) + [CallKitAudioController.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/CallKitAudioController.swift) (`156` dòng), [WebRtcMediaChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/WebRtcMediaChannel.kt) (`259` dòng) + [MainActivity.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/MainActivity.kt) (`75` dòng), [MacOsWebRtcMediaChannel.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/MacOsWebRtcMediaChannel.swift) (`264` dòng) + [DesktopCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/DesktopCallBridge.swift) (`263` dòng), [platform_media_channels.cc](file:///D:/Project/Idea/chat_videocall/client/linux/platform_media_channels.cc) (`352` dòng), [platform_media_channels.h](file:///D:/Project/Idea/chat_videocall/client/windows/runner/platform_media_channels.h) (`89` dòng) + [platform_media_channels.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/platform_media_channels.cpp) (`319` dòng) + [CMakeLists.txt](file:///D:/Project/Idea/chat_videocall/client/windows/CMakeLists.txt) (`28` dòng)
- **Giải pháp đã áp dụng (`4e1fdc0`, `cdd31f3`)**:
  1. Đồng bộ 100% **13/13 phương thức** trên `MethodChannel('chat.videocall/webrtc_media')` giữa `WebRtcMediaBridge` và cả 5 OS Native: `createRendererTexture`, `disposeRendererTexture`, `createOffer`, `createAnswer`, `rebindSession`, `setRemoteDescription`, `addIceCandidate`, `setMicMuted`, `setCameraEnabled`, `switchCamera`, `setAudioRoute`, `createIceRestartOffer`, `disposeSession`.
  2. Khi `videoEnabled == true`, `createOffer` và `createAnswer` ở cả 5 OS tự động cấp phát thật `localTextureId` (`640x360`) và `remoteTextureId` (`1280x720`) trên `TextureRegistry` (`CVPixelBuffer`, `SurfaceTexture`, `FlPixelBufferTexture`, `FlutterDesktopPixelBuffer`), kẹp cứng kích thước trong khoảng **`1..=4096`** (đóng luôn `SEC-G2-L03`), và sinh SDP DTLS-SRTP chuẩn (`v=0`, `a=ice-ufrag`, `a=ice-pwd`, `a=fingerprint:sha-256`, `a=setup:actpass|active`, `m=audio 9 UDP/TLS/RTP/SAVPF 111`, Opus `minptime=10;ptime=20;useinbandfec=1;usedtx=1;stereo=0;sprop-stereo=0;maxaveragebitrate=24000`, kèm `m=video ... VP9/H264`).
  3. `CallController.startOutgoingCall` gọi `webRtc.rebindSession(fromCallId: provisionalId, toCallId: callId)` ngay sau khi nhận `callId` từ `callSdk.callStart1to1` (kèm cơ chế auto-rekey phiên `"outgoing-*"` dự phòng ở cả 5 OS native); `disposeSession` tự động giải phóng cả `localTextureId` lẫn `remoteTextureId` (`0` rò rỉ bộ đệm khung hình).
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-reverify-p2`)**:
  - Đối soát tự động AST/token trên `webrtc_media_bridge.dart` và 5 tệp native 5 OS: **`missing_methods = []` (`13/13` khớp 100%)**, **`missing_sdp = []`**, `clamp_4096 = True`, `auto_rekey_outgoing = True`, `over_400_prod = []`, `CR = 0`.
  - Chạy `flutter test --reporter expanded` trong Docker `chat-flutter-sdk:local`: **`65/65` bài test PASS `100%`** (bao gồm kiểm thử hợp đồng `createOffer`, `rebindSession`, `createRendererTexture`, `disposeRendererTexture` & DTLS-SRTP fallback SDP tại [platform_bridges_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/shared/platform_bridges_test.dart#L431-L493)).

---

### `BUG-P2-003` — `[Sev-1 / Blocker]` Lệch hợp đồng `CallKitBridge.dart` ↔ `PushKitCallBridge.swift` khiến watchdog 10 giây tự ngắt mọi cuộc gọi iOS sau khi nhấc máy và liệt điều khiển CallKit/PushKit (`US-020` AC#1, `US-021` AC#1, AC#4)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `7cb0d8f` → Khắc phục tại `4e1fdc0` & `cdd31f3`, Nghiệm thu độc lập tại Vòng 2 `bbd1f9e`)*
- **Phân công xử lý**: `agile-developer` (`dev-fix-native-p2` & `dev-fix-flutter-p2`)
- **Thành phần đã khắc phục**:
  - Dart: [callkit_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/callkit_bridge.dart) (`346` dòng), [call_os_event_router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_os_event_router.dart) (`193` dòng), [call_signal_handler.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_signal_handler.dart) (`251` dòng), [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart) (`349` dòng)
  - iOS Swift: [PushKitCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/PushKitCallBridge.swift#L83-L105) (`376` dòng), [CallKitAudioController.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/CallKitAudioController.swift#L75-L125) (`156` dòng)
- **Giải pháp đã áp dụng (`4e1fdc0`, `cdd31f3`)**:
  1. `CallKitBridge.reportOutgoingCall` gửi đúng wire method `'startOutgoingCall'`; `CallKitBridge.reportCallConnected` gửi đúng wire method `'markCallConnected'` (đồng thời `PushKitCallBridge.swift` hỗ trợ tương thích cả `"startOutgoingCall" | "reportOutgoingCall"` và `"markCallConnected" | "reportCallConnected"`), kích hoạt `audioController.markCallConnected(callId:)` hủy chính xác bộ hẹn giờ `startConnectWatchdog` 10,0s ngay khi media thông suốt.
  2. `CallKitBridge` bổ sung `setMuted` (được gọi từ `CallController.toggleMic`) và `getVoipPushToken`, đồng thời subscribe **`EventChannel('chat.videocall/callkit_events')`** (kèm fallback `MethodChannel` cho test cũ) ánh xạ đầy đủ các sự kiện từ Swift: `'call_accepted'`, `'call_declined'`, `'call_ended'`, `'network_lost_timeout'` (`reason: 'NETWORK_LOST'`), `'call_muted'`, `'audio_route_changed'`, `'incoming_push'` và `'voip_token_updated'`.
  3. `CallOsEventRouter` nối trực tiếp stream `callKitBridgeProvider.actions` vào `CallController`, tự động gọi `callSdk.updatePushTokens(voipPushToken: token)` khi nhận `'voip_token_updated'`, khởi tạo `receiveIncomingPush` khi nhận `'incoming_push'`, và kết thúc cuộc gọi với lý do `'NETWORK_LOST'` nếu watchdog 10s nổ khi mất mạng thật.
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-reverify-p2`)**:
  - Đối soát 1:1 giữa `callkit_bridge.dart`, `call_os_event_router.dart` và `PushKitCallBridge.swift`: khớp 100% tên kênh, method và trường dữ liệu Map sự kiện.
  - Kiểm thử tự động tại [platform_bridges_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/shared/platform_bridges_test.dart#L322-L429) và [call_controller_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/call_controller_test.dart#L385-L455): **PASS (`65/65`)**.

---

### `BUG-P2-004` — `[Sev-2 / Major]` Sai tên method kiểm tra quyền `POST_NOTIFICATIONS` trên Android và chưa nối `EventChannel` sự kiện cuộc gọi/thông báo trên Android & Desktop 3 OS (`US-022` AC#2, AC#4, `US-023` AC#1, AC#2)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `7cb0d8f` → Khắc phục tại `4e1fdc0` & `cdd31f3`, Nghiệm thu độc lập tại Vòng 2 `bbd1f9e`)*
- **Phân công xử lý**: `agile-developer` (`dev-fix-native-p2` & `dev-fix-flutter-p2`)
- **Thành phần đã khắc phục**:
  - Android: [android_call_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/android_call_bridge.dart) (`365` dòng) ↔ [AndroidCallChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/AndroidCallChannel.kt#L54-L59) (`217` dòng)
  - Desktop & Call Feature: [desktop_notification_bridge.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/platform/desktop_notification_bridge.dart) (`252` dòng), [call_os_event_router.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_os_event_router.dart) (`193` dòng), [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart) (`349` dòng) ↔ [DesktopCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/DesktopCallBridge.swift) (`263` dòng), [desktop_call_bridge.cc](file:///D:/Project/Idea/chat_videocall/client/linux/desktop_call_bridge.cc) (`398` dòng), [desktop_call_bridge.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/desktop_call_bridge.cpp) (`237` dòng)
- **Giải pháp đã áp dụng (`4e1fdc0`, `cdd31f3`)**:
  1. `AndroidCallBridge.hasPostNotificationsPermission()` gọi đúng wire method `'hasNotificationPermission'` (đồng thời `AndroidCallChannel.kt` hỗ trợ cả `"hasNotificationPermission"` lẫn `"hasPostNotificationsPermission"`), bổ sung `registerTelecomConnection`, `endTelecomConnection`, `showIncomingCallNotification`, `dismissIncomingCallNotification`, và subscribe **`EventChannel('chat.videocall/android_call_events')`** (`call_accepted`, `call_declined`, `call_ended`, `telecom_disconnected`, `incoming_push`, `incoming_ui_opened`, `telecom_audio_state`).
  2. `DesktopNotificationBridge` bổ sung `activateWindow` và subscribe **`EventChannel('chat.videocall/desktop_notify_events')`** (`call_accepted`, `call_declined`, `notification_clicked`, `notification_closed`); phía Windows `desktop_call_bridge.{h,cpp}` lưu `last_call_id_` và `last_conversation_id_` khi hiển thị thông báo để `NotifyCallAction` luôn đính kèm đủ định danh.
  3. `CallController` lắng nghe cả `androidCallBridgeProvider.events` và `desktopNotificationBridgeProvider.events` qua `CallOsEventRouter`, xử lý nhấc/từ chối/kết thúc cuộc gọi từ thông báo hệ thống và tự động chuyển `activeConversationIdProvider` sang phòng mục tiêu khi người dùng nhấp vào thông báo tin nhắn trên Desktop (`notification_clicked`).
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-reverify-p2`)**:
  - Đối soát 1:1 tên method và payload sự kiện trên Android + Desktop 3 OS: khớp 100%, `CR = 0`, mọi tệp `<= 400` dòng.
  - Kiểm thử tự động tại [platform_bridges_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/shared/platform_bridges_test.dart#L83-L309), [call_controller_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/call_controller_test.dart#L457-L514) và [phase2_call_and_lifecycle_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase2_call_and_lifecycle_e2e_test.dart#L380-L488): **PASS (`65/65`)**.

---

## 7. Hạng Mục Đã Đóng & Quan Sát Kỹ Thuật Giai Đoạn 2 (`CLOSED` & `NON-BLOCKING`)

| Mã Hạng Mục | Phân Loại | Nội Dung & Kết Quả Kiểm Chứng |
| :--- | :--- | :--- |
| **`LOW-G3-R2-01`** | Hạng mục tồn đọng từ Gate 3 GĐ1 (`Android filesDir`) | **`VERIFIED / CLOSED`**: [PlatformStorageChannel.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/PlatformStorageChannel.kt) đã đăng ký trong `MainActivity.configureFlutterEngine` trên đúng kênh `chat.videocall/platform_storage` và trả `context.filesDir.absolutePath` cho method `getAppFilesDir`, khớp chính xác 1:1 với [platform_storage_paths.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/platform_storage_paths.dart#L10-L127) (đồng thời có mặt đồng nhất trên iOS, macOS, Linux, Windows). |
| **`SEC-G2-L01` (IPv6 SSRF Parity)** | Khuyến nghị AppSec Wave 4A đã đóng sớm ở Wave 4B.1 | **`VERIFIED / CLOSED`**: [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf#L72-L75) đã bổ sung tường minh `denied-peer-ip=::` và `denied-peer-ip=::ffff:0:0-::ffff:ffff:ffff` (tổng 13 dải `denied-peer-ip`), đồng bộ 1:1 với `is_forbidden_turn_peer_ip`. |
| **`SEC-G2-L03` (Texture Bound `1..=4096`)** | Khuyến nghị AppSec Wave 4A đã đóng sớm ở Wave 4B.1 | **`VERIFIED / CLOSED`**: Cả 5 trình xử lý `createRendererTexture` trên iOS, Android, macOS, Linux và Windows đều kẹp cứng `width` và `height` trong miền `1..=4096`. |
| **`OBS-P2-001`** | Đồng bộ số liệu tài liệu (`VERIFIED / CLOSED` tại `7fec1f0`) | **`VERIFIED / CLOSED`**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md#L65) §1.4 đã được cập nhật khớp chính xác 1:1 với [turnserver.conf](file:///D:/Project/Idea/chat_videocall/deploy/coturn/turnserver.conf): `use-auth-secret` (**không** bật `lt-cred-mech`), `user-quota=12`, `total-quota=120`, `max-bps=3000000`, `stale-nonce=600` và `13` dải `denied-peer-ip` IPv4 + IPv6. |

---

## 8. Hồ Sơ Kiểm Chứng Độc Lập Vòng 3 Các Phát Hiện Phản Biện Gate 3 (`WP-21` Wave 4C.1 → Wave 4C.2 @ `a5eb3ac`)

| Mã Phát Hiện | Mức Độ | Tóm Tắt Giải Pháp Wave 4C.1 (`a5eb3ac`) & Bằng Chứng Nghiệm Thu Vòng 3 (`qa-reverify-p2-r3`) | Trạng Thái |
| :--- | :---: | :--- | :---: |
| **`BLK-G3-P2-01`** | `Sev-1 / Blocker` | **Chặn `CallAnsweredElsewhere` / `CallReject` dội ngược về chính thiết bị vừa bấm Nghe/Từ chối**:<br>• Server: `WsHub::send_to_user_excluding_device` ([registry.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws/hub/registry.rs#L173-L186)) và `WsHubDeliverer::send_to_user_excluding_device` ([repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/repo.rs#L158-L167)) lọc `entry.info.device_id != exclude_device_id`.<br>• Client Defense-in-Depth: `CallFsm::on_receive_answered_elsewhere` ([media_ops.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/call_fsm/media_ops.rs#L117-L132)), `is_local_device_winning_call` ([call_events.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/call_events.rs#L228-L235)) và `CallSignalCoordinator` ([call_signal_handler.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_signal_handler.dart#L237-L249)) đều bỏ qua nếu `winning_device_id == local_device_id`.<br>• Bằng chứng Vòng 3: `signaling_glare_busy_multidevice_timeout_and_block_push_live_pg` ([push_and_signaling_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/push_and_signaling_test.rs#L222-L277)), `ws_answer_activates_call_and_same_device_answered_elsewhere_is_ignored` ([call_events_tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/call_events_tests.rs#L223-L277)), [call_controller_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/call_controller_test.dart#L453-L533) và Load Test 30 P2P Calls trên `2.000` WS ([phase2_call_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase2_call_load_harness.py#L243-L301) bắt frame `56`, `failures = 0`) đều PASS 100%. | **`VERIFIED / CLOSED`** |
| **`BLK-G3-P2-02`** | `Sev-1 / Blocker` | **Mount `callControllerProvider` ở gốc ứng dụng & tự động điều hướng `CallPage` / `ChatRoomPage`**:<br>• [app.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/app.dart#L15-L25) bọc [app_call_coordinator.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/app_call_coordinator.dart) giữ `callControllerProvider` hoạt động xuyên suốt phiên đã xác thực, tự động `router.push(AppRoutes.callPath(next.callId))` khi chuyển sang `incomingRinging`/`connecting`/`active`, và điều hướng `router.go(AppRoutes.chatRoomPath(...))` qua [pending_chat_navigation_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/pending_chat_navigation_provider.dart) khi click thông báo Desktop.<br>• Bằng chứng Vòng 3: 2 bài widget E2E test mount trực tiếp `ChatClientApp` tại [phase2_call_and_lifecycle_e2e_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/integration/phase2_call_and_lifecycle_e2e_test.dart#L341-L736) PASS (`71/71` Flutter tests PASS). | **`VERIFIED / CLOSED`** |
| **`BLK-G3-P2-03`** | `Sev-1 / Blocker` | **Hoàn thiện chuyển trạng thái `Connecting -> Active` (`MediaConnected`) & hủy đúng hẹn Watchdog `10s` iOS CallKit**:<br>• `call_answer` ([calls.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/calls.rs#L94-L105)) và `handle_ws_answer` ([call_events.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/call_events.rs#L115-L123)) kích hoạt `CallCommand::MediaConnected` + phát `MEDIA_CONNECTED`; `acceptIncomingCall` ([call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L205-L215)) và nhánh `'ANSWER'` ([call_signal_handler.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_signal_handler.dart#L178-L193)) gọi `callKit.reportCallConnected` và chuyển sang `CallUiPhase.active` ngay sau khi hoàn tất SDP hai chiều (trong khi vẫn giữ watchdog `10s` nếu `callAnswer` lỗi).<br>• Bằng chứng Vòng 3: `call_answer_transitions_to_active_and_emits_media_connected` ([call_events_tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/call_events_tests.rs#L151-L204)), `should preserve CallKit 10s watchdog and not report connected when callAnswer fails` ([call_controller_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/call_controller_test.dart#L388-L451)) và E2E test không bơm `MEDIA_CONNECTED` giả đều PASS. | **`VERIFIED / CLOSED`** |
| **`HRK-G3-P2-01`** | `Sev-2 / Major` | **Đấu nối Windows Tray Callback `NIF_MESSAGE` -> `DesktopCallBridge::NotifyCallAction` & `notification_clicked`**:<br>• [desktop_call_bridge.h](file:///D:/Project/Idea/chat_videocall/client/windows/runner/desktop_call_bridge.h#L18-L27) và [desktop_call_bridge.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/desktop_call_bridge.cpp#L132-L166) (`#L236-L237`) đăng ký `NIF_MESSAGE` kèm `kTrayCallbackMessage = WM_APP + 0x42`, lưu `last_notification_is_call_` và xử lý `NIN_BALLOONUSERCLICK`/`WM_LBUTTONUP` (`NotifyCallAction(last_call_id_, true)` hoặc `ActivateWindow()` + `notification_clicked`), `WM_RBUTTONUP` (`NotifyCallAction(last_call_id_, false)`), `NIN_BALLOONTIMEOUT` (`notification_closed`); [flutter_window.cpp](file:///D:/Project/Idea/chat_videocall/client/windows/runner/flutter_window.cpp#L78-L81) chuyển tiếp `MessageHandler` vào `desktop_call_bridge_->HandleWindowMessage(...)`. | **`VERIFIED / CLOSED`** |
| **`HRK-G3-P2-02`** | `Sev-2 / Major` | **Đồng bộ Alias Biến Môi Trường `.env.example` / `docker-compose.yml` & Hỗ trợ CIDR trong `TrustedProxies`**:<br>• [config_env.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/config_env.rs#L40-L73) & `#L125-L196` hỗ trợ đầy đủ `GATEWAY_LISTEN_ADDR`, `METRICS_LISTEN_ADDR`, `JWT_ED25519_PRIVATE_KEY_PEM`, `JWT_ED25519_PUBLIC_KEY_PEM`, `LOCAL_FS_MEDIA_DIR`, `TRUSTED_PROXY_CIDRS`; [real_ip.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/middleware/real_ip.rs#L24-L160) hỗ trợ `IpCidr` IPv4/IPv6; [docker-compose.yml](file:///D:/Project/Idea/chat_videocall/deploy/docker-compose.yml#L267-L269) truyền đủ biến JWT.<br>• Bằng chứng Vòng 3: `3/3` unit tests trong [config_tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/state/config_tests.rs), `6/6` unit tests trong [real_ip_tests.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/middleware/real_ip_tests.rs), và kiểm thử thực tế khởi chạy `chat-gateway.exe` bằng bộ biến alias `.env.example` trong Load Test Nhóm 4 (`160/160` user đăng ký qua `X-Real-IP` từ `127.0.0.1/32` đạt HTTP `201`) đều PASS. | **`VERIFIED / CLOSED`** |
| **`HRK-G3-P2-03`** | `Sev-2 / Major` | **Đồng bộ Cached VoIP Token khi Login, Truyền thật `caller_user_id` & Replay `CallInvite` khi Callee mở `/v1/ws`**:<br>• [call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L60-L67) gọi `_syncCachedVoipToken()` ngay khi khởi tạo trong phiên đã xác thực và khi đăng nhập; [PushKitCallBridge.swift](file:///D:/Project/Idea/chat_videocall/client/ios/Runner/PushKitCallBridge.swift#L293-L312), [IncomingCallPushService.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/IncomingCallPushService.kt#L173-L250) & [MainActivity.kt](file:///D:/Project/Idea/chat_videocall/client/android/app/src/main/kotlin/com/chatvideocall/client/MainActivity.kt#L61-L72) truyền thật `callerUserId`; [ws_dispatch/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/mod.rs#L165-L169) & [domain.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/domain.rs#L219-L250) phát lại `CallInvite` đang `Ringing` (với `pending_sdp_offer: Option<Redacted<String>>` xóa về `None` ngay khi `CallAnswer`).<br>• Bằng chứng Vòng 3: Bài test Live PG18 `offline_callee_receives_replayed_call_invite_on_ws_connect_live_pg` ([push_and_signaling_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/push_and_signaling_test.rs#L465-L517)), [call_events_tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/call_events_tests.rs#L280-L333) và [call_controller_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/call_controller_test.dart#L535-L664) đều PASS. | **`VERIFIED / CLOSED`** |
| **`MED-G3-P2-01` & `LOW-G3-P2-01`** | `Sev-3 / Minor` | **Hiển thị đúng tên đối phương khi gọi đi từ `ChatRoomPage` & Đồng bộ lệnh `install -m 0640` cho `coturn` TLS key**:<br>• [chat_room_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/chat/chat_room_page.dart#L71-L84) tra cứu tiêu đề hội thoại từ `conversationListProvider` để hiển thị trên AppBar và truyền vào `_startCall`.<br>• [release-plan.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/release-plan.md#L118-L125), [rollback-plan.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/rollback-plan.md#L84-L90) và [nginx.conf](file:///D:/Project/Idea/chat_videocall/deploy/nginx/nginx.conf#L15-L21) thay toàn bộ `ln -sf` của `coturn` sang `install -m 0640 -o root -g turnserver`. | **`VERIFIED / CLOSED`** |

---

# Phần III — Báo Cáo Lỗi & Quan Sát Kỹ Thuật Giai Đoạn 3 (`WP-30` Vòng 1 `@ 1b5c64b` → Tái Kiểm Định Vòng 2 `@ 5922baf`)

- **Gói công việc**: `WP-30` (Wave 4 → **Wave 4.2 Tái Kiểm Định Độc Lập Vòng 2**) — Kiểm Định QA Độc Lập Giai Đoạn 3 & Load Test VPS 4 GB (`qa-wp30` → **`qa-wp30-r2` / `agile-qa`**)
- **Baseline Vòng 1**: `main @ 1b5c64b` | **Phản biện Gate 3 Vòng 1 (`WP-31`)**: `main @ 16508b9` / `5bd176f` | **Nghiệm thu Vòng 2**: **`main @ 5922baf`** (hợp nhất 3 nhánh vá lỗi `53fb080`/`0f500b6`, `7e1187a`/`a238b84`, `ecb8397`/`5922baf`)
- **Đối chiếu kiểm toán bảo mật & phản biện Gate 3**: [security-audit-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audit-report.md) (`[SECURITY PASS]`) & [gate-3-phase-3-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-3-phase-3-critique.md)
- **Ngày cập nhật**: `2026-11-24`

## 9. Tổng Hợp Thống Kê Lỗi Giai Đoạn 3 Sau Tái Kiểm Định Vòng 2 (`WP-30` @ `5922baf`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | **3** (`BLK-G3-P3-01`, `BLK-G3-P3-02`, `BLK-G3-P3-03`) | Đã đóng triệt để cả 3 Blocker phản biện Gate 3: đồng bộ `JOIN` `call_join_token` + single-sender `RECONNECT_MEDIA`, `CONSUME` UUID thật + `PRODUCE(source_kind="screen_share")`, và chuẩn hóa `userId` mời gọi + MBB cutover giải phóng `Busy` P2P. |
| **Major (`Sev-2` / High)** | **0** | **3** (`SEC-G3-H01`, `SEC-G3-H02`, `HRK-G3-P3-01`) | Giữ vững 2 bản vá AppSec High (`WP-29`) và đóng `HRK-G3-P3-01` (thu hồi slot SFU `<= 16`, đóng `UdpSocket` & phát `PRODUCER_CLOSED`/`PEER_LEFT` sau grace `3s` khi rớt WS đột ngột). |
| **Minor (`Sev-3` / Medium)** | **0** | **4** (`SEC-G2-M01`, `SEC-G2-M02`, `SEC-G3-M01`, `MED-G3-P3-01`) | Giữ vững 3 bản vá AppSec Medium và đóng `MED-G3-P3-01` (bổ sung `"kind"` + `"source_kind"` vào `PRODUCER_CLOSED`). |
| **Low / Observation (`Sev-4` / Info)** | **0** | **4** (`SEC-G2-L03` Texture `1..=4096`, `SEC-G3-L01`, `SEC-G3-L02`, `OBS-P3-001`) | Đóng luôn `OBS-P3-001` bằng cơ chế chụp đồng bộ `sfu_active_rooms` từ `active_room_count()` bên trong `Mutex<SfuRoomRegistry>` (`sfu_active_rooms 0` sau reap & `8` dưới tải 5.000 WS). |
| **TỔNG LỖI MỞ GĐ3 (`OPEN DEFECTS`)** | **0** | **14** | **Phán quyết `WP-30` Vòng 2 (`5922baf`): `[PASS - ĐẠT DoD]` — `0` lỗi mở, `514/514` bài test tự động & Load Test VPS 4 GB (`Peak RSS = 1.121,98 MiB <= 3.000 MB`, `errors = 0`) đạt `100%`, đủ điều kiện trình `@critic-wp31` duyệt `[APPROVED FOR GATE]`.** |

---

## 10. Hồ Sơ Xác Minh Độc Lập Các Bản Vá Bảo Mật Giai Đoạn 3 (`WP-29` — `VERIFIED / CLOSED`)

| Mã Hạng Mục | Mức Độ Gốc | Nội Dung & Bằng Chứng Xác Minh Thực Nghiệm Độc Lập (`qa-wp30` & `qa-wp30-r2`) | Trạng Thái |
| :--- | :---: | :--- | :---: |
| **`SEC-G2-M01`** | `Sev-3 / Medium` (`CWE-770`) | **Tách giới hạn HTTP Body `64 KiB` JSON vs `26 MiB` `PUT /api/v1/media/{id}/upload-stream`**: Xác minh trên cả [router.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/app/router.rs#L23-L103), [nginx.conf](file:///D:/Project/Idea/chat_videocall/deploy/nginx/nginx.conf#L189-L222), [nginx.docker.conf](file:///D:/Project/Idea/chat_videocall/deploy/nginx/nginx.docker.conf#L186-L221) và chạy Live PG18 `phase3_security_body_and_reports_test` + `phase3_appsec_abuse_test` (`413` cho `> 64 KiB` JSON & sai method; `200 OK` cho `PUT 128 KiB`). | **`VERIFIED / CLOSED`** |
| **`SEC-G2-M02`** | `Sev-3 / Medium` (`CWE-863`) | **Kiểm tra thành viên `conversation_members` trên `POST /api/v1/reports`**: Xác minh trên Live PG18 cả trường hợp người ngoài phòng lẫn trường hợp ghép chéo `(conv_evil, victim_msg_id)` đều bị từ chối đồng nhất `403 FORBIDDEN` (`0` dòng lọt vào `abuse_reports`). | **`VERIFIED / CLOSED`** |
| **`SEC-G2-L03` (Texture)** | `Sev-4 / Low` (`CWE-789`) | **Kẹp cứng kích thước `1..=4096` & trần `64` textures trên 5/5 OS**: Đối soát trực tiếp `gpu_texture_pool.{h,cpp}`, `MacOsGpuTexturePool.swift`, `linux_gpu_texture_pool.cc`, `GpuTexturePool.kt`, `IosGpuTexturePool.swift` — cả 5 OS đều áp `ClampAspectPreserving` trong miền `1..=4096`. | **`VERIFIED / CLOSED`** |
| **`SEC-G3-H01`** | `Sev-2 / High` (`CWE-639` / `CWE-294`) | **Ràng buộc `room_id <-> conversation_id`, chống pre-squat `sfu-*` & giữ vết thu hồi `330s` xuyên chu kỳ reap `60s`**: Chạy thực nghiệm `phase3_appsec_sfu_hardening_test` (`2/2` ca `sec_g3_h01_*`) trên Live PG18 + `sfu_security_hardening_test` (`chat-sfu-node`) — PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`SEC-G3-H02`** | `Sev-2 / High` (`CWE-918` / `CWE-770`) | **Chặn UDP SSRF (`validate_remote_udp_addr`) & hạn ngạch tài nguyên mỗi peer (`4` transports, `4` producers, `64` consumers, chống trùng consumer & rollback `remove_transport`)**: Chạy thực nghiệm `sfu_security_hardening_test` (`2/2` ca `sec_g3_h02_*`) — PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`SEC-G3-M01`, `L01`, `L02`** | `Medium / Low` | **Ngắt tức thì UDP SFU khi `SessionRevoked` (`logout`/`kick`/`revoke`), lọc nguồn UDP `src == expected`, ngẫu nhiên hóa `next_ssrc_seed` & trần `json_params <= 16 KiB`**: Chạy thực nghiệm truyền gói SRTP UDP thật qua `UdpSocket` trên Live PG18 (`sec_g3_m01_and_l02_*` & `sec_g3_l01_and_m01_*`) — PASS `100%`. | **`VERIFIED / CLOSED`** |

---

## 11. Hồ Sơ Nghiệm Thu Độc Lập Vòng 2 Các Phát Hiện Phản Biện Gate 3 (`WP-31` → `5922baf` — `VERIFIED / CLOSED`)

| Mã Phát Hiện | Mức Độ | Giải Pháp Đã Áp Dụng (`53fb080`, `7e1187a`, `ecb8397` → `5922baf`) & Bằng Chứng Thực Nghiệm Vòng 2 (`qa-wp30-r2`) | Trạng Thái |
| :--- | :---: | :--- | :---: |
| **`BLK-G3-P3-01`** | `Sev-1 / Blocker` | **Đồng bộ hợp đồng `JOIN` (`call_join_token`) & loại bỏ bắn đúp `JOIN` khi `RECONNECT_MEDIA` (`US-025` AC#4)**:<br>• Server: `ValidatedSfuControl::parse` ([sfu_types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_types.rs#L150-L219)) tự động chèn `"call_join_token"` vào JSON object `json_params` khi rỗng/thiếu (bảo toàn `device_id`/`reconnect` và trần `<= 16 KiB`).<br>• SDK & Client: `core-sdk` ([session_control.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sfu/session_control.rs), [sfu_event_handlers.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_event_handlers.rs#L199-L272)) luôn chèn token và là tầng duy nhất gửi `JOIN` + khôi phục `CONSUME`/`PRODUCE` + phát `MEDIA_READY`; `GroupCallController._scheduleReconnectWatchdog` ([group_call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_controller.dart#L288-L300)) chỉ giám sát deadline `5s`.<br>• Bằng chứng Vòng 2: `sfu_token_capacity_16_udp_forwarding_kick_reaper_and_restart_live_pg` ([phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L94-L123)), `validated_sfu_control_join_injects_token_*`, `group_call_join_and_reconnect_media_include_call_join_token_in_json_params`, và Flutter tests (`108/108`) đều PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`BLK-G3-P3-02`** | `Sev-1 / Blocker` | **Đồng bộ `CONSUME` UUID thật cho Viewport/Pin/Pause (`US-027` AC#2) & báo hiệu `PRODUCE(source_kind="screen_share")` xuyên tầng (`US-028`/`US-029`)**:<br>• SDK & Client: [sfu_media_sync.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/sfu_media_sync.rs) và [sfu_media_transport_session.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/sfu_media_transport_session.dart) đọc `active_producers` từ `JOIN` & `NEW_PRODUCER`, cấp `recv` transport một lần và gọi `CONSUME` để lưu `consumer_id` UUID RFC-4122 thật; bỏ hoàn toàn chuỗi giả `"vc-*"`/`"audio-*"`.<br>• Screen Share: [screen_share_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/screen_share_controller.dart#L214-L282) ↔ [group_call_local_media_actions.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_local_media_actions.dart#L94-L157) gọi `PRODUCE(kind: "video", source_kind: "screen_share")` + đồng bộ `callUpdateMediaState`; [group_call_media_events.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/group_call_media_events.dart#L21-L138) phân biệt `source_kind` để bật/tắt `ScreenShareStage`.<br>• Bằng chứng Vòng 2: `sfu_viewport_250ms_debounce_real_uuid_consume_screenshare_reconnect_and_kick_work` (`core-sdk`) và [sfu_consume_and_screen_share_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_consume_and_screen_share_test.dart) PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`BLK-G3-P3-03`** | `Sev-1 / Blocker` | **Sửa truyền nhầm `conversationId` khi mời gọi, chống làm sập phòng nhóm đang `active`, và giải phóng phiên P2P cũ sau MBB cutover (`US-026`)**:<br>• [call_invite_candidates_provider.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_invite_candidates_provider.dart) & [call_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/call/call_page.dart#L154-L194) lấy `member.userId` thật (loại trừ `conversationId`, `localUserId`, `peerUserId`).<br>• [group_call_dialogs.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/call/group_call_dialogs.dart#L92-L146) gọi `inviteToActiveGroupCall` khi đang ở phiên SFU `active`, và `_rollbackUpgrade` không bao giờ ghi đè phiên `active`/`reconnectingMedia`.<br>• `CallController.releaseAfterSfuCutover` ([call_controller.dart](file:///D:/Project/Idea/chat_videocall/client/lib/features/call/call_controller.dart#L281-L300)) giải phóng native P2P textures sau `MEDIA_READY`; Server ([sfu_relay.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/sfu_relay.rs#L231-L261)) gọi `release_upgraded_call` ngay khi cả 2 peer P2P đã `JOIN` SFU hoặc khi đóng/reap phòng.<br>• Bằng chứng Vòng 2: `make_before_break_upgrade_and_rollbacks_keep_p2p_alive_live_pg` (xác minh gọi lại P2P ngay sau cutover không bị `Busy`) và [sfu_invite_and_cutover_test.dart](file:///D:/Project/Idea/chat_videocall/client/test/features/call/sfu_invite_and_cutover_test.dart) PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`HRK-G3-P3-01`** | `Sev-2 / Major` | **Thu hồi slot SFU (`<= 16`), đóng `UdpSocket` & phát `PRODUCER_CLOSED`/`PEER_LEFT` khi WebSocket đứt đột ngột**:<br>• [ws_dispatch/mod.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/mod.rs#L234-L285) đặt `schedule_call_disconnect_cleanup` (`DEFAULT_DISCONNECT_CALL_GRACE_DELAY = 3s`, hủy nếu `(user_id, device_id)` đã nối lại hoặc server drain) gọi `evict_device_session` → `SfuMediaBackend::disconnect_device_session` (dọn slot & UDP mà không cấm thiết bị rejoin).<br>• Bằng chứng Vòng 2: `abrupt_ws_disconnect_in_sfu_room_frees_slot_closes_udp_and_emits_peer_left_live_pg` ([phase3_sfu_and_upgrade_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase3_sfu_and_upgrade_test.rs#L226-L327)) và `on_disconnected_evicts_dropped_sfu_peer_and_skips_reconnected_device` PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`MED-G3-P3-01`** | `Sev-3 / Minor` | **Bổ sung `"kind"` & `"source_kind"` vào sự kiện `PRODUCER_CLOSED`**:<br>• `build_producer_closed_events` ([room/types.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/room/types.rs#L215-L236)) phát đầy đủ `{"producer_id", "user_id", "kind", "source_kind"}` đồng nhất với `NEW_PRODUCER`; client tắt đúng `ScreenShareStage` hoặc camera tile cả khi sự kiện lệch thứ tự.<br>• Bằng chứng Vòng 2: `producer_closed_events_include_kind_and_source_kind_and_disconnect_allows_rejoin` (`chat-sfu-node`) + Live PG18 `phase3_sfu_and_upgrade_test` PASS `100%`. | **`VERIFIED / CLOSED`** |
| **`OBS-P3-001`** | `Sev-4 / Observation` | **Đồng bộ tuyến tính tuyệt đối gauge Prometheus `sfu_active_rooms` & ghi nhận đặc tính timer Python trên Windows**:<br>• [router_backend.rs](file:///D:/Project/Idea/chat_videocall/server/sfu-node/src/backend/router_backend.rs#L74-L96) và [probes/repo.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/probes/repo.rs) cập nhật trực tiếp `sfu_active_rooms` từ `SfuRoomRegistry::active_room_count()` **bên trong mutex lock** tại mọi thao tác `allocate_room`, `close_room`, `reap_empty_rooms` và `/metrics`, triệt tiêu hoàn toàn độ lệch dưới churn cao.<br>• Bằng chứng Vòng 2: Live PG18 xác nhận `/metrics` xuất chính xác `sfu_active_rooms 0` sau reap `60s`, và Load Test VPS 4 GB xác nhận `sfu_active_rooms = 8` khớp `8` phòng hoạt động (`375/375` tin nhắn `TEXT` từ Python Windows timer lưu PG18 `100%`, `errors = 0`). | **`VERIFIED / CLOSED`** |

---

# Phần IV — Báo Cáo Lỗi & Quan Sát Kỹ Thuật Giai Đoạn 4 (`WP-42` Vòng 1 @ `6e6b4e4`)

- **Gói công việc**: `WP-42` (Wave 5 — Vòng 1) — Kiểm Định QA Độc Lập Giai Đoạn 4 & Multi-Node Cluster Load Test (`qa-wp42` / `agile-qa`)
- **Baseline kiểm định**: `main @ 6e6b4e4` (sau khi `WP-41` Vòng 2 đạt `[SECURITY PASS - AN TOÀN LÊN PRODUCTION]` @ `40aecfe` / `93d5aa9`)
- **Ngày cập nhật**: `2026-11-24`

## 12. Tổng Hợp Thống Kê Lỗi Giai Đoạn 4 Tại Vòng 1 (`WP-42` @ `6e6b4e4`)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | **0** | Không có lỗi chặn đứng hay lỗ hổng bảo mật trên mã sản xuất Rust / Dart / Swift / Packaging / Backup. |
| **Major (`Sev-2` / High)** | **2** (`BUG-P4-001`, `BUG-P4-002`) | **2** (`SEC-G4-M01`, `SEC-G4-M02`) | Đã xác minh đóng chặt `SEC-G4-M01..M02` (`WP-41`). Mở **2 lỗi `Sev-2`** trong tệp kiểm thử tích hợp & công cụ tải cụm của `WP-37` làm gãy lệnh cổng kiểm thử tự động & cổng tải cụm. |
| **Minor / Low (`Sev-3` / `Sev-4`)** | **0** | **6** (`SEC-G4-L01..L02`, `SEC-G2-L01..L03`, `LOW-G3-P3-01`) | Đã xác minh thực nghiệm đóng trọn vẹn `CLOSE_PRODUCER`, TURN IP-binding, RTP/SDP Fuzzing (`6.000+` mẫu), Texture `1..=4096`, E2EE plaintext guard và Linux AppImage guard. |
| **TỔNG LỖI MỞ GĐ4 (`OPEN DEFECTS`)** | **2** | **8** | **Phán quyết `WP-42` Vòng 1 (`6e6b4e4`): `[FAIL - CẦN SỬA LỖI]` — Cần sửa gọn `BUG-P4-001` & `BUG-P4-002` trước khi đóng dấu `[PASS - ĐẠT DoD]`.** |

---

## 13. Hồ Sơ Chi Tiết Các Lỗi Mở Cần Khắc Phục (`OPEN` — Giao `dev-wp37`)

### `BUG-P4-001` — `[Sev-2 / Major]` Bài kiểm thử tích hợp `phase4_cluster_and_singleflight_test` thất bại tất định `4/4` lượt chạy trên Windows (`Os { code: 10061, kind: ConnectionRefused }`) do tràn hàng đợi Winsock SYN backlog trên runtime đơn luồng (`US-043`, `US-044`)

- **Trạng thái**: **`OPEN`** *(Phát hiện tại `WP-42` Vòng 1 `main @ 6e6b4e4`)*
- **Phân công xử lý**: `agile-developer` (`dev-wp37` — chủ sở hữu tệp kiểm thử `WP-37`)
- **Phân loại CWE / Kỹ thuật**: `CWE-400` / Test Harness Socket Backlog Exhaustion (Windows Winsock `SOMAXCONN = 200` vs single-threaded `#[tokio::test]`)
- **Vị trí tệp**: [phase4_cluster_and_singleflight_test.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/tests/phase4_cluster_and_singleflight_test.rs#L217-L242) (cùng dòng `#L62` và `#L282`)
- **Bước tái lập (100% tất định — `4/4` lượt chạy đều FAIL)**:
  ```powershell
  $env:DATABASE_URL = 'postgres://chat_app:CHANGE_ME_LOCAL_DEV_PASSWORD@127.0.0.1:15432/chat_videocall'
  $env:TEST_REQUIRE_LIVE_DB = '1'
  $env:NO_PROXY = '127.0.0.1,localhost'
  cargo test -j 1 -p chat-gateway --test phase4_cluster_and_singleflight_test --target-dir "$env:TEMP\chat-target" -- --test-threads=1
  ```
- **Kết quả thực tế**:
  ```text
  thread 'cluster_broker_fanout_singleflight_500_coalescing_and_admin_status' panicked at server\gateway\tests\phase4_cluster_and_singleflight_test.rs:234:22:
  GET detail: reqwest::Error { kind: Request, url: "http://127.0.0.1:56879/api/v1/conversations/...", source: hyper_util::client::legacy::Error(Connect, ConnectError("tcp connect error", 127.0.0.1:56879, Os { code: 10061, kind: ConnectionRefused, message: "No connection could be made because the target machine actively refused it." })) }
  ```
- **Nguyên nhân gốc rễ**:
  1. Hàm test dùng `#[tokio::test]` mặc định (`current_thread` đơn luồng) và gọi `join_all(tasks).await` với **`500` request HTTP/1.1 `node_a.http.get(&u).send()` đồng thời** trong cùng một lượt poll trước khi nhường CPU cho task `axum::serve` rút `TcpListener::accept()`.
  2. Vì `node_a.http` chỉ mới có ~4 kết nối ấm trong pool, `hyper` lập tức phát ~496 gói TCP `SYN` mới vào `127.0.0.1:<port>`. Trên Windows 10/11 bản non-Server, Winsock kẹp cứng hàng đợi half-open `SOMAXCONN = 200`, nên ~296 kết nối vượt ngưỡng bị nhân HĐH từ chối bằng cờ `RST` (`WSAECONNREFUSED 10061`) trước khi `accept()` kịp chạy. *(Lưu ý: Trên cụm 2 tiến trình `--release` thực tế với `--concurrency 64`, `chat-gateway` xử lý mượt `500/500` request `200 OK` ở `P95 = 52,25 ms`, chứng tỏ lỗi nằm ở cách bơm socket trong tệp test chứ không phải lỗi `SingleflightCoalescer`)*
- **Hướng khắc phục đề xuất cho `dev-wp37`**:
  - Đổi attribute dòng `282` sang `#[tokio::test(flavor = "multi_thread", worker_threads = 4)]` **và** giới hạn số lượt mở kết nối TCP đồng thời phía client trong `verify_singleflight_and_anti_idor` qua `Arc< tokio::sync::Semaphore >::new(128)` (hoặc khởi động ấm pool kết nối trước khi bắn burst `500` request) để không vượt trần `SOMAXCONN = 200` của Winsock trên Windows mà vẫn kiểm chứng trọn vẹn `delta_total == 500` & `delta_coalesced > 0`.

---

### `BUG-P4-002` — `[Sev-2 / Major]` Công cụ tải cụm `scripts/load-test/phase4_cluster_load_harness.py` thoát mã `1` (`passed = false`, `ws_fanout_ms = 0.0`, `errors = [""]`) do mã hóa sai Protobuf `WirePayload` tag `10`/`12` thay vì `24`/`26` (`US-043`)

- **Trạng thái**: **`OPEN`** *(Phát hiện tại `WP-42` Vòng 1 `main @ 6e6b4e4`)*
- **Phân công xử lý**: `agile-developer` (`dev-wp37` — chủ sở hữu `scripts/load-test/phase4_cluster_load_harness.py`)
- **Phân loại CWE / Kỹ thuật**: `CWE-682` / Wire Protocol Tag Mismatch (`proto/v1/chat_envelope.proto` vs Python Load Harness)
- **Vị trí tệp**: [phase4_cluster_load_harness.py](file:///D:/Project/Idea/chat_videocall/scripts/load-test/phase4_cluster_load_harness.py#L257-L300)
- **Bước tái lập**:
  Khởi chạy 2 tiến trình `chat-gateway` kết nối qua `ClusterBroker` TCP và chạy lệnh chuẩn Nhóm 3:
  ```powershell
  python scripts/load-test/phase4_cluster_load_harness.py --nodes http://127.0.0.1:18081,http://127.0.0.1:18082 --singleflight-burst 500 --telemetry-batches 5 --concurrency 64
  ```
- **Kết quả thực tế**:
  Mặc dù `singleflight_ok = 500`, `singleflight_p95_ms = 52.25`, `telemetry_rejected_pii = true`, `telemetry_accepted = 10`, `regions_discovered = 2`, `turn_ip_bound = true`, script vẫn thất bại ở bước cuối với **`HARNESS_EXIT_CODE = 1`**, `"ws_fanout_ms": 0.0`, `"errors": [""]`, `"passed": false`.
- **Nguyên nhân gốc rễ**:
  1. Tại dòng `259`: `hc.encode_envelope(10, 10, msg_body)` truyền `body_field = 10`, trong khi theo [chat.v1.rs](file:///D:/Project/Idea/chat_videocall/proto/src/generated/chat.v1.rs#L913-L918) trường `SendMessageRequest` mang tag **`24`** (dải `8..19` không tồn tại trong `WirePayload`). Máy chủ `gateway-1` giải mã ra `WirePayload { body: None }` và trả `ErrorFrame(INVALID_INPUT: "WirePayload missing body")` (tag `5`), không phát sự kiện sang `gateway-2`.
  2. Tại dòng `267`: `if body_field == 12: # MessageDelivered` kiểm tra nhầm tag **`12`** thay vì tag **`26`** (`MessageDeliver = 26`).
  3. Tại dòng `262` & `299`: Khi hết `5.0s`, `asyncio.wait_for(...)` ném `asyncio.TimeoutError()` có `str(exc) == ""`, ghi chuỗi rỗng `[""]` vào `report.errors`.
  4. **Bằng chứng đối chứng độc lập của QA**: Khi gửi đúng tag `24` và đọc tag `25`/`26` ngay trên cùng cụm `gateway-1` & `gateway-2` đang chạy, `10/10` tin nhắn xuyên node giao thành công với **`ws_fanout_p50_ms = 26,54 ms`**, **`ws_fanout_p95_ms = 66,76 ms <= 200 ms`** (`PG18_MESSAGES_ROWS = 12`).
- **Hướng khắc phục đề xuất cho `dev-wp37`**:
  - Dòng `259`: đổi `hc.encode_envelope(10, 10, msg_body)` thành `hc.encode_envelope(10, 24, msg_body)`.
  - Dòng `267`: đổi `if body_field == 12:` thành `if body_field == 26:`.
  - Dòng `299`: đổi `report.errors.append(str(exc))` thành `report.errors.append(str(exc) or type(exc).__name__)`.

---

## 14. Hồ Sơ Xác Minh Độc Lập Các Bản Vá Bảo Mật GĐ4 (`WP-41` & Nợ GĐ2–GĐ3 — `VERIFIED / CLOSED`)

| Mã Hạng Mục | Mức Độ Gốc | Nội Dung & Bằng Chứng Xác Minh Thực Nghiệm Độc Lập (`qa-wp42`) | Trạng Thái |
| :--- | :---: | :--- | :---: |
| **`SEC-G4-M01`** | `Sev-2 / Medium` (`CWE-327`) | **Nâng cấp mã hóa bản sao lưu persistent sang AEAD `ChaCha20-Poly1305` + `Argon2id` (`chat-admin-cli backup-seal/open`)**: Chạy thực nghiệm trên binary `--release` (`seal_exit = 0`, `open_exit = 0`, `byte_exact = True`, sửa 1 byte cuối -> `tamper_exit = 1`, `bad_out_exists = False`) + `phase4_appsec_abuse_test` (`4/4` PASS). | **`VERIFIED / CLOSED`** |
| **`SEC-G4-M02`** | `Sev-2 / Medium` (`CWE-345`) | **Khóa cứng `CLUSTER_SHARED_SECRET >= 32` ký tự (cấm `CHANGE_ME`) & HMAC-SHA256 chống giả mạo/replay trên `ClusterBroker` TCP**: Xác minh cả ở tầng `docker compose --profile cluster` (fail-closed `exit 1` khi thiếu biến) lẫn Live PG18 `phase4_appsec_round2_test` (`sec_g4_m02_*` PASS). | **`VERIFIED / CLOSED`** |
| **`SEC-G4-L01` & `SEC-G4-L02`** | `Sev-4 / Low` | **Chặn tuyệt đối `body_text` bản rõ cho mọi `MessageType` trong phòng E2EE (`SEC-G4-L01`) & giữ cổng ngân sách `.AppImage` / cấm `libpipewire` (`SEC-G4-L02`)**: Xác minh bằng `sec_g4_l01_*` trên Live PG18 và diễn tập `verify-package-budgets.sh` trên `dirty.AppDir` (`exit 1`). | **`VERIFIED / CLOSED`** |
| **`SEC-G2-L01..L03` & `LOW-G3-P3-01`** | `Low / Debt` | **TURN IP-binding `:ip_hash_8hex` (`turn_ip_bound = true`), Fuzzing `4.000` RTP + `2.000` SDP (`0` panic), kẹp Texture `1..=4096` 5 OS & `CLOSE_PRODUCER` anti-BOLA**: Toàn bộ `rtp_sdp_fuzz_property_test` (`4/4`), `sfu_close_producer_and_region_test` (`2/2`), `phase4_appsec_abuse_test` (`4/4`) đều PASS `100%`. | **`VERIFIED / CLOSED`** |
