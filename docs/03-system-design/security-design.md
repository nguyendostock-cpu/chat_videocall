# Thiết Kế Bảo Mật Hệ Thống (Security Design — GĐ1 & GĐ2)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Phiên bản**: `1.0` (Bao phủ trọn vẹn Giai đoạn 1 Core Chat & Ops + Giai đoạn 2 Voice/Video 1-1 P2P, TURN L4 SNI, Store Safety & 5-OS Lifecycle)
- **Tác giả**: `agile-security` (`sec-audit`)
- **Ngày cập nhật**: `2026-11-23`
- **Căn cứ kiến trúc khóa cứng**: `A1`–`A4`, `G1-D1`..`G1-D4`, `G2-D1`..`G2-D3`, `G3-P1-D1`..`G3-P1-D2`, `UI-D1`, `ADR-001`..`ADR-008`

---

## 1. Mục tiêu, Phạm vi & Nguyên lý Bảo mật Cốt lõi (Security Principles)

Tài liệu này thiết lập kiến trúc phòng thủ chiều sâu (*Defense-in-Depth*) và mô hình đe dọa *Shift-Left* cho toàn bộ hệ thống trên **5 hệ điều hành Client** và **Modular Monolith Rust trên 1 VPS 2 GB RAM / 2 vCPU (`A1`)**:

1. **Zero Trust tại biên giao thức & Fail-Closed**: Mọi khung tin HTTP/2 REST lẫn Binary WebSocket (`prost` Protobuf + `zstd`) đều bị giới hạn kích thước trước khi cấp phát bộ nhớ, xác thực chữ ký bất đối xứng `Ed25519` (`Algorithm::EdDSA` khóa cứng), đối chiếu thu hồi phiên tức thì `0ms` qua `moka` cache (`revoked_sessions`) và kiểm tra quyền sở hữu đối tượng (*BOLA/RBAC*) kèm chặn hai chiều `user_blocks` (trạng thái lỗi CSDL luôn *fail-closed*).
2. **Zero-PII Telemetry & Ephemeral Signaling**: Không ghi mật khẩu, JWT, Refresh Token, địa chỉ email thô, nội dung tin nhắn, `SDP Offer/Answer`, địa chỉ IP ứng viên `ICE`, `TURN_SHARED_SECRET` hay `push_token`/`voip_push_token` vào log JSON, span tracing hoặc thông báo đẩy. Toàn bộ dữ liệu nhạy cảm trong RAM được bọc bởi kiểu `Redacted<T>` (tự động xóa trắng vùng nhớ qua `Zeroize` khi hủy).
3. **Local-First Single-Writer Sandbox & Tiered Retention (`A2`, `G1-D2`, `G1-D4`)**: Dữ liệu lịch sử dài hạn nằm trong sandbox riêng tư của ứng dụng trên thiết bị người dùng do `core-sdk` (Rust) độc quyền quản lý kết nối ghi SQLite `WAL` (cấm tuyệt đối tiến trình phụ như iOS Notification Service Extension mở ghi chung WAL). Máy chủ chỉ giữ bộ đệm trung chuyển phân vùng theo ngày với **TTL mặc định 14 ngày** (`DROP PARTITION < 50 ms`) và tách toàn bộ tải Media sang Object Storage tương thích S3 qua Presigned URL 3 bước.
4. **Memory Safety & Khóa cứng Ranh giới `unsafe` (`G2-D1`)**: Toàn bộ Rust workspace bật `#[forbid(unsafe_code)]` ở cấp crate; ngoại lệ duy nhất toàn dự án là cầu nối C-FFI `SQLite FTS5` bộ tách từ tiếng Việt `core-sdk/src/storage/fts_vi.rs` được bảo vệ bởi `catch_unwind`, kiểm tra con trỏ `NULL`/tràn số `c_int` và khóa cứng bằng cổng kiểm tra tự động `scripts/check-dependency-policy.{ps1,sh}`.
5. **Phạm vi AI/SLM**: Hệ thống GĐ1–GĐ2 là nền tảng truyền thông thời gian thực thuần túy (**0% thành phần LLM/SLM/RAG/Agentic Tooling** trong luồng sản phẩm), do đó không phát sinh bề mặt tấn công Prompt Injection hay Model Poisoning.

---

## 2. Phân Loại Dữ Liệu & Quy Tắc Bảo Vệ Vòng Đời (Data Classification Matrix)

| Cấp độ | Nhóm dữ liệu tiêu biểu | Lưu trữ (At-Rest) | Truyền tải (In-Transit) | Xử lý trong RAM & Log | Vòng đời & Cơ chế Thu hồi / Xóa |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Cấp 0 — Tối mật (Critical Secrets)** | Khóa riêng `JWT_PRIVATE_PEM` (`Ed25519`), `TURN_SHARED_SECRET`, `APNS_AUTH_KEY_P8`, `FCM_SERVICE_ACCOUNT_JSON`, `S3_SECRET_ACCESS_KEY`, `BACKUP_PASSPHRASE` | Biến môi trường tệp quyền `0600` (`root:root`) nạp qua `systemd EnvironmentFile`; bản sao lưu mã hóa `AES-256-CBC` PBKDF2 `200.000` vòng + `.sha256` | Chỉ truyền nội bộ TLS 1.3 tới S3/APNs/FCM; không bao giờ xuất ra API/WS | Bọc trong `Redacted<T>` (`Debug`/`Display` in `[REDACTED]`, `Zeroize` khi `Drop`); **0%** xuất hiện trên log | Xoay vòng khóa định kỳ; kiểm tra độ dài tối thiểu lúc khởi động (`TURN_SHARED_SECRET >= 16 bytes`) |
| **Cấp 1 — Mật Xác thực (Auth Credentials & Session Material)** | Mật khẩu người dùng, `Access Token` (`EdDSA` 15 phút), `Refresh Token` (30 ngày), khóa phiên Keychain/Keystore | Server: `Argon2id` (`m=19456 KiB, t=2, p=1`), `SHA-256(refresh_token)` trong bảng `devices`. Client: iOS Keychain (`AfterFirstUnlockThisDeviceOnly`), Android Keystore (`EncryptedSharedPreferences`), Linux `libsecret`, Windows Credential Locker, macOS Keychain | TLS 1.3 (`HTTPS` / `WSS`); Refresh Token chỉ gửi tới `/api/v1/auth/refresh` | Mật khẩu thô giải phóng ngay sau `Semaphore(2)` Argon2id; chống timing enumeration bằng `DUMMY_PASSWORD_HASH` | Thu hồi tức thì `0ms` qua `moka` `revoked_sessions` + bảng `revoked_device_events` + phát hiện tái sử dụng Refresh Token (`TOKEN_REUSE`) |
| **Cấp 2 — Nhạy cảm Định danh & Báo hiệu (PII & Ephemeral Signaling)** | `email`, `username`, địa chỉ IP thực, `push_token` / `voip_push_token`, `SDP Offer/Answer` (chứa fingerprint/IP ứng viên), `CallIceCandidate` | `users` & `devices` trên PG18 (`127.0.0.1:5432`). **Không lưu** `SDP` hay `ICE candidate` xuống đĩa hay trong `CallSession` RAM | TLS 1.3 (REST/WS) và `DTLS-SRTP` (WebRTC P2P / TURN-TLS `:443`) | `ValidatedCallInvite` / `ValidatedCallAnswer` / `ValidatedIceCandidate` bọc `Redacted<String>`; log chỉ ghi `RedactedSignalSummary` & `user_id_hash` (16 hex đầu SHA-256) | `SDP`/`ICE` hủy ngay sau khi chuyển tiếp khung WS; Push payload 100% Zero-PII (chỉ mang `call_id`, `conversation_id`, `media_kind`); `DELETE /api/v1/users/me` ẩn danh hóa PII tức thì |
| **Cấp 3 — Nội dung Người dùng (Chat, Media & Call Events)** | `messages.body_text`, `MESSAGE_TYPE_CALL_EVENT`, tệp ảnh/đính kèm (≤ 25 MB), CSDL `SQLite WAL + FTS5` trên thiết bị | Client: Private App Sandbox (`context.filesDir` trên Android, Application Support trên iOS/macOS, XDG Data `0700` trên Linux, `FOLDERID_LocalAppData` trên Windows); lộ trình **SQLCipher + E2EE ở GĐ4 (`G1-D4`)**. Server: PG18 phân vùng ngày + Bucket S3 riêng tư (`nosniff`, `attachment`) | TLS 1.3 cho WS/Presigned S3; `DTLS-SRTP` bắt buộc cho luồng thoại/hình WebRTC 1-1 P2P | Không ghi `body_text` hay `details` báo cáo vi phạm vào `audit_logs` hoặc JSON log | Server tự động `DROP PARTITION` sau **14 ngày** (`A2`, `G1-D2`), S3 Lifecycle xóa object cùng chu kỳ; `message_tombstones` giữ 90–180 ngày đồng bộ xóa/sửa đa thiết bị |
| **Cấp 4 — Dữ liệu Vận hành & Kiểm toán (Ops & Audit)** | `audit_logs` (`action`, `actor_user_id`, `ip_subnet`), chỉ số Prometheus `/metrics`, trạng thái `abuse_reports` | PG18 `audit_logs` & `abuse_reports`; socket quản trị Unix `/run/chat-gateway/admin.sock` (`0660`) | Chỉ truy xuất nội bộ qua loopback `127.0.0.1:9091` hoặc Unix Domain Socket cục bộ | Log định dạng JSON cấu trúc (`tracing-subscriber`), gắn `request_id` / `correlation_id` | Lưu giữ phục vụ điều tra an ninh và tuân thủ Store Safety (`US-006`) |

---

## 3. Sơ Đồ Luồng Dữ Liệu & Ranh Giới Tin Cậy (Data Flow & Trust Boundaries)

```mermaid
flowchart TB
    subgraph TB1["TB-1: Mạng Công Cộng Không Tin Cậy (Public Internet & P2P Peers)"]
        Peer["Thiết bị Đối tác 1-1 P2P<br/>(DTLS-SRTP Direct UDP)"]
    end

    subgraph TB6["TB-6: Sandbox Riêng Tư Thiết Bị 5 OS (Client Private Sandbox)"]
        UI["Flutter FSD UI + Native Call Bridges<br/>(CallKit/PushKit, Android 14+ FGS, WGC, TCC, PipeWire)"]
        SDK["Rust core-sdk (FRB v2)<br/>CallFsm + SdpPolicy + Adaptive WsClient"]
        SQLite[("SQLite WAL + FTS5 vi_norm<br/>(Single-Writer Rust Exclusive)")]
        Vault[("OS Secret Vault<br/>(Keychain / Keystore / Libsecret / CredLocker)")]
        UI <-->|"FRB v2 Typed API"| SDK
        SDK <-->|"Độc quyền Ghi / Pool Đọc"| SQLite
        SDK <-->|"Lưu/Đọc JWT & Refresh Token"| Vault
    end

    subgraph TB2["TB-2: Biên DMZ L4 SNI & TURN Relay (:443 & :3478)"]
        SNI["Nginx Stream ssl_preread (:443 TCP)<br/>Phân luồng theo TLS SNI"]
        Coturn["coturn STUN/TURN (:3478 UDP/TCP, :5349 TURNS)<br/>HMAC-SHA1 TTL 12-24h + denied-peer-ip SSRF"]
        SNI -->|"SNI = turn.domain (:5348 -> :5349)"| Coturn
    end

    subgraph TB3["TB-3: Tầng Ứng Dụng Nội Bộ (L7 Proxy & Rust Modular Monolith)"]
        NginxL7["Nginx L7 TLS 1.3 (:8443)<br/>HSTS, Rate-Limit Sơ bộ, Real-IP Tin cậy"]
        GW["chat-gateway (:8080)<br/>EdDSA JWT + moka Revoke 0ms + GCRA + VSA + CallSignaling"]
        Sync["chat-sync-engine (In-Process)<br/>4-Shard CTE SeqAllocator + Watermark + Tombstone + TTL GC"]
        SNI -->|"SNI = chat.domain (:8443)"| NginxL7
        NginxL7 -->|"HTTP/2 REST & /v1/ws Upgrade"| GW
        GW <-->|"Zero-Hop Trait Calls"| Sync
    end

    subgraph TB4["TB-4: Mặt Phẳng Dữ Liệu & Quản Trị Loopback (127.0.0.1 / Unix Socket)"]
        PG[("PostgreSQL 18.7 (127.0.0.1:5432)<br/>Daily Partitions 14d + SCRAM-SHA-256")]
        Metrics["Prometheus /metrics (127.0.0.1:9091)"]
        AdminSock["Unix Domain Socket (0660)<br/>/run/chat-gateway/admin.sock <- chat-admin-cli"]
        GW <-->|"sqlx Runtime Pool (<= 20 conns)"| PG
        Sync <-->|"Atomic CTE & DROP PARTITION"| PG
        GW --- Metrics
        AdminSock -->|"Lệnh Offline $0 (Rotate/TTL/Reset)"| GW
    end

    subgraph TB5["TB-5: Dịch Vụ Đám Mây Ngoài Qua Circuit Breaker"]
        S3[("S3 / Cloudflare R2 / MinIO<br/>Private Bucket + nosniff + Presigned URL")]
        Push["Apple PushKit/APNs (.p8 ES256)<br/>& Google FCM HTTP v1"]
        GW -->|"SigV4 Presign + Range Magic-Bytes Check"| S3
        GW -->|"Zero-PII VoIP/Cancel Push (Circuit Breaker)"| Push
    end

    SDK <-->|"TLS 1.3 HTTPS & Binary WS (prost + zstd)"| SNI
    UI <-->|"DTLS-SRTP P2P (~80-85%)"| Peer
    UI <-->|"STUN / TURN-TLS :443 Fallback"| Coturn
    UI <-->|"HTTPS PUT/GET Presigned Trực Tiếp"| S3
    Push -->|"Đánh thức Nền Zero-PII"| UI
```

### Kiểm soát bảo mật tại các điểm cắt biên tin cậy (Trust Boundary Crossings)

| Tuyến cắt biên | Giao thức & Cổng | Chốt chặn xác thực & Kiểm soát an toàn bắt buộc |
| :--- | :--- | :--- |
| `TB-6 -> TB-2 -> TB-3` | `TLS 1.3` (`:443 -> :8443 -> :8080`) | HSTS, TLSv1.2/1.3 cipher AEAD, trích xuất IP thực chống giả mạo `X-Forwarded-For` (`middleware/real_ip.rs` chỉ tin tưởng `trusted_proxies`), GCRA Rate Limit kép (IP + User), xác thực `Ed25519` (`Algorithm::EdDSA`) + `moka` `revoked_sessions`. |
| `TB-6 <-> TB-1 / TB-2` | `DTLS-SRTP` P2P hoặc `TURN` (`:3478` / `:443`) | Mã hóa đầu-cuối tầng truyền tải media bằng `DTLS-SRTP` (`sdp_policy.rs` từ chối SDP thiếu `a=fingerprint:`); xác thực TURN bằng `HMAC-SHA1` ngắn hạn (`expires_at:user_id`), chặn hoàn toàn dải IP nội bộ qua `denied-peer-ip` + `is_forbidden_turn_peer_ip`. |
| `TB-3 -> TB-4` | TCP `127.0.0.1:5432`, `:9091`, Unix Socket `0660` | Cổng PG18 và `/metrics` chỉ lắng nghe trên loopback (không mở ra Internet); truy vấn 100% tham số hóa qua `sqlx::query` / `sqlx::query_as`; socket quản trị kiểm tra quyền tệp hệ điều hành `0660` (`chat:chat`). |
| `TB-3 / TB-6 <-> TB-5` | `HTTPS` (`TLS 1.3`) | Presigned PUT khóa cứng `Content-Length` + SHA-256; bước `complete` đọc 4 KiB đầu qua HTTP `Range: bytes=0-4095` kiểm tra Magic Bytes (`infer`) và từ chối HTML/SVG/Script trước khi kích hoạt hiển thị; Push đi qua `CircuitBreaker` độc lập cho APNs và FCM. |

---

## 4. Mô Hình Đe Dọa STRIDE Toàn Diện (GĐ1 + GĐ2)

| Mã | Bề mặt tấn công | Nhóm STRIDE | Kịch bản Đe dọa / Abuse-Case | Kiểm soát Giảm thiểu Kỹ thuật Đã Áp dụng |
| :--- | :--- | :--- | :--- | :--- |
| **TM-01** | REST Auth (`/auth/*`) | **S**poofing / **D**oS | Tấn công vét cạn mật khẩu làm cạn kiệt 2 vCPU bởi phép băm `Argon2id`, hoặc dò sự tồn tại tài khoản qua độ lệch thời gian phản hồi. | Giới hạn tốc độ GCRA `/auth/login <= 5/phút/IP`, `/auth/register <= 3/giờ/IP`; `Semaphore(2)` giới hạn tối đa 2 tác vụ `Argon2id` đồng thời (`spawn_blocking`), trả `503 SERVER_BUSY` nhanh khi vượt ngưỡng; băm giả `DUMMY_PASSWORD_HASH` khi không tìm thấy user để đồng nhất thời gian phản hồi. |
| **TM-02** | REST & WS JWT (`auth_jwt.rs`) | **S**poofing / **E**oP | Giả mạo thuật toán JWT (`alg: none` hoặc hạ cấp đối xứng `HS256` dùng khóa công khai) hoặc tiếp tục dùng JWT 15 phút sau khi thiết bị bị thu hồi / xóa tài khoản. | `Ed25519JwtCodec` khóa cứng `Validation::new(Algorithm::EdDSA)` (`clippy.toml` cấm hàm `Validation::default`); kiểm tra đồng thời trên HTTP middleware, WS `ClientHello` và vòng lặp phiên WS qua `moka` cache `revoked_sessions` + bảng `revoked_device_events`, trả `401 SESSION_REVOKED` và khung `ForceLogout` tức thì (`0ms`). |
| **TM-03** | Refresh Token (`/auth/refresh`) | **S**poofing / **T**ampering | Đánh cắp Refresh Token cũ để duy trì truy cập trái phép song song với người dùng thật. | CSDL chỉ lưu `SHA-256(refresh_token)`; xoay vòng (*Rotation*) mỗi lần làm mới và kiểm tra phát hiện tái sử dụng (`TOKEN_REUSE`) để thu hồi toàn bộ chuỗi phiên thiết bị bị xâm phạm. |
| **TM-04** | REST Conversations, Media & Reports | **E**levation of Privilege (BOLA/IDOR) | Người dùng đã đăng nhập thay đổi `conversation_id`, `media_id` hoặc tự báo cáo chính mình trên `POST /api/v1/reports` để gây nhiễu hàng đợi kiểm duyệt. | Kiểm tra tư cách thành viên `conversation_members` và vai trò `OWNER`/`ADMIN`/`MEMBER` trước mọi thao tác phòng/tin nhắn/tombstone/media; `POST /api/v1/reports` chặn tự báo cáo (`target_user_id == reporter_id -> 400 INVALID_INPUT`) và áp trần GCRA `<= 10/giờ/user`. |
| **TM-05** | Binary WebSocket (`/v1/ws`) | **D**enial of Service | Gửi khung nhị phân khổng lồ hoặc gói nén `zstd` Zip-Bomb (10 KB nén bung thành hàng trăm MB RAM) đánh sập VPS 2 GB RAM; hoặc mở kết nối treo (*Slowloris*) không xác thực. | Cắt khung WS ở `MAX_WS_FRAME_BYTES = 256 KiB`; giải nén `zstd` theo luồng dùng `Read::take(MAX_DECOMPRESSED_BYTES + 1)` (`1 MiB`) ngắt ngay khi vượt ngưỡng; bắt buộc hoàn tất `ClientHello` trong `5s`; giới hạn hàng đợi gửi mỗi phiên + trần bộ đệm toàn cục `global_ws_send_buffer_bytes` ngắt client chậm với mã WS `1008`. |
| **TM-06** | 1-1 Call Signaling (`signaling/**`) | **E**oP / **T**ampering (BOLA/IDOR) | Kẻ tấn công thứ 3 (`Mallory`) đoán hoặc biết `call_id` cố gửi `CallAnswer`, `CallHangup`, `CallReject`, `CallCancel`, `CallIceCandidate` hoặc `CallIceRestart` để cướp hoặc ngắt cuộc gọi 1-1 giữa `Alice` và `Bob`. | `CallRegistry` (`signaling/domain.rs`) xác minh chặt chẽ `session.user_id` là `caller_user_id` hoặc `callee_user_id` hợp lệ theo đúng pha (`Ringing`/`Active`) và khóa cứng `callee_winning_device_id` sau khi nhấc máy; mọi bên thứ 3 bị từ chối với `AppError::Forbidden` (`ErrorCode::Forbidden`). |
| **TM-07** | 1-1 Call Invite & Push (`blocks` + `push`) | **R**epudiation / Harassment Bypass | Kẻ quấy rối lách danh sách chặn (`user_blocks`) để nháy máy đổ chuông CallKit/Full-Screen Intent liên tục trên điện thoại nạn nhân, hoặc bị chặn một chiều nhưng gọi ngược chiều. | Kiểm tra chặn **hai chiều** (`(blocker_id = A AND blocked_id = B) OR (blocker_id = B AND blocked_id = A)`) ở cả 2 lớp độc lập: `FacadeDirectRoomChecker::verify_direct_call_allowed` (từ chối `CallInvite` với `FORBIDDEN`) và `PgPushRepository::is_blocked_either_way` trong `PushDispatcher` (*fail-closed* khi lỗi DB, `attempted = 0`), kết hợp trần GCRA `CallInitiateUser <= 5/phút`. |
| **TM-08** | WebRTC Media Plane (`core-sdk/call_fsm`) | **I**nformation Disclosure / **T**ampering | Nghe lén luồng thoại/hình P2P trên mạng Wi-Fi công cộng, tấn công hạ cấp SDP không mã hóa, hoặc xung đột gọi đồng thời (*Glare*) gây treo trạng thái máy hữu hạn. | Bắt buộc `DTLS-SRTP` (`sdp_policy.rs` kiểm tra chứng chỉ fingerprint hợp lệ và áp chính sách Opus DTX/FEC/RED); bộ phân xử Glare tất định (`Uuid(user_a) < Uuid(user_b)` trong cửa sổ `< 500 ms`) tự động hủy nhánh thua bằng `GLARE_LOST` và dọn chuông sau `45s` (`CallTimeout`). |
| **TM-09** | `coturn` STUN/TURN & L4 SNI (`:3478`, `:443`) | **E**oP / SSRF / Relay Abuse | Lợi dụng máy chủ TURN làm proxy mở (*Open Relay*) quét cổng mạng nội bộ `127.0.0.1:5432` (PG18), `:8080`, `:9091`, metadata đám mây `169.254.169.254`, CGNAT `100.64.0.0/10` hoặc IPv4-mapped IPv6 `::ffff:127.0.0.1`. | Xác thực `use-auth-secret` `HMAC-SHA1` ngắn hạn (`GET /api/v1/calls/ice-servers`, GCRA `<= 10/phút/user`); `turnserver.conf` bật `no-multicast-peers`, `denied-peer-ip` cho loopback/RFC1918/CGNAT/link-local/ULA, giới hạn `user-quota=12`, `max-bps=1500000`, chạy `network_mode: bridge` cô lập khỏi loopback host, kết hợp hàm kiểm tra `is_forbidden_turn_peer_ip` (hỗ trợ bóc tách `to_ipv4_mapped()`). |
| **TM-10** | PushKit / APNs & FCM + Native 5 OS | **I**nformation Disclosure / OS Ban | Rò rỉ tên người gọi, nội dung cuộc trò chuyện hoặc SDP qua máy chủ Apple/Google; hoặc iOS chấm dứt ứng dụng (*VoIP Ban*) do nhận PushKit nhưng không báo CallKit kịp thời; hoặc crash `SecurityException` trên Android 14+. | Payload Push 100% **Zero-PII** (chỉ chứa `call_id`, `conversation_id`, `media_kind`, timestamp); `PushKitCallBridge.swift` thực thi quy tắc **Unconditional Report-Then-End** đồng bộ ngay trong callback PushKit; `CallForegroundService.kt` kiểm tra bitmask quyền runtime (`RECORD_AUDIO`/`CAMERA`) và `canUseFullScreenIntent` trước khi gọi `startForeground`. |
| **TM-11** | S3 Presigned Media & Image Processing | **T**ampering / **D**oS / Stored XSS | Giả mạo tệp `.html`/`.svg` chứa JavaScript thành `.png` để kích hoạt Stored XSS khi người nhận mở URL, gửi ảnh kích thước giải nén cực lớn (*Image Decompression Bomb* `50000x50000`) gây tràn RAM Client/Server, hoặc vượt hạn ngạch dung lượng ngày. | Quy trình 3 bước: (1) kiểm tra kích thước khai báo `<= 25 MiB`, ảnh chính `<= 8192x8192`, thumbnail `<= 1024x1024` / `512 KiB` (`image_guard.rs`) và cập nhật hạn ngạch nguyên tử `user_media_quotas <= 100 MiB/ngày` bằng 1 câu SQL duy nhất; (2) Presigned PUT khóa `Content-Length`; (3) `/complete` tải 4 KiB đầu của cả tệp chính và thumbnail để đối chiếu Magic Bytes (`infer`), quét chặn thẻ `<!doctype`/`<html`/`<svg`/`<script` và xóa ngay object vi phạm (`410 MEDIA_EXPIRED`), kèm header bucket `X-Content-Type-Options: nosniff` + `Content-Disposition: attachment`. |
| **TM-12** | Client SQLite WAL & FTS5 (`fts_vi.rs`) | **T**ampering / Memory Corruption / Data Leak | Tiêm toán tử FTS5 (`NEAR`, `OR`, dấu ngoặc kép) gây lỗi cú pháp truy vấn cục bộ; lỗi bộ nhớ C-FFI trong bộ tách từ tiếng Việt; hoặc rò rỉ dữ liệu sandbox qua cơ chế sao lưu đám mây tự động của điện thoại. | `sanitize_fts5_query` lọc bỏ toán tử logic, giới hạn 32 từ khóa và bọc kép `"term"*`; `fts_vi.rs` bọc mọi callback C bằng `catch_unwind`, kiểm tra `NULL`/độ dài âm và giải phóng `sqlite3_stmt` trên mọi nhánh lỗi; `AndroidManifest.xml` đặt `android:allowBackup="false"`, `PlatformStorageChannel.kt` khóa đường dẫn CSDL vào `context.filesDir` nội bộ. |

---

## 5. Đối Chiếu Chuẩn OWASP ASVS v4.0.3 (L2) & OWASP API Security Top 10 (2023)

### 5.1. Ánh xạ OWASP API Security Top 10 (2023)

| Hạng mục OWASP API Top 10 (2023) | Trạng thái | Đối sách Kiến trúc & Mã nguồn Thực thi |
| :--- | :---: | :--- |
| **API1:2023 — Broken Object Level Authorization (BOLA)** | **ĐẠT** | Mọi truy vấn phòng chat, đồng bộ delta, thu hồi/sửa tin nhắn, tải media và điều khiển cuộc gọi 1-1 (`CallRegistry`) đều ràng buộc `AuthenticatedUser.user_id` với quyền sở hữu/thành viên thực tế trong CSDL/RAM. |
| **API2:2023 — Broken Authentication** | **ĐẠT** | `Argon2id` + `Semaphore(2)`, `Ed25519` (`EdDSA` khóa cứng), xoay vòng Refresh Token băm SHA-256 phát hiện tái sử dụng, thu hồi phiên `0ms` qua `moka` + `ForceLogout` WS, xác minh lại mật khẩu hiện tại trước khi `DELETE /api/v1/users/me`. |
| **API3:2023 — Broken Object Property Level Authorization** | **ĐẠT** | Dùng DTO định kiểu tĩnh riêng biệt cho từng request/response (`serde` + `prost`), không gắn trực tiếp JSON người dùng vào model bảng SQL; ẩn hoàn toàn `password_hash`, `refresh_token_hash`, `push_token` khỏi mọi DTO đầu ra. |
| **API4:2023 — Unrestricted Resource Consumption** | **ĐẠT** | Bộ giới hạn tốc độ GCRA đa tầng (`LoginIp`, `RegisterIp`, `SendMsgUser`, `PresignMediaUser`, `AbuseReportUser`, `IceServersUser`, `CallInitiateUser`), trần khung WS `256 KiB` / giải nén `1 MiB`, hạn ngạch media `100 MiB/ngày/user`, `MAX_ACTIVE_CALLS = 4096`, `PgPool <= 20` kết nối, `coturn` `max-bps` & `total-quota`. |
| **API5:2023 — Broken Function Level Authorization** | **ĐẠT** | Phân quyền rõ vai trò `OWNER` / `ADMIN` / `MEMBER` cho quản trị nhóm; tách hẳn các tác vụ quản trị hệ thống (đặt lại mật khẩu khẩn cấp, xoay khóa, thay đổi TTL, xuất báo cáo) sang binary cục bộ `chat-admin-cli` qua Unix Domain Socket `0660` (0% endpoint admin mở trên HTTP công cộng). |
| **API6:2023 — Unrestricted Access to Sensitive Business Flows** | **ĐẠT** | Cờ `ALLOW_PUBLIC_SIGNUP=false` mặc định bảo vệ cộng đồng kín bằng mã mời có giới hạn lượt dùng/thời hạn; chặn 2 chiều `user_blocks` trên tin nhắn trực tiếp, lời mời gọi và thông báo đẩy VoIP; giới hạn tốc độ tạo phòng, tải tệp, báo cáo vi phạm và khởi tạo cuộc gọi. |
| **API7:2023 — Server Side Request Forgery (SSRF)** | **ĐẠT** | Server không nhận URL tùy ý từ người dùng để tải tài nguyên; `coturn` chặn dải IP nội bộ qua `denied-peer-ip` + `no-multicast-peers` và hàm `is_forbidden_turn_peer_ip` chặn loopback, RFC1918, CGNAT `100.64.0.0/10`, link-local `169.254.0.0/16` & `fe80::/10`, ULA `fc00::/7`, multicast và IPv4-mapped IPv6 `::ffff:0:0/96`. |
| **API8:2023 — Security Misconfiguration** | **ĐẠT** | Nginx `1.30.7-alpine` bật TLS 1.3, HSTS, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, ẩn phiên bản `server_tokens off`; `systemd` bật `NoNewPrivileges=yes`, `ProtectSystem=strict`, `ProtectHome=yes`, `MemoryMax=450M`; phản hồi lỗi chuẩn hóa qua `AppError` không lộ stack trace hay lỗi SQL thô. |
| **API9:2023 — Improper Inventory Management** | **ĐẠT** | Toàn bộ hợp đồng giao tiếp định nghĩa tập trung theo phiên bản `/api/v1/*` và `/v1/ws` (`proto/v1/*.proto`); các tính năng GĐ3 (SFU Group Call) bị khóa tường minh bằng mã lỗi `phase_unimplemented` (`ws_dispatch/signaling.rs`), không phơi bày endpoint thử nghiệm bỏ quên. |
| **API10:2023 — Unsafe Consumption of APIs** | **ĐẠT** | Mọi tích hợp hướng ngoại (S3/R2/MinIO, Apple APNs/PushKit, Google FCM) đều đặt timeout chặt (`5s–10s`), giới hạn kích thước đọc (`Range` 4 KiB cho S3), kiểm tra mã trạng thái và bảo vệ bởi `CircuitBreaker` tự động ngắt mạch khi đối tác suy giảm. |

### 5.2. Baseline OWASP ASVS v4.0.3 (Mức L2)

- **V2 & V3 (Authentication & Session Management)**: Mật khẩu tối thiểu 8–128 ký tự kiểm tra độ phức tạp, băm `Argon2id` chuẩn OWASP, JWT `EdDSA` ngắn hạn 15 phút gắn `did` (Device ID) + `jti`, thu hồi tức thì đa kênh (HTTP + WS).
- **V4 & V5 (Access Control & Input Validation)**: Kiểm tra độ dài UTF-8, UUID không rỗng (`!is_nil()`), lọc ký tự điều khiển (`sanitize_reason`), truy vấn SQL tham số hóa 100% (`0` nối chuỗi SQL động từ đầu vào người dùng), làm sạch truy vấn FTS5.
- **V6 & V8 (Cryptography & Data Protection)**: Sử dụng thư viện mật mã đã kiểm chứng (`ed25519-dalek`, `argon2`, `sha2`, `rustls`, `DTLS-SRTP`), CSPRNG hệ điều hành (`OsRng`/`getrandom`), bọc `Redacted<T>` + `Zeroize`, lưu token Client trong Keychain/Keystore phần cứng và vô hiệu hóa sao lưu tự động Android.
- **V7, V12 & V14 (Error/Logging, Files & Configuration)**: Nhật ký JSON Zero-PII, kiểm tra hai chiều kích thước ảnh + Magic Bytes chống giả mạo MIME, phân tách tiến trình phi đặc quyền (`User=chat`) và hạn mức cgroup cứng.

---

## 6. Cổng Quét Bảo Mật Tự Động DevSecOps (Automated Security Gates)

Quy trình CI/CD (`.github/workflows/ci.yml` và bộ script kiểm định cục bộ) thực thi **5 cổng chặn cứng (Fail-Fast Gates)** trước mọi đợt hợp nhất mã và phát hành Gate 3:

1. **Cổng 1 — SAST & Khóa Cứng AST Linter (`Cargo.toml` + `clippy.toml`)**:
   - Lệnh thực thi: `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`.
   - Cấm tuyệt đối ở cấp AST (`disallowed-methods` / lints): `jsonwebtoken::Validation::default` (chống quên khóa thuật toán JWT), `unwrap()`, `expect()`, `panic!()`, `todo!()`, `dbg!()`, `println!()` trong mã nguồn sản phẩm; ép hàm nhỏ gọn (`<= 60` dòng, `cognitive_complexity <= 15`) giúp mọi nhánh kiểm tra bảo mật luôn minh bạch, dễ kiểm toán.
2. **Cổng 2 — Cổng Kiến Trúc, Ranh Giới Tầng & Độc Quyền `unsafe` (`scripts/check-dependency-policy.{ps1,sh}`)**:
   - Quét toàn bộ workspace đảm bảo mọi crate giữ `#[forbid(unsafe_code)]`, chỉ cho phép duy nhất `core-sdk/src/storage/fts_vi.rs` (và tệp sinh tự động `frb_generated.rs`) chứa chỉ thị `unsafe`; phát hiện bất kỳ từ khóa `unsafe` mới nào lập tức trả mã thoát khác `0`.
   - Khóa ranh giới phụ thuộc một chiều: `chat-common` không phụ thuộc ngược lên `gateway`/`sync-engine`; `core-sdk` không kéo `axum`/`sqlx`; Flutter `client/lib/**` tuân thủ FSD 6 tầng và **cấm tuyệt đối** nhập các gói mạng/lưu trữ ngoài luồng (`isar`, `hive`, `sqflite`, `dio`, `http`, `get`, `bloc`) nhằm đảm bảo 100% luồng mạng, lưu trữ và mật mã đi qua lõi Rust đã kiểm toán.
3. **Cổng 3 — SCA & Kiểm Toán Phụ Thuộc (`Cargo.lock` & `client/pubspec.lock`)**:
   - Khóa phiên bản tất định (`--locked`), rà soát lỗ hổng đã công bố qua cơ sở dữ liệu RustSec (`cargo audit`) và kiểm tra cây phụ thuộc bắc cầu (`cargo tree`) đối với các thư viện mật mã/mạng trọng yếu (`rustls`, `ed25519-dalek`, `argon2`, `sqlx`, `axum`, `tokio-tungstenite`, `zstd`).
4. **Cổng 4 — Quét Bí Mật Tĩnh & Kiểm Chứng Zero-PII (Secret Scan & Log Hygiene)**:
   - Quét mẫu biểu thức chính quy trên toàn bộ tệp theo dõi Git (`git ls-files`) chặn khóa riêng tư (`BEGIN PRIVATE KEY`, `BEGIN RSA/EC/OPENSSH PRIVATE KEY`), token cứng (`AKIA...`, `AIza...`, `ghp_...`, chuỗi khóa sản phẩm ngoài `.env.example` giá trị mẫu `CHANGE_ME_*`).
   - Kiểm thử tự động thu thập luồng `tracing` JSON thực tế khẳng định `0%` rò rỉ mật khẩu, JWT, `TURN_SHARED_SECRET`, `SDP` hay `push_token`.
5. **Cổng 5 — Kiểm Thử Xâm Nhập & Abuse-Case Động Trên PostgreSQL 18 Thực Tế**:
   - Chạy trực tiếp trên cụm PostgreSQL 18.7 + MinIO thật (`TEST_REQUIRE_LIVE_DB=1`):
     - GĐ1: `security_and_quota_test.rs` (Zip-Bomb, `SESSION_REVOKED`, Race-condition Quota `100 MiB`), `media_security_and_zero_pii_test.rs` (Image Bomb `> 8192x8192`, Spoofed HTML-in-PNG Magic Bytes, Zero-PII Logs).
     - GĐ2: `phase2_appsec_abuse_test.rs` (BOLA/IDOR người thứ 3 can thiệp cuộc gọi 1-1 ở cả pha `Ringing` và `Active`, chặn hai chiều `user_blocks` trên `CallInvite` & `PushDispatcher`, biên địa chỉ SSRF IPv4-mapped IPv6/CGNAT/ULA/Link-Local/Multicast, thu hồi phiên `401 SESSION_REVOKED` trên `/calls/ice-servers` & `/reports`, chống tự báo cáo chính mình và vệ sinh Zero-PII trên toàn bộ phản hồi lỗi/nhật ký).
