# Thiết Kế Bảo Mật Hệ Thống (Security Design — GĐ1, GĐ2 & GĐ3)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Phiên bản**: `2.0` (Bao phủ trọn vẹn Giai đoạn 1 Core Chat & Ops + Giai đoạn 2 Voice/Video 1-1 P2P, TURN L4 SNI, Store Safety & 5-OS Lifecycle + **Giai đoạn 3 Group Call 3–16 Zero-Decryption SFU, Make-Before-Break P2P→SFU, Viewport SVC, 5-OS Screen Share & Route-Scoped Body/Report Guards**)
- **Tác giả**: `agile-security` (`sec-audit` / `sec-audit-p3`)
- **Ngày cập nhật**: `2026-11-24`
- **Căn cứ kiến trúc khóa cứng**: `A1`–`A4`, `G1-D1`..`G1-D4`, `G2-D1`..`G2-D3`, `G3-P1-D1`..`G3-P1-D2`, `G3-P2-D1`..`G3-P2-D2`, `UI-D1`, `ADR-001`..`ADR-009`

---

## 1. Mục tiêu, Phạm vi & Nguyên lý Bảo mật Cốt lõi (Security Principles)

Tài liệu này thiết lập kiến trúc phòng thủ chiều sâu (*Defense-in-Depth*) và mô hình đe dọa *Shift-Left* cho toàn bộ hệ thống trên **5 hệ điều hành Client** và **Modular Monolith Rust trên VPS phân tầng 2 GB RAM (GĐ1–GĐ2) → 4 GB RAM (`<= 3.000 MB` Peak RSS, GĐ3 — `A1`, `G3-P2-D2`)**:

1. **Zero Trust tại biên giao thức, Route-Scoped Limits & Fail-Closed**: Mọi khung tin HTTP/2 REST (`64 KiB` mặc định cho toàn bộ JSON API, tách biệt `26 MiB` độc quyền cho `PUT /api/v1/media/{media_id}/upload-stream` theo `SEC-G2-M01`) lẫn Binary WebSocket (`prost` Protobuf + `zstd` `<= 256 KiB` nén / `<= 1 MiB` giải nén) đều bị giới hạn kích thước trước khi cấp phát bộ nhớ, xác thực chữ ký bất đối xứng `Ed25519` (`Algorithm::EdDSA` khóa cứng cho cả `AccessToken` 15 phút và `CallJoinToken` `<= 5 phút`), đối chiếu thu hồi phiên tức thì `0ms` qua `moka` cache (`revoked_sessions`) và kiểm tra quyền sở hữu đối tượng (*BOLA/RBAC*) kèm chặn hai chiều `user_blocks` (trạng thái lỗi CSDL luôn *fail-closed*).
2. **Zero-Decryption SFU Media Plane (`ADR-009`) & Zero-PII Telemetry**: Crate `chat-sfu-node` (`server/sfu-node`) định tuyến gói UDP RTP/SRTP dựa thuần túy trên tiêu đề không mã hóa `RFC 3550` (12 byte cố định + CSRC) và phần mở rộng `RFC 8285` (`RFC 6464` Audio-Level & SVC layer descriptor) với **0% giải mã payload SRTP** trên máy chủ (sẵn sàng trực tiếp cho `SFrame` E2EE ở GĐ4). Không ghi mật khẩu, JWT, Refresh Token, `CallJoinToken`, `SFU_SIGNING_SECRET`, địa chỉ email thô, nội dung tin nhắn, `SDP Offer/Answer`, địa chỉ IP ứng viên `ICE`, `TURN_SHARED_SECRET` hay `push_token`/`voip_push_token` vào log JSON, span tracing hoặc thông báo đẩy. Toàn bộ bí mật trong RAM được bọc bởi `Redacted<T>` (`Zeroize` khi hủy).
3. **Local-First Single-Writer Sandbox & Tiered Retention (`A2`, `G1-D2`, `G1-D4`)**: Dữ liệu lịch sử dài hạn nằm trong sandbox riêng tư của ứng dụng trên thiết bị người dùng do `core-sdk` (Rust) độc quyền quản lý kết nối ghi SQLite `WAL` (cấm tuyệt đối tiến trình phụ như iOS Notification Service Extension hay Broadcast Extension mở ghi chung WAL). Máy chủ chỉ giữ bộ đệm trung chuyển phân vùng theo ngày với **TTL mặc định 14 ngày** (`DROP PARTITION < 50 ms`) và tách tải Media sang Object Storage tương thích S3 qua Presigned URL 3 bước.
4. **Memory Safety, `0` OpenSSL & Khóa cứng Ranh giới `unsafe` (`G2-D1`, `ADR-009`)**: Toàn bộ Rust workspace (bao gồm `chat-sfu-node`) bật `#[forbid(unsafe_code)]` và `0` phụ thuộc `openssl`/`openssl-sys`; ngoại lệ `unsafe` duy nhất toàn dự án là cầu nối C-FFI `SQLite FTS5` `core-sdk/src/storage/fts_vi.rs` (+ wrapper mã tự sinh `frb_generated.rs`), được khóa cứng bằng cổng kiểm tra tự động `scripts/check-dependency-policy.{ps1,sh}`.
5. **5-OS Screen Share Privacy-by-Design (`US-028`, `US-029`, `ADR-009`)**: Tiền kiểm quyền hệ điều hành minh bạch trước khi thu hình (`CGPreflightScreenCaptureAccess` trên macOS chống phát màn hình trống; GIO `GDBus` bất đồng bộ `org.freedesktop.portal.ScreenCast` trên Wayland xử lý Cancel/thiếu gói không treo UI; trình tự bắt buộc Consent → `startForeground(FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` → `getMediaProjection` trên Android 14+; loại trừ cửa sổ tự thân và tự dừng tức thì khi đóng nguồn chia sẻ), đồng thời kẹp cứng kích thước `Texture` GPU trong biên `1..=4096` (`<= 64` textures đồng thời) trên cả 5 OS (`SEC-G2-L03`).
6. **Phạm vi AI/SLM**: Hệ thống GĐ1–GĐ3 là nền tảng truyền thông thời gian thực thuần túy (**0% thành phần LLM/SLM/RAG/Agentic Tooling** trong luồng sản phẩm), không phát sinh bề mặt tấn công Prompt Injection hay Model Poisoning.

---

## 2. Phân Loại Dữ Liệu & Quy Tắc Bảo Vệ Vòng Đời (Data Classification Matrix)

| Cấp độ | Nhóm dữ liệu tiêu biểu | Lưu trữ (At-Rest) | Truyền tải (In-Transit) | Xử lý trong RAM & Log | Vòng đời & Cơ chế Thu hồi / Xóa |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Cấp 0 — Tối mật (Critical Secrets)** | `JWT_PRIVATE_PEM` / `JWT_ED25519_SEED_HEX`, `SFU_SIGNING_SECRET`, `TURN_SHARED_SECRET`, `APNS_PRIVATE_KEY_PEM`, `FCM_SERVICE_ACCOUNT_JSON`, `S3_SECRET_ACCESS_KEY`, `BACKUP_ENCRYPTION_PASSPHRASE` | Biến môi trường tệp quyền `0600` (`root:root`) nạp qua `systemd EnvironmentFile`; bản sao lưu mã hóa `AES-256-CBC` PBKDF2 `200.000` vòng + `.sha256` | Chỉ truyền nội bộ TLS 1.3 tới S3/APNs/FCM; không bao giờ xuất ra API/WS | Bọc trong `Redacted<T>` (`Debug`/`Display` in `[REDACTED]`, `Zeroize` khi `Drop`); **0%** xuất hiện trên log | Xoay vòng khóa định kỳ; `CallJoinTokenSigner` xóa trắng seed/PKCS#8 trên stack ngay sau khi khởi tạo `EncodingKey` |
| **Cấp 1 — Mật Xác thực & Ủy quyền Phiên (Auth & Call Tokens)** | Mật khẩu người dùng, `Access Token` (`EdDSA` 15 phút), `Refresh Token` (30 ngày), **`CallJoinToken` (`EdDSA` `60..=300s`)**, khóa phiên Keychain/Keystore | Server: `Argon2id` (`m=19456 KiB, t=2, p=1`), `SHA-256(refresh_token)` trong `user_devices`; `CallJoinToken` không lưu đĩa. Client: OS Vault (Keychain / Keystore / `libsecret` / CredLocker); `TokenState` trong `core-sdk` bọc `SecretString` | TLS 1.3 (`HTTPS` / `WSS`); `CallJoinToken` chỉ truyền trong body `POST /calls/{id}/sfu-token`, `CallUpgradeToSfu` & `SfuControlRequest(JOIN)` | Mật khẩu thô giải phóng ngay sau `Semaphore` Argon2id; `ValidatedSfuControl` & `RedactedSignalSummary` che kín `call_join_token` | Thu hồi tức thì `0ms` qua `moka` `revoked_sessions`; `CallJoinToken` hết hạn cứng `<= 5 phút`, ràng buộc `(room_id, sub, did, iss, aud)` và bị chặn tức thì `< 3s` bởi `kicked_users` khi xóa thành viên |
| **Cấp 2 — Nhạy cảm Định danh & Báo hiệu (PII & Ephemeral Signaling)** | `email`, `username`, địa chỉ IP thực, `push_token` / `voip_push_token`, `SDP Offer/Answer`, `CallIceCandidate`, `SfuControlRequest.json_params`, danh sách cửa sổ Screen Share | `users` & `user_devices` trên PG18 (`127.0.0.1:5432`). **Không lưu** `SDP`, `ICE candidate`, thông số transport SFU hay tiêu đề cửa sổ chia sẻ màn hình xuống đĩa | TLS 1.3 (REST/WS) và `DTLS-SRTP` (WebRTC P2P / TURN-TLS `:443` / SFU UDP `:40000-49999`) | `RedactedSignalSummary` chỉ ghi độ dài byte (`json_params_len`, `json_result_len`) & `user_id_hash`; không ghi nội dung SDP/IP/token | `SDP`/`ICE` hủy ngay sau khi chuyển tiếp; phòng SFU rỗng `<= 1` người tự thu hồi sau `60s`; `DELETE /api/v1/users/me` ẩn danh hóa PII tức thì |
| **Cấp 3 — Nội dung Người dùng, Luồng SRTP & Khung Hình Screen Share** | `messages.body_text`, tệp đính kèm (≤ 25 MB), CSDL `SQLite WAL + FTS5`, gói `SRTP` thoại/hình nhóm 3–16, bộ đệm khung hình Screen Share (`CVPixelBuffer`/D3D11/`Surface`/RGBA) | Client: Private App Sandbox (`context.filesDir`, Application Support, XDG `0700`, `LocalAppData`). Server: PG18 phân vùng ngày + Bucket S3 riêng tư; **SFU 0% lưu trữ & 0% giải mã SRTP** | TLS 1.3 (WS/S3); `DTLS-SRTP` bắt buộc cho cả P2P 1-1 lẫn SFU 3–16 (SFU chuyển tiếp nguyên vẹn ciphertext SRTP) | Khung hình Screen Share/Video nằm trong `GpuTexturePool` (`1..=4096`), không đi qua FFI `flutter_rust_bridge` và được giải phóng ngay khi dừng chia sẻ / đóng phòng | Server `DROP PARTITION` sau **14 ngày**; bộ đệm GPU Texture hủy tức thì khi nhận `onCaptureSourceClosed` / `stopScreenShare` / `dispose` |
| **Cấp 4 — Dữ liệu Vận hành & Kiểm toán (Ops & Audit)** | `audit_logs`, chỉ số Prometheus `/metrics` (gồm `sfu_active_rooms`, `sfu_active_participants`, `sfu_paused_consumers`, `sfu_active_workers`), `abuse_reports` | PG18 `audit_logs` & `abuse_reports`; socket quản trị Unix `/run/chat-server/admin.sock` (`0660`) | Chỉ truy xuất nội bộ qua loopback `127.0.0.1:9091` hoặc Unix Domain Socket cục bộ | Log JSON cấu trúc (`tracing-subscriber`), gắn `request_id` / `conn_id` | Lưu giữ phục vụ điều tra an ninh và tuân thủ Store Safety (`US-006`) |

---

## 3. Sơ Đồ Luồng Dữ Liệu & Ranh Giới Tin Cậy Giai Đoạn 1–3 (Data Flow & Trust Boundaries)

```mermaid
flowchart TB
    subgraph TB1["TB-1: Mạng Công Cộng Không Tin Cậy (Public Internet & P2P/SFU Media)"]
        Peer["Thiết bị Đối tác 1-1 P2P / 3-16 Group Peers<br/>(DTLS-SRTP Encrypted Media)"]
    end

    subgraph TB6["TB-6: Sandbox Riêng Tư Thiết Bị 5 OS (Client Private Sandbox)"]
        UI["Flutter FSD UI (UI-D1 Adaptive) + Native Call & ScreenShare Bridges<br/>(CallKit/PushKit, Android 14+ FGS/MediaProjection, WGC DPI v2, macOS TCC, Wayland Portal)"]
        TexPool["5-OS GpuTexturePool<br/>(Clamp 1..=4096, <= 64 Textures, Zero FFI Frame Copy)"]
        SDK["Rust core-sdk (FRB v2)<br/>CallFsm + SfuSessionManager (MBB <= 1.5s) + ViewportController + ScreenShareFsm"]
        SQLite[("SQLite WAL + FTS5 vi_norm<br/>(Single-Writer Rust Exclusive, 0 Extension WAL)")]
        Vault[("OS Secret Vault<br/>(Keychain / Keystore / Libsecret / CredLocker)")]
        UI <-->|"MethodChannel / EventChannel"| TexPool
        UI <-->|"FRB v2 Control Plane Only"| SDK
        SDK <-->|"Độc quyền Ghi / Pool Đọc"| SQLite
        SDK <-->|"Lưu/Đọc JWT & Refresh Token"| Vault
    end

    subgraph TB2["TB-2: Biên DMZ L4 SNI & TURN Relay (:443 & :3478)"]
        SNI["Nginx Stream ssl_preread (:443 TCP)<br/>Phân luồng theo TLS SNI + PROXY Protocol"]
        Coturn["coturn STUN/TURN (:3478 UDP/TCP, :5349 TURNS)<br/>HMAC-SHA1 TTL 12-24h + denied-peer-ip IPv4/IPv6 SSRF"]
        SNI -->|"SNI = turn.domain (:5348 -> :5349)"| Coturn
    end

    subgraph TB3["TB-3: Tầng Ứng Dụng Nội Bộ & Zero-Decryption SFU (VPS 4 GB <= 3.000 MB)"]
        NginxL7["Nginx L7 TLS 1.3 (:8443)<br/>64k JSON Cap vs 26m upload-stream (SEC-G2-M01), Block /metrics"]
        GW["chat-gateway (:8080)<br/>EdDSA JWT + moka Revoke 0ms + GCRA + Route Body Limit 64KiB/26MiB + MBB Signaling"]
        Sync["chat-sync-engine (In-Process)<br/>4-Shard CTE SeqAllocator + Watermark + Tombstone + TTL GC"]
        SFU["chat-sfu-node (In-Process Safe Rust, 0 OpenSSL)<br/>EdDSA CallJoinToken <= 5m + Cap 10x16 + Zero-Decryption UDP (:40000-49999)"]
        SNI -->|"SNI = chat.domain (:8443)"| NginxL7
        NginxL7 -->|"HTTP/2 REST & /v1/ws Upgrade"| GW
        GW <-->|"Zero-Hop Trait Calls"| Sync
        GW <-->|"SfuMediaBackend Trait (Control, Kick < 3s, Reaper 60s)"| SFU
    end

    subgraph TB4["TB-4: Mặt Phẳng Dữ Liệu & Quản Trị Loopback (127.0.0.1 / Unix Socket)"]
        PG[("PostgreSQL 18.7 (127.0.0.1:5432)<br/>Daily Partitions 14d + SCRAM-SHA-256")]
        Metrics["Prometheus /metrics (127.0.0.1:9091)"]
        AdminSock["Unix Domain Socket (0660)<br/>/run/chat-server/admin.sock <- chat-admin-cli"]
        GW <-->|"sqlx Runtime Pool (<= 25 conns VPS 4GB)"| PG
        Sync <-->|"Atomic CTE & DROP PARTITION"| PG
        GW --- Metrics
        SFU --- Metrics
        AdminSock -->|"stats / kick / revoke / reload"| GW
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
    UI <-->|"UDP :40000-49999 Opaque SRTP (0% Server Decrypt)"| SFU
    SFU <-->|"Verbatim SRTP Forwarding + SVC Layer Filter"| Peer
    UI <-->|"HTTPS PUT/GET Presigned Trực Tiếp"| S3
    Push -->|"Đánh thức Nền Zero-PII"| UI
```

### Kiểm soát bảo mật tại các điểm cắt biên tin cậy (Trust Boundary Crossings)

| Tuyến cắt biên | Giao thức & Cổng | Chốt chặn xác thực & Kiểm soát an toàn bắt buộc |
| :--- | :--- | :--- |
| `TB-6 -> TB-2 -> TB-3` (REST & WS) | `TLS 1.3` (`:443 -> :8443 -> :8080`) | HSTS, AEAD TLS, trích xuất IP thực qua `trusted_proxies`, phân tách cứng kích thước HTTP body **`64 KiB` JSON vs `26 MiB` `PUT .../upload-stream`** trên cả Nginx lẫn Axum (`SEC-G2-M01`), GCRA Rate Limit kép (IP + User, gồm `SfuTokenUser`), xác thực `Ed25519` (`Algorithm::EdDSA`) + `moka` `revoked_sessions` `0ms`. |
| `TB-6 <-> TB-3` (SFU Control & UDP Media) | `WSS` (`SfuControlRequest`) + `UDP :40000-49999` (`SRTP`) | Bước `POST /calls/{id}/sfu-token` kiểm tra `conversation_members` + ràng buộc `room_id` đúng `conversation_id` + trần `10` phòng × `16` người; bước `JOIN` xác thực `CallJoinToken` (`EdDSA`, `TTL <= 300s`, khớp `room_id`, `sub`, `did`, `!is_kicked`); tầng UDP `chat-sfu-node` chỉ đọc RTP/RFC 8285 header (`<= 2.048 B`), kiểm tra dải IP `remote_addr` chống SSRF, giới hạn quota transport/producer/consumer mỗi peer và **không giải mã SRTP**. |
| `TB-6` (OS Screen Capture -> GPU Texture) | OS IPC (`WGC`, `ScreenCaptureKit/TCC`, `GDBus Portal + PipeWire`, `MediaProjection FGS`, `ReplayKit`) | Kiểm tra quyền OS tường minh trước khi thu hình (`CGPreflightScreenCaptureAccess`, Wayland Portal consent, Android 14+ `RESULT_OK` → `startForeground(MEDIA_PROJECTION)` → `getMediaProjection`); kẹp cứng `5..=15 fps`, `200..=800 kbps`, `contentHint="detail"` và `GpuTexturePool` `1..=4096` (`<= 64` textures). |
| `TB-6 <-> TB-1 / TB-2` (P2P & TURN) | `DTLS-SRTP` P2P hoặc `TURN` (`:3478` / `:443`) | Mã hóa `DTLS-SRTP` (`sdp_policy.rs` từ chối SDP thiếu `a=fingerprint:`); xác thực TURN bằng `HMAC-SHA1` ngắn hạn (`expires_at:user_id`), chặn hoàn toàn dải IP nội bộ IPv4/IPv6 qua `denied-peer-ip` + `is_forbidden_turn_peer_ip`. |
| `TB-3 -> TB-4` | TCP `127.0.0.1:5432`, `:9091`, Unix Socket `0660` | Cổng PG18 và `/metrics` chỉ gắn loopback; truy vấn 100% tham số hóa `sqlx::query` / `sqlx::query_as`; socket quản trị kiểm tra quyền tệp `0660`. |
| `TB-3 / TB-6 <-> TB-5` | `HTTPS` (`TLS 1.3`) | Presigned PUT khóa `Content-Length` + SHA-256; bước `complete` kiểm tra Magic Bytes (`infer`) cho cả ảnh chính và thumbnail, chặn HTML/SVG/Script; Push đi qua `CircuitBreaker` Zero-PII. |

---

## 4. Mô Hình Đe Dọa STRIDE Toàn Diện (GĐ1 + GĐ2 + GĐ3)

| Mã | Bề mặt tấn công | Nhóm STRIDE | Kịch bản Đe dọa / Abuse-Case | Kiểm soát Giảm thiểu Kỹ thuật Bắt buộc |
| :--- | :--- | :--- | :--- | :--- |
| **TM-01** | REST Auth (`/auth/*`) | **S**poofing / **D**oS | Vét cạn mật khẩu làm cạn kiệt vCPU bởi `Argon2id`, hoặc dò tài khoản qua độ lệch thời gian phản hồi. | GCRA `/auth/login <= 5/phút/IP`, `/auth/register <= 5/phút/IP`; `Semaphore` giới hạn tác vụ `Argon2id` đồng thời (`2` trên VPS 2 GB, `3–4` trên VPS 4 GB); băm giả `DUMMY_PASSWORD_HASH` chống timing enumeration. |
| **TM-02** | REST & WS JWT (`auth_jwt.rs`) | **S**poofing / **E**oP | Hạ cấp thuật toán JWT (`alg: none` / `HS256`) hoặc tiếp tục dùng JWT 15 phút sau khi thiết bị bị thu hồi / xóa tài khoản. | `Ed25519JwtCodec` khóa cứng `Validation::new(Algorithm::EdDSA)` (`clippy.toml` cấm `Validation::default`); kiểm tra `moka` `revoked_sessions` trên mọi HTTP route có auth (gồm `/sfu-token`) và vòng lặp WS (`401 SESSION_REVOKED` + `ForceLogout` `0ms`). |
| **TM-03** | Refresh Token (`/auth/refresh`) | **S**poofing / **T**ampering | Đánh cắp Refresh Token cũ để duy trì truy cập trái phép song song. | Lưu `SHA-256(refresh_token)`, xoay vòng mỗi lần refresh và thu hồi toàn bộ chuỗi thiết bị khi phát hiện `TOKEN_REUSE` (`401 SESSION_COMPROMISED`). |
| **TM-04** | REST Conversations, Media & Reports (`SEC-G2-M02`) | **E**oP (BOLA/IDOR) | Người ngoài phòng đoán/truyền `conversation_id` hoặc ghép chéo `(conversation_id của mình, message_id phòng khác)` trên `POST /api/v1/reports` để gây nhiễu kiểm duyệt hoặc dò sự tồn tại phòng. | Kiểm tra `conversation_members` và RBAC `OWNER`/`ADMIN`/`MEMBER` trên mọi miền; `PgReportsRepository::verify_report_scope` (`SEC-G2-M02`) bắt buộc xác minh `reporter_id` thuộc `conversation_members` và đối chiếu `messages.conversation_id == cid`, trả đồng nhất `403 FORBIDDEN` kèm chặn tự báo cáo (`400`) & GCRA `<= 10/giờ/user`. |
| **TM-05** | HTTP Body & Binary WS (`SEC-G2-M01`) | **D**enial of Service | Bơm JSON khổng lồ (vài chục MiB qua `Content-Length` hoặc `Transfer-Encoding: chunked`) vào `/auth/login`, `/reports`, `/sfu-token` gây phình RAM, hoặc gửi `zstd` Zip-Bomb trên `/v1/ws`. | **Đóng `SEC-G2-M01`**: Nginx (`client_max_body_size 64k`) và Axum (`DefaultBodyLimit::max(64 KiB)` + `enforce_route_body_limit`) chặn `413 PAYLOAD_TOO_LARGE` cho mọi route trừ đúng `PUT /api/v1/media/{id}/upload-stream` (`26 MiB`, ghi đĩa theo mảnh `<= 64 KiB`); WS cắt cứng ở `256 KiB` nén / `1 MiB` giải nén + Slow-Consumer Cap (`128 MiB` VPS 2 GB / `256 MiB` VPS 4 GB). |
| **TM-06** | 1-1 Call Signaling (`signaling/**`) | **E**oP / **T**ampering (BOLA) | Người thứ 3 gửi `CallAnswer`, `CallHangup`, `CallIceCandidate`, `CallIceRestart` để cướp hoặc ngắt cuộc gọi 1-1 của người khác. | `CallRegistry` xác minh `session.user_id` thuộc cặp `caller`/`callee` và khóa `callee_winning_device_id`; mọi bên thứ 3 bị từ chối với `AppError::Forbidden`. |
| **TM-07** | Call Invite, MBB Upgrade & Push (`user_blocks`) | **R**epudiation / Harassment | Kẻ quấy rối lách `user_blocks` để đổ chuông P2P hoặc mời người đã chặn mình vào cuộc gọi nhóm qua `CallInviteThirdParty`. | Cưỡng chế chặn **hai chiều** tại 3 chốt độc lập: `FacadeDirectRoomChecker` (1-1 P2P), `PgSfuInviteChecker::verify_third_party_invites` (kiểm tra chéo mọi thành viên hiện hữu với mọi `invitee` trước khi nâng cấp SFU), và `PgPushRepository::is_blocked_either_way` (*fail-closed*). |
| **TM-08** | WebRTC Media Plane (`call_fsm`) | **I**nformation Disclosure / **T**ampering | Nghe lén media trên Wi-Fi công cộng, hạ cấp SDP không mã hóa, hoặc xung đột Glare. | Bắt buộc `DTLS-SRTP` (`a=fingerprint:`), Opus DTX/FEC/RED, phân xử Glare tất định theo UUID và dọn chuông sau `45s`. |
| **TM-09** | `coturn` STUN/TURN & L4 SNI (`:3478`, `:443`) | **E**oP / SSRF / Relay Abuse | Dùng TURN relay quét cổng nội bộ `127.0.0.1`, `169.254.169.254`, RFC1918, CGNAT hoặc IPv4-mapped IPv6 `::ffff:127.0.0.1`. | Ephemeral `HMAC-SHA1`, `denied-peer-ip` IPv4/IPv6 toàn diện trên `turnserver.conf` + hàm `is_forbidden_turn_peer_ip` (`to_ipv4_mapped()`), cô lập bridge container, `user-quota=12`, `max-bps=3000000`. |
| **TM-10** | PushKit / APNs & FCM + Native Lifecycle | **I**nformation Disclosure / OS Ban | Lộ PII qua payload Apple/Google; bị iOS VoIP Ban hoặc crash `SecurityException` Android 14+. | Payload Push 100% Zero-PII; Swift `PushKitCallBridge` thực thi *Unconditional Report-Then-End*; Kotlin kiểm tra quyền runtime trước `startForeground`. |
| **TM-11** | S3 Presigned Media & Image Bomb | **T**ampering / **D**oS / Stored XSS | Giả mạo `.html`/`.svg` thành `.png` gây XSS, gửi ảnh `> 8192x8192` tràn RAM, hoặc đua tranh vượt quota `100 MiB/ngày`. | Giữ chỗ quota SQL nguyên tử, `image_guard.rs` kiểm tra kích thước 2 chiều, `/complete` đọc `Range` kiểm tra Magic Bytes (`infer`) cho cả tệp chính lẫn thumbnail, kèm `X-Content-Type-Options: nosniff`. |
| **TM-12** | Client SQLite WAL & FTS5 (`fts_vi.rs`) | **T**ampering / Memory Safety | Tiêm toán tử FTS5, lỗi con trỏ C-FFI hoặc rò rỉ dữ liệu qua Android cloud backup / iOS App Group WAL. | `sanitize_fts5_query`, `catch_unwind` + kiểm tra `NULL`/tràn số trong `fts_vi.rs`, `android:allowBackup="false"`, `context.filesDir`, cấm tuyệt đối extension mở chung WAL. |
| **TM-13** | SFU Token & `JOIN` (`sfu_token.rs`, `token/mod.rs`) | **S**poofing / **E**oP (BOLA) | Giả mạo chữ ký `CallJoinToken`, hạ cấp sang `HS256`, dùng token quá hạn `> 5m`, phát lại token phòng A sang phòng B, dùng trộm token của thành viên khác, hoặc truyền `conversation_id` phòng mình kèm `room_id` phòng nạn nhân trên `/sfu-token` (`SEC-G3-H01`). | `SfuTokenVerifier` khóa cứng `Algorithm::EdDSA`, kiểm tra `iss`, `aud`, `room_id`, `sub == session.user_id`, `did == session.device_id`, `iat <= now + 30s`, `0 < exp - iat <= 300s`, GCRA `SfuTokenUser`; **đã đóng `SEC-G3-H01`**: đối chiếu cứng `existing.conversation_id == validated.conversation_id`, tách namespace `sfu-{conversation_id}` chống pre-squat và giữ bộ đệm thu hồi `SFU_REVOCATION_TTL_SECS = 330s` xuyên chu kỳ reap. |
| **TM-14** | `chat-sfu-node` UDP RTP/SRTP Router | **I**nfo Disclosure / **D**oS / SSRF | Máy chủ SFU bị xâm nhập đọc lén thoại/hình; gửi gói RTP cắt cụt gây panic; hoặc lợi dụng `CREATE_TRANSPORT`/`CONSUME`/`CONNECT_TRANSPORT` để mở cạn cổng UDP `40000..=49999` và khuếch đại lưu lượng UDP / SSRF vào mạng nội bộ (`SEC-G3-H02`). | `#![forbid(unsafe_code)]`, `0` OpenSSL, **0% giải mã SRTP** (chỉ đọc header RFC 3550/8285 kiểm tra tràn số `checked_add`/`checked_mul`), giới hạn `MAX_ROOMS = 10` × `MAX_PEERS = 16` (`409 ROOM_CAPACITY_REACHED`); **đã đóng `SEC-G3-H02` & `SEC-G3-L01..L02`**: khóa hạn ngạch mỗi peer (`4` transport, `4` producer, `64` consumer, chống trùng consumer), lọc SSRF `validate_remote_udp_addr` đồng nhất `TM-09`, kiểm tra địa chỉ nguồn UDP `src == expected`, ngẫu nhiên hóa `next_ssrc_seed` và khóa `json_params <= 16 KiB`. |
| **TM-15** | Make-Before-Break P2P → SFU (`sfu_upgrade*.rs`) | **E**oP / **D**oS | Người ngoài gửi `CallInviteThirdParty` / `CallAnswer` phá cuộc gọi 1-1 đang chạy; hoặc mời người thứ 3 thất bại/timeout làm đứt cuộc gọi P2P gốc hoặc rò rỉ phòng SFU mồ côi. | Chỉ `caller`/`callee` của phiên P2P `Active` mới được gọi `CallInviteThirdParty` (`<= 14` người); chỉ `pending_invitees` mới được `CallAnswer`/`CallReject`; từ chối, quá hạn `45s` hoặc lỗi cấp phát SFU đều rollback nguyên tử, đóng phòng SFU tạm và giữ nguyên kết nối 1-1 P2P (`<= 1,5s` handoff khi thành công); reaper dọn phòng `<= 1` người sau `60s`. |
| **TM-16** | Xóa Thành Viên Giữa Cuộc Gọi & Thu Hồi Phiên | **E**oP / Insufficient Expiration | Thành viên bị `OWNER`/`ADMIN` xóa khỏi nhóm (hoặc bị thu hồi phiên/thiết bị) vẫn tiếp tục nghe lén/phát hình trong phòng SFU hoặc dùng lại `CallJoinToken` 5 phút còn hạn để vào lại phòng. | `CallSignalingKickHook` kích hoạt ngay trong `DELETE /conversations/{id}/members/{uid}` (`timeout 2.5s < 3s`), xóa trắng route UDP (`remove_peer_routes` + dừng task socket), phát `SfuEvent(PEER_KICKED)` và giữ dấu vết thu hồi `330s` xuyên chu kỳ reap (`SEC-G3-H01`); **đã đóng `SEC-G3-M01`**: `spawn_session_revocation_listener` lắng nghe `BrokerTopic::SessionRevocations` ngắt tức thì socket UDP SFU và chặn replay token thiết bị khi `logout` / `DELETE /devices` / `DELETE /users/me` / `admin kick`. |
| **TM-17** | Chia Sẻ Màn Hình 5 OS (`chat.videocall/screen_share`) | **I**nfo Disclosure / OS Crash | Phát nhầm nền màn hình trống khi macOS chưa cấp quyền TCC; treo giao diện khi chờ hộp thoại Wayland Portal; văng `SecurityException` trên Android 14+; lộ micro qua ReplayKit iOS; hoặc rớt cuộc gọi khi đóng cửa sổ đang chia sẻ. | macOS tiền kiểm `CGPreflightScreenCaptureAccess()` ở cả `preflight`, `listSources`, `startScreenShare` + loại trừ `selfPid`; Linux gọi bất đồng bộ `GDBus` `org.freedesktop.portal.ScreenCast` có `active_generation_` + `g_autoptr`; Android 14+ tuân thủ `createScreenCaptureIntent` (`RESULT_OK`, dùng 1 lần) → `ServiceCompat.startForeground(MEDIA_PROJECTION)` → `getMediaProjection` (`exported="false"`, `FLAG_IMMUTABLE`); iOS tắt `isMicrophoneEnabled = false` và `0` chạm SQLite WAL; cả 5 OS tự phát `screen_share_stopped` giữ nguyên cuộc gọi khi nguồn đóng. |
| **TM-18** | Multi-Stream GPU Texture Pool & Viewport SVC | **D**enial of Service / OOM | Kẻ tấn công hoặc nguồn màn hình độ phân giải cực lớn (`16K`/`65535x65535`) hoặc cấp phát lặp không giải phóng làm tràn VRAM/RAM Client; hoặc bão sự kiện chuyển trang lưới 16 người làm nghẽn WS. | Cả 5 hồ `GpuTexturePool` (Windows, macOS, Linux, Android, iOS) kẹp cứng kích thước `1..=4096` bảo toàn tỷ lệ khung hình và khóa trần `maxConcurrentTextures = 64`; `ViewportController` áp debounce `250 ms` (`200..=300 ms`), tạm dừng video khi ngoài khung nhìn/thu nhỏ app và giữ trần băng thông `Upload <= 1,2 Mbps` / `Download <= 1,5 Mbps`. |

---

## 5. Đối Chiếu Chuẩn OWASP ASVS v4.0.3 (L2) & OWASP API Security Top 10 (2023)

### 5.1. Ánh xạ OWASP API Security Top 10 (2023)

| Hạng mục OWASP API Top 10 (2023) | Trạng thái GĐ3 | Đối sách Kiến trúc & Mã nguồn Thực thi |
| :--- | :---: | :--- |
| **API1:2023 — Broken Object Level Authorization (BOLA)** | **ĐẠT** | Phòng chat, media, `POST /reports` (`SEC-G2-M02` đã đóng), cuộc gọi 1-1 P2P, `CallInviteThirdParty`, quyền sở hữu `transport_id`/`consumer_id` trong SFU và `POST /api/v1/calls/{call_id}/sfu-token` (`SEC-G3-H01` đã đóng: đối chiếu `existing.conversation_id == validated.conversation_id`, tách namespace `sfu-{conversation_id}` và giữ dấu vết thu hồi `330s` xuyên chu kỳ reap) đều khóa chặt theo `user_id` & `conversation_id`. |
| **API2:2023 — Broken Authentication** | **ĐẠT** | `Argon2id` + `Semaphore`, `Ed25519` (`EdDSA` khóa cứng cho cả `AccessToken` 15m lẫn `CallJoinToken` `<= 5m`), Refresh Token rotation phát hiện reuse, thu hồi phiên `0ms` qua `moka` + `ForceLogout` WS + `evict_device_session` ngắt tức thì socket UDP SFU (`SEC-G3-M01`). |
| **API3:2023 — Broken Object Property Level Authorization** | **ĐẠT** | DTO định kiểu tĩnh riêng biệt cho từng REST/Protobuf/SFU action (`serde` + `prost`), kẹp cứng `ttl_secs <= 300`, `json_params <= 16 KiB` (`SEC-G3-L02`) và `SfuLayerSelection::clamped(0..=2)`, ẩn mọi trường nhạy cảm khỏi phản hồi. |
| **API4:2023 — Unrestricted Resource Consumption** | **ĐẠT** | Đã đóng `SEC-G2-M01` (`64 KiB` JSON vs `26 MiB` `upload-stream` trên Nginx + Axum), GCRA đa tầng (`SfuTokenUser`), `MAX_ROOMS = 10` × `MAX_PEERS = 16`, hạn ngạch mỗi peer `4` transport / `4` producer / `64` consumer chống trùng lặp (`SEC-G3-H02` đã đóng), reaper `60s`, kẹp GPU texture `1..=4096` (`<= 64`). |
| **API5:2023 — Broken Function Level Authorization** | **ĐẠT** | Phân quyền `OWNER` / `ADMIN` / `MEMBER` (gồm quyền xóa thành viên kích hoạt kick SFU `< 3s`); tách toàn bộ lệnh vận hành sang Unix Socket `0660` (`chat-admin-cli`). |
| **API6:2023 — Unrestricted Access to Sensitive Business Flows** | **ĐẠT** | `ALLOW_PUBLIC_SIGNUP=false` mặc định; chặn 2 chiều `user_blocks` xuyên suốt tin nhắn 1-1, `CallInvite`, `CallInviteThirdParty` (Make-Before-Break) và PushKit/FCM. |
| **API7:2023 — Server Side Request Forgery (SSRF)** | **ĐẠT** | `coturn` khóa chặt `denied-peer-ip` IPv4/IPv6 + `is_forbidden_turn_peer_ip`; `chat-sfu-node` áp bộ lọc `validate_remote_udp_addr` trên cả `SfuRoomRegistry` lẫn `UdpForwardingPool` chặn port `0`, unspecified, broadcast, multicast, link-local và dải nội bộ/loopback/CGNAT/ULA trên môi trường non-loopback (`SEC-G3-H02` đã đóng). |
| **API8:2023 — Security Misconfiguration** | **ĐẠT** | Nginx `1.30.7-alpine` TLS 1.3, HSTS, `nosniff`, `DENY`, chặn `/metrics` (`403`); `systemd` non-root + sandbox; lỗi chuẩn hóa qua `AppError` không lộ chi tiết nội bộ. |
| **API9:2023 — Improper Inventory Management** | **ĐẠT** | Toàn bộ hợp đồng `/api/v1/*` & `/v1/ws` khóa phiên bản (`0` sửa đổi `.proto` / `migrations` / `pubspec.yaml` ở GĐ3); SFU điều khiển qua cờ `SFU_ENABLED` và từ chối mọi khung server-originated (`CallUpgradeToSfu`, `SfuEvent`, `ReconnectMedia`) gửi từ client. |
| **API10:2023 — Unsafe Consumption of APIs** | **ĐẠT** | Mọi kết nối S3/R2, APNs, FCM đều có timeout chặt (`5s–10s`), đọc giới hạn `Range` và bảo vệ bởi `CircuitBreaker` độc lập. |

### 5.2. Baseline OWASP ASVS v4.0.3 (Mức L2)

- **V2 & V3 (Authentication & Session Management)**: `Argon2id`, `Ed25519` (`EdDSA`) cho cả phiên người dùng (15m) và vé vào phòng SFU (`<= 5m`), kiểm tra lệch đồng hồ `iat <= now + 30s`, thu hồi tức thì đa kênh.
- **V4 & V5 (Access Control & Input Validation)**: Parse-don't-validate ở biên HTTP/WS/SFU/MethodChannel, kiểm tra tràn số `checked_add`/`checked_mul` trong bộ phân tích gói RTP/RFC 8285, truy vấn SQL tham số hóa 100%.
- **V6 & V8 (Cryptography & Data Protection)**: `ed25519-dalek`, `argon2`, `sha2`, `rustls` (`0` OpenSSL), `DTLS-SRTP` đầu-cuối qua SFU không giải mã, `Redacted<T>` + `Zeroize`, lưu trữ khóa trong OS Keychain/Keystore, quyền riêng tư Screen Share 5 OS.
- **V7, V12 & V14 (Error/Logging, Files & Configuration)**: Nhật ký JSON Zero-PII (`RedactedSignalSummary` bao phủ toàn bộ tín hiệu P2P & SFU), tách giới hạn body `64 KiB / 26 MiB`, kẹp GPU texture `1..=4096`.

---

## 6. Cổng Quét Bảo Mật Tự Động DevSecOps (Automated Security Gates)

Quy trình CI/CD (`.github/workflows/ci.yml` và bộ script kiểm định cục bộ) thực thi **5 cổng chặn cứng (Fail-Fast Gates)** trước mọi đợt hợp nhất mã và phát hành Gate 3:

1. **Cổng 1 — SAST & Khóa Cứng AST Linter (`Cargo.toml` + `clippy.toml`)**:
   - Lệnh thực thi: `cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings`.
   - Cấm ở cấp AST: `jsonwebtoken::Validation::default`, `tokio::sync::mpsc::unbounded_channel`, `std::thread::sleep`, `std::process::exit`, `unwrap()`, `expect()`, `panic!()`, `todo!()`, `dbg!()`, `println!()`; khóa `cognitive_complexity <= 15` và `too_many_lines <= 60`.
2. **Cổng 2 — Cổng Kiến Trúc, `0` OpenSSL, Ranh Giới Tầng & Độc Quyền `unsafe` (`scripts/check-dependency-policy.{ps1,sh}`)**:
   - Đảm bảo mọi crate (kể cả `chat-sfu-node`) giữ `#[forbid(unsafe_code)]` (chỉ trừ `fts_vi.rs` và wrapper `frb_generated.rs`), `0` `openssl`/`openssl-sys` trong `Cargo.toml` & `Cargo.lock`, `<= 400` dòng/file, `0` tên file rác `utils`/`helpers`, cô lập SQL trong `repo` và khóa FSD 6 tầng 1 chiều trên Flutter.
3. **Cổng 3 — SCA & Kiểm Toán Phụ Thuộc (`Cargo.lock` & `client/pubspec.lock`)**:
   - Khóa phiên bản tất định (`0` crate ngoài mới ở GĐ3), rà soát RustSec advisories và cây phụ thuộc mật mã/mạng.
4. **Cổng 4 — Quét Bí Mật Tĩnh & Kiểm Chứng Zero-PII (Secret Scan & Log Hygiene)**:
   - Quét regex toàn bộ tệp Git chặn khóa riêng tư/token cứng và xác minh tự động trên luồng `tracing` JSON thực tế `0%` rò rỉ `SFU_SIGNING_SECRET`, `call_join_token`, JWT, mật khẩu, `TURN_SHARED_SECRET`, `SDP` hay `push_token`.
5. **Cổng 5 — Kiểm Thử Xâm Nhập & Abuse-Case Động Trên PostgreSQL 18 Thực Tế (`TEST_REQUIRE_LIVE_DB=1`)**:
   - GĐ1: `security_and_quota_test.rs`, `media_security_and_zero_pii_test.rs`.
   - GĐ2: `phase2_appsec_abuse_test.rs` (BOLA 1-1 P2P, chặn 2 chiều `user_blocks`, SSRF IPv4/IPv6 TURN, `SESSION_REVOKED`, Zero-PII).
   - **GĐ3**: `phase3_security_body_and_reports_test.rs` + `sfu_security_hardening_test.rs` + **`phase3_appsec_abuse_test.rs`** + **`phase3_appsec_sfu_hardening_test.rs`** (giả mạo chữ ký / `HS256` alg-confusion / quá hạn / vượt trần TTL `> 300s` / nhầm phòng / đánh cắp token peer trên `CallJoinToken`, BOLA phòng SFU & `CallInviteThirdParty` + `user_blocks`, chống ghép chéo `room_id <-> conversation_id` / pre-squat / replay sau reap `330s` (`SEC-G3-H01`), lọc SSRF & quota SFU (`SEC-G3-H02`), ngắt socket UDP SFU tức thì khi `SessionRevoked` (`SEC-G3-M01`), trần `json_params <= 16 KiB` (`SEC-G3-L02`), `SEC-G2-M01` `> 64 KiB` DoS, `SEC-G2-M02` report spoofing `403`, và Zero-PII log/error hygiene).
