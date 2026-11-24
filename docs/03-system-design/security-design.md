# Thiết Kế Bảo Mật Hệ Thống (Security Design — GĐ1, GĐ2, GĐ3 & GĐ4)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Phiên bản**: `3.0` (Bao phủ GĐ1 Core Chat & Ops + GĐ2 Voice/Video 1-1 P2P, TURN L4 SNI, Store Safety & 5-OS Lifecycle + GĐ3 Group Call 3–16 Zero-Decryption SFU, Make-Before-Break, Viewport SVC & 5-OS Screen Share + **GĐ4 Pure-Rust Encrypted SQLite VFS, E2EE X3DH/Double Ratchet/Sender Keys/SFrame, iOS NSE `< 24 MB` Spool, AEAD Backup & LAN QR Transfer, Horizontal `ClusterBroker`/Sharding/Geo-SFU, `quinn` QUIC TLS 1.3 & Opt-in Zero-PII Telemetry**)
- **Tác giả**: `agile-security` (`sec-audit` / `sec-audit-p3` / `sec-audit-p4`)
- **Ngày cập nhật**: `2026-11-24`
- **Căn cứ kiến trúc khóa cứng**: `A1`–`A4`, `G1-D1`..`G1-D4`, `G2-D1`..`G2-D3`, `G3-P1-D1`..`G3-P2-D2`, `UI-D1`, `ADR-001`..`ADR-010`

---

## 1. Mục tiêu, Phạm vi & Nguyên lý Bảo mật Cốt lõi (Security Principles)

Tài liệu này thiết lập kiến trúc phòng thủ chiều sâu (*Defense-in-Depth*) và mô hình đe dọa *Shift-Left* cho toàn bộ hệ thống trên **5 hệ điều hành Client** và **Modular Monolith / Stateless Cluster Rust (`ADR-001`..`ADR-010`)**:

1. **Zero Trust tại biên giao thức, Route-Scoped Limits & Fail-Closed**: Mọi khung tin HTTP/2 REST (`64 KiB` JSON mặc định, tách riêng `26 MiB` độc quyền cho `PUT /api/v1/media/{media_id}/upload-stream`), Binary WebSocket (`prost` Protobuf + `zstd` `<= 256 KiB` nén / `<= 1 MiB` giải nén) và luồng hai chiều **`quinn` QUIC (`ALPN = "chat-v1-quic"`, TLS 1.3 `max_early_data_size = 0`)** đều giới hạn kích thước trước khi cấp phát bộ nhớ, xác thực chữ ký bất đối xứng `Ed25519` (`Algorithm::EdDSA` cho `AccessToken` 15 phút và `CallJoinToken` `<= 5 phút`), thu hồi phiên tức thì `0ms` qua `moka` + `ClusterBroker` (`SessionRevocations`) và kiểm tra quyền sở hữu đối tượng (*BOLA/RBAC*) kèm chặn hai chiều `user_blocks` (*fail-closed*).
2. **End-to-End Encryption (`X3DH` + `Double Ratchet` + `Sender Keys` + `SFrame`) & Zero-Decryption SFU (`ADR-009`, `ADR-010`)**: Tin nhắn E2EE 1-1 và nhóm được mã hóa đầu-cuối tại `core-sdk` bằng `X25519`, `Ed25519`, `HKDF-SHA256` và `ChaCha20-Poly1305` (máy chủ chỉ lưu `e2ee_ciphertext` mù, cấm `body_text` rõ khi phòng bật E2EE). Tầng thoại/hình nhóm `chat-sfu-node` định tuyến gói UDP `RTP/SRTP` với **0% giải mã SRTP** và hỗ trợ lớp mã hóa khung media đầu-cuối `SFrame` (`sframe_required`, cửa sổ chống phát lại 128 gói).
3. **Local-First Encrypted SQLite VFS, Single-Writer & iOS NSE `< 24 MB` Spool Isolation (`A2`, `BLK-02`, `ADR-010`)**: Lịch sử dài hạn trên thiết bị được bảo vệ bởi **Pure-Rust Encrypting SQLite VFS (`chat_chacha20_vfs`)** mã hóa từng trang `4.096 B` bằng `ChaCha20` + `HKDF-SHA256` theo `page_no` + tệp siêu dữ liệu xác thực `.keymeta` (`ChaCha20-Poly1305`), tắt cứng `mmap` (`SQLITE_FCNTL_MMAP_SIZE = 0`) và di trú nguyên tử *Encrypt-in-Place*. Trên iOS, `NotificationServiceExtension` (`< 24 MB` RAM) **tuyệt đối `0` mở SQLite `WAL`**, chỉ giải mã push và ghi tệp append-only `*.spool.enc` (`ChaCha20-Poly1305`, `.completeFileProtectionUntilFirstUserAuthentication`) vào App Group để tiến trình chính `core-sdk` độc quyền hấp thụ (`ingest_ios_nse_spool`) và xóa sạch.
4. **Memory Safety, `0` OpenSSL & Khóa cứng Ranh giới `unsafe` (`G2-D1`, `ADR-010`)**: Toàn bộ Rust workspace bật `#[forbid(unsafe_code)]` và **`0` phụ thuộc `openssl`/`openssl-sys`** (kể cả QUIC `rustls`+`ring` và sao lưu máy chủ `chat-admin-cli backup-seal`/`backup-open`). Toàn kho chỉ cho phép đúng **2 cầu nối C-FFI SQLite có `// SAFETY:` tường minh và `catch_unwind`**: `core-sdk/src/storage/fts_vi.rs` và `core-sdk/src/storage/encrypted_vfs.rs` (+ mã tự sinh `frb_generated.rs`), kiểm soát cứng bởi `scripts/check-dependency-policy.{ps1,sh}`.
5. **Opt-in Zero-PII Remote Client Telemetry & 5-OS Screen Share Privacy (`US-028`, `US-029`, `US-043`)**: Telemetry hiệu năng mặc định **tắt (`opt-in = false`)**, khử định danh tại nguồn (`#[serde(deny_unknown_fields)]` từ chối mọi trường `user_id`/`email`/`ip`/`conversation_id`, `0` cột PII trong `telemetry_client_events`, GCRA `12/phút/thiết bị`, tự dọn phân vùng sau `90` ngày). Chia sẻ màn hình 5 OS tiền kiểm quyền hệ điều hành minh bạch và kẹp cứng `GpuTexturePool` `1..=4096` (`<= 64` textures).
6. **Phạm vi AI/SLM**: Hệ thống GĐ1–GĐ4 là nền tảng truyền thông thời gian thực thuần túy (**0% thành phần LLM/SLM/RAG/Agentic Tooling** trong luồng sản phẩm).

---

## 2. Phân Loại Dữ Liệu & Quy Tắc Bảo Vệ Vòng Đời (Data Classification Matrix)

| Cấp độ | Nhóm dữ liệu tiêu biểu | Lưu trữ (At-Rest) | Truyền tải (In-Transit) | Xử lý trong RAM & Log | Vòng đời & Cơ chế Thu hồi / Xóa |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Cấp 0 — Tối mật (Critical & E2EE Root Secrets)** | `JWT_PRIVATE_PEM` / `JWT_ED25519_SEED_HEX`, `SFU_SIGNING_SECRET`, `TURN_SHARED_SECRET`, `TURN_IP_BINDING_SALT`, `CLUSTER_SHARED_SECRET`, `BACKUP_ENCRYPTION_PASSPHRASE`, Khóa gốc E2EE (`Identity Ed25519/X25519`, `MasterDbKey` VFS, `ios_nse_spool_key`) | Server: tệp `0600` (`EnvironmentFile`); sao lưu `PG18`/`WAL` niêm phong AEAD `ChaCha20-Poly1305` + `Argon2id` (`chat-admin-cli backup-seal`). Client: OS Keychain / Keystore / `libsecret` / CredLocker + Keychain Access Group | Nội bộ TLS 1.3; khóa riêng E2EE và `MasterDbKey` **không bao giờ rời thiết bị** (chỉ khóa công khai `PreKeyBundle` và `SenderKey` đã bọc AEAD lên server) | Bọc `Redacted<T>` / `SecretKey32` / `SecretString` (`ZeroizeOnDrop`, `Debug` in `[REDACTED]`); `0%` xuất hiện trên log | Xoay vòng khóa định kỳ; phát hiện đổi khóa `Identity` ghi nhận `audit_logs` (`E2EE_IDENTITY_KEY_CHANGED`) và cảnh báo *Key Change* trên UI |
| **Cấp 1 — Mật Phiên, Ratchet & Vé Gọi (Session & Ratchet Keys)** | Mật khẩu, `Access Token` (`EdDSA` 15m), `Refresh Token` (30d), `CallJoinToken` (`EdDSA <= 5m`), trạng thái `Double Ratchet` / `SenderKey` / `SFrame` / `LanSessionKeys` | Server: `Argon2id`, `SHA-256(refresh_token)`; `CallJoinToken` không lưu đĩa. Client: lưu trong `chat_core.db` đã mã hóa VFS `ChaCha20` | TLS 1.3 (`HTTPS`, `WSS`, `QUIC` ALPN `chat-v1-quic` cấm `0-RTT` trên dữ liệu ứng dụng); LAN QR dùng `X25519` + `HKDF` + `ChaCha20-Poly1305` + mã `SAS` 6 số | Vùng đệm trang VFS và khóa chuỗi Ratchet xóa trắng `zeroize()` ngay sau khi dùng; `SkippedMessageKeys` giới hạn `<= 256` khóa | Thu hồi `0ms` qua `moka` + `ClusterBroker`; `One-Time PreKey` tiêu thụ nguyên tử 1 lần (`FOR UPDATE SKIP LOCKED`); xoay `SFrame` epoch khi đổi thành viên |
| **Cấp 2 — Định danh, Địa lý & Báo hiệu (PII & Signaling)** | `email`, `username`, IP thực, `push_token`, `SDP`/`ICE`, `SfuControlRequest`, danh mục vùng `media_region_endpoints`, TURN `username` gắn `:ip_hash_8hex` | `users` & `user_devices` trên PG18. TURN username chỉ gắn băm `HMAC-SHA256` 8-hex Zero-PII (`<exp>:<uid>:<ip_hash>`); **không lưu** `SDP`/`ICE` xuống đĩa | TLS 1.3 (REST/WS/QUIC) và `DTLS-SRTP` (+ `SFrame` khi bật E2EE) | `RedactedSignalSummary` chỉ ghi kích thước byte & `user_id_hash`; `0%` IP thô trong TURN username hay Telemetry | `SDP`/`ICE` hủy ngay sau chuyển tiếp; `DELETE /api/v1/users/me` ẩn danh hóa PII và thu hồi phiên toàn cụm |
| **Cấp 3 — Nội dung Chat, Sao lưu & Luồng Media** | `messages.body_text` / `e2ee_ciphertext`, tệp đính kèm (`<= 25 MB`), `chat_core.db` (`ChaCha20` VFS), `*.spool.enc` iOS NSE, bản sao lưu cục bộ `.bak` AEAD, gói `SRTP`/`SFrame`, `GpuTexturePool` | Client: VFS `ChaCha20` (`4.096 B`/trang + `.keymeta`), iOS App Group `*.spool.enc` AEAD, `.bak` `Argon2id` + `ChaCha20-Poly1305` `64 KiB`/chunk; tự dọn LRU `media_cache` khi đĩa `< 50 MiB` (bảo toàn 100% tin nhắn chữ). Server: PG18 TTL 14 ngày; SFU `0%` lưu & `0%` giải mã | TLS 1.3 + E2EE (`X3DH`/Ratchet/`Sender Keys`); `DTLS-SRTP` + `SFrame`; LAN TCP mã hóa chunk `ChaCha20-Poly1305` kèm kiểm tra `SHA-256` toàn cục | Khung hình Video/Screen Share nằm trong `GpuTexturePool` (`1..=4096`), không qua FFI; tệp `.lan.part` hủy sạch khi `cancel`/lỗi | Server `DROP PARTITION` sau **14 ngày**; `ingest_ios_nse_spool` xóa ngay `*.spool.enc` sau khi ghi vào SQLite Single-Writer |
| **Cấp 4 — Vận hành, Cụm & Telemetry Zero-PII** | `audit_logs`, `/metrics`, `abuse_reports`, `telemetry_client_events` (chỉ số độ trễ/FPS/DB health không định danh) | PG18 `audit_logs`, `abuse_reports`, phân vùng tháng `telemetry_client_events` (TTL `90` ngày); Unix Socket `0660` | Loopback `:9091` / Unix Socket; `ClusterBroker` TCP nội bộ ký `HMAC-SHA256` (`<= 256 KiB`/frame) | Log JSON cấu trúc Zero-PII; Telemetry kiểm tra `#[serde(deny_unknown_fields)]` | Phân vùng `telemetry_client_events` tự dọn sau `90` ngày |

---

## 3. Sơ Đồ Luồng Dữ Liệu & Ranh Giới Tin Cậy Giai Đoạn 1–4 (Data Flow & Trust Boundaries)

```mermaid
flowchart TB
    subgraph TB1["TB-1: Mạng Công Cộng & LAN Không Tin Cậy (WAN / Cellular / Direct LAN)"]
        Peer["Thiết bị Đối tác 1-1 P2P / 3-16 Group Peers<br/>(DTLS-SRTP + SFrame E2EE Media)"]
        LanPeer["Thiết bị Đích LAN QR Transfer<br/>(X25519 + SAS 6 số + ChaCha20-Poly1305 Chunks)"]
    end

    subgraph TB6["TB-6: Sandbox Thiết Bị 5 OS & iOS App Group (Client Private Sandbox)"]
        UI["Flutter FSD UI + Native Call/ScreenShare Bridges + GpuTexturePool (1..=4096)"]
        SDK["Rust core-sdk (FRB v2)<br/>E2EE (X3DH/Ratchet/SenderKeys/SFrame) + QUIC/WSS Race (<=2s) + Backup/LAN + Zero-PII Telemetry"]
        VFS[("SQLite WAL + FTS5 qua chat_chacha20_vfs<br/>(4096B ChaCha20 + HKDF + .keymeta, 0 mmap, Single-Writer)")]
        NSE["iOS NotificationServiceExtension (< 24 MB RAM)<br/>0 SQLite WAL -> Ghi App Group *.spool.enc (AEAD)"]
        Vault[("OS Secret Vault / Shared Keychain Group")]
        UI <-->|"FRB v2 Control & Redacted DTOs"| SDK
        SDK <-->|"Độc quyền Ghi / Hấp thụ & Xóa *.spool.enc"| VFS
        NSE -->|"Append-only ChaCha20-Poly1305"| VFS
        SDK <-->|"MasterDbKey, E2EE & JWT"| Vault
        NSE <-->|"Keychain Spool Key"| Vault
    end

    subgraph TB2["TB-2: Biên DMZ L4 SNI, QUIC UDP & Geo-TURN (:443, :8444/udp, :3478)"]
        SNI["Nginx L4/L7 TLS 1.3 (:443 -> :8443)<br/>64k JSON vs 26m upload-stream"]
        Coturn["Geo-TURN coturn (:3478, :443 TURNS)<br/>HMAC-SHA1 + Zero-PII :ip_hash_8hex + denied-peer-ip SSRF"]
    end

    subgraph TB3["TB-3: Cụm Stateless Gateway, Sync-Engine & Multi-Region SFU (ADR-010)"]
        GW["chat-gateway Nodes (:8080 HTTP/WS, :8444 quinn QUIC 0-RTT=0)<br/>EdDSA JWT + E2EE PreKey/SenderKey API + Zero-PII Telemetry (12/m)"]
        Cluster["ClusterBroker TCP (:9100 HMAC-SHA256 <= 256KiB)<br/>+ SingleflightCoalescer (Post-Fetch Membership Check)"]
        SFU["chat-sfu-node + RegionMediaDirectory<br/>Zero-Decryption SRTP/SFrame + CLOSE_PRODUCER Owner Check + Failover <=30s"]
        SNI --> GW
        GW <--> Cluster
        GW <--> SFU
    end

    subgraph TB4["TB-4: Mặt Phẳng Dữ Liệu Phân Mảnh, Sao Lưu AEAD & Quản Trị Loopback"]
        PG[("PostgreSQL 18 Primary + Read Replicas (ShardRouter / Lag <= 2s)<br/>14d Msg Partitions + E2EE Keys + 90d Zero-PII Telemetry")]
        Backup[("chat-admin-cli backup-seal / WAL S3<br/>Argon2id + HKDF + ChaCha20-Poly1305 (0 OpenSSL)")]
        GW <--> PG
        PG --> Backup
    end

    SDK <-->|"QUIC (:8444 ALPN chat-v1-quic) hoặc WSS (:443 <=2s Fallback)"| GW
    SDK <-->|"TCP LAN Resume 60% + Rollback"| LanPeer
    UI <-->|"DTLS-SRTP / SFrame"| Peer
    UI <-->|"TURN IP-Bound"| Coturn
    UI <-->|"UDP :40000-49999 Opaque SRTP/SFrame"| SFU
```

---

## 4. Mô Hình Đe Dọa STRIDE Toàn Diện (GĐ1 + GĐ2 + GĐ3 + GĐ4)

Các mối đe dọa nền tảng **TM-01..TM-18** của GĐ1–GĐ3 (Auth `Argon2id`, `EdDSA` JWT & `moka` revoke `0ms`, Refresh reuse detection, BOLA REST/Reports `SEC-G2-M02`, giới hạn body `64 KiB / 26 MiB` `SEC-G2-M01`, BOLA 1-1 P2P & `user_blocks`, `DTLS-SRTP`, chống SSRF TURN/SFU, Push Zero-PII, S3 Magic-Bytes, FTS5 C-FFI, `CallJoinToken <= 5m` `SEC-G3-H01`, hạn ngạch UDP SFU `SEC-G3-H02`, Make-Before-Break, Kick `< 3s` & ngắt UDP khi `SessionRevoked` `SEC-G3-M01`, 5-OS Screen Share & `GpuTexturePool 1..=4096`) giữ nguyên hiệu lực cưỡng chế. Giai đoạn 4 bổ sung **TM-19..TM-26**:

| Mã | Bề mặt tấn công GĐ4 | Nhóm STRIDE | Kịch bản Đe dọa / Abuse-Case | Kiểm soát Giảm thiểu Kỹ thuật Bắt buộc |
| :--- | :--- | :--- | :--- | :--- |
| **TM-19** | Pure-Rust Encrypted SQLite VFS (`encrypted_vfs.rs`, `.keymeta`) | **I**nfo Disclosure / **T**ampering / Memory Safety | Đọc trộm `chat_core.db`/`-wal` khi thiết bị thất lạc; lách mã hóa qua `mmap`; giả mạo khóa mở DB làm hỏng trang B-tree; hoặc lỗi con trỏ/panic xuyên ranh giới C-FFI `sqlite3_vfs`. | `chat_chacha20_vfs` mã hóa từng trang `4.096 B` (`ChaCha20` + `HKDF-SHA256` gắn `page_no`), xác thực canary AEAD `.keymeta` (`ChaCha20-Poly1305`) trước khi mở DB, ép `SQLITE_FCNTL_MMAP_SIZE = 0`, căn chỉnh `#[repr(C)]` + `catch_unwind` + `// SAFETY:` trên mọi callback FFI, `zeroize()` vùng đệm trang và di trú nguyên tử *Encrypt-in-Place* (`encrypt_migration.rs`); khóa khôi phục từ passphrase bắt buộc dẫn xuất qua KDF cứng bộ nhớ `Argon2id` (`SEC-G4-M01`). |
| **TM-20** | E2EE `X3DH`, `Double Ratchet`, `Sender Keys` & `SFrame` (`e2ee/**`, `modules/e2ee/**`) | **S**poofing / **I**nfo Disclosure / **D**oS | Giả mạo `Signed PreKey` để MITM `X3DH`; cạn kiệt kho `One-Time PreKey` (`OPK`); phát lại gói tin/khung media `SFrame`; người bị chặn `user_blocks` thu thập `PreKeyBundle`; người ngoài nhóm tiêm `SenderKey`; hoặc dẫn xuất khóa `SFrame` / `Safety Number` từ định danh công khai (`SEC-G4-H01`). | Xác minh chữ ký `Ed25519` trên `Signed PreKey`, từ chối điểm bậc thấp `X25519` toàn `0`, tiêu thụ `OPK` nguyên tử `FOR UPDATE SKIP LOCKED` (trần `<= 200` OPK chưa nhận -> `429 QUOTA_EXCEEDED`), chặn 2 chiều `user_blocks` trên `GET .../prekey-bundle` (`403`), kiểm tra thành viên trên `sender-keys` (`403`), cửa sổ `SkippedMessageKeys <= 256`, bitmap chống replay `SFrame` 128 gói, cấm `body_text` rõ khi phòng bật E2EE (`SEC-G4-L01`), và bắt buộc khóa `SFrame` / `Safety Number` gắn chặt với bí mật CSPRNG `SenderKey` & khóa công khai thật của đối tác (`SEC-G4-H01`). |
| **TM-21** | iOS NSE `< 24 MB` & App Group Spool (`NotificationServiceExtension/*`, `nse_spool.rs`) | **T**ampering / **D**oS / DB Corruption | Tiến trình phụ iOS NSE mở chung `SQLite WAL` gây hỏng CSDL hoặc vượt trần jetsam `24 MB`; hoặc chèn tên tệp `../` / symlink trong thư mục spool để ghi/xóa tệp ngoài ý muốn. | Swift NSE hoàn toàn `0` liên kết/truy cập `SQLite`/`WAL`, kiểm tra ngân sách bộ nhớ `< 20 MB`, sinh nonce bằng `SecRandomCopyBytes`, ghi nguyên tử `.tmp` -> `*.spool.enc` (`ChaCha20-Poly1305` + `.completeFileProtectionUntilFirstUserAuthentication`); `ingest_ios_nse_spool` từ chối symlink & ký tự ngoài `[A-Za-z0-9._-]`, giới hạn kích thước tệp `<= 256 KiB`, kiểm tra trùng `server_msg_id` và xóa sạch tệp sau khi ghi qua Single-Writer (`SEC-G4-M01`). |
| **TM-22** | Sao lưu AEAD & Truyền LAN QR (`backup_aead*`, `backup_transfer/**`) | **T**ampering / **I**nfo Disclosure / Path Traversal / **D**oS | Sửa 1 byte hoặc cắt cụt bản sao lưu `.bak` / `PG18` trên đĩa/S3; MITM kết nối TCP LAN giữa 2 thiết bị; nhúng `session_id` chứa `../` trong mã QR `chat-lan://v1/` để ghi/xóa tệp ngoài sandbox; hoặc tạo header `.bak` có `m_cost_kib` cực lớn gây OOM (`SEC-G4-H02`). | Sao lưu máy chủ (`chat-admin-cli backup-seal`/`backup-open`, `SEC-G2-L03`) và cục bộ dùng `Argon2id` + `HKDF-SHA256` + `ChaCha20-Poly1305` `64 KiB`/chunk gắn cờ `is_final` chống cắt cụt, ghi tạm `.tmp` xóa sạch khi xác thực thất bại; LAN QR dùng `X25519` tạm thời + đối chiếu `SAS` 6 chữ số + `SHA-256` toàn cục + rollback nguyên tử khi gián đoạn ở `60%`; bắt buộc lọc `session_id` `^[A-Za-z0-9_-]{1,64}$`, dải IP LAN và kẹp biên `Argon2id` trên client (`SEC-G4-H02`). |
| **TM-23** | `ClusterBroker`, `SingleflightCoalescer` & `ShardRouter` (`sync-engine/**`) | **S**poofing / **E**oP (IDOR) / **D**oS | Tiêm khung giả mạo (`SessionRevoked` / `MessageDelivered`) vào cổng TCP nội bộ `:9100` của `ClusterBroker` hoặc phát lại khung cũ (`SEC-G4-M02`); rò rỉ dữ liệu chéo người dùng khi gộp truy vấn `fetch_delta_range` lúc reconnect bão; hoặc đọc nhầm dữ liệu cũ từ Read Replica trễ. | Khóa trần khung `MAX_CLUSTER_FRAME_BYTES = 256 KiB`, chống vòng lặp `origin_node_id == local_node_id`, xác thực `HMAC-SHA256` thời gian hằng (`CLUSTER_SHARED_SECRET` bắt buộc khi bật cluster kèm cửa sổ chống replay `published_at_ms`, `SEC-G4-M02`); `SingleflightCoalescer` (`max_waiters <= 1024`) kiểm tra lại tư cách thành viên của từng caller trước khi trả kết quả dùng chung; `ReadReplicaSelector` tự fallback về Primary khi `lag_ms > 2000` và luôn định tuyến luồng nhạy cảm (`Auth`/biên ghi) vào Primary. |
| **TM-24** | Multi-Region Geo-SFU, TURN IP-Binding & `CLOSE_PRODUCER` (`sfu-node/**`, `calls/**`) | **E**oP (BOLA) / SSRF / Credential Sharing | Thành viên B gửi `CLOSE_PRODUCER` tắt luồng camera/screen-share của thành viên A trong cuộc gọi nhóm; chia sẻ trái phép thông tin xác thực TURN tạm thời sang mạng/thiết bị khác; hoặc đăng ký URL vùng SFU/TURN trỏ vào IP nội bộ gây SSRF. | **Chống BOLA `CLOSE_PRODUCER`**: `SfuRoomRegistry::close_producer` (`producer_close.rs:28-33`) cưỡng chế `existing.user_id == caller.user_id` (`403 Forbidden`), chỉ chủ sở hữu mới đóng được producer và phát `PRODUCER_CLOSED`; **Đóng `SEC-G2-L01`**: `issue_ephemeral_turn_credential` gắn nhãn Zero-PII `<exp>:<uid>:<ip_hash_8hex>` (`HMAC-SHA256`) + `is_forbidden_turn_peer_ip`; `RegionMediaDirectory` chỉ chấp nhận `wss://`/`ws://`/`turn:`/`turns:`/`stun:` với host không thuộc loopback/RFC1918/link-local. |
| **TM-25** | `quinn` QUIC Transport & Mars Smart Heartbeat (`quic/**`, `quic_client/**`) | **S**poofing / Replay (`0-RTT`) / **D**oS | Phát lại gói `0-RTT` Early Data trên QUIC để nhân đôi tác vụ ghi tin nhắn/gọi điện (`RFC 9001`); kẹt kết nối khi mạng doanh nghiệp chặn UDP `:8444`; hoặc cạn tài nguyên do kết nối QUIC treo chưa xác thực. | `build_quic_server_config` (`gateway/src/quic/tls.rs:42`) khóa cứng `max_early_data_size = 0` + chốt chặn chiều sâu `verify_zero_rtt_frame_safe` từ chối mọi khung không phải `Ping` trên `0-RTT`; bắt buộc `ClientHello` xác thực JWT `EdDSA` trong `10s` với trần khung `256 KiB` nén / `1 MiB` giải nén; `build_quinn_client_config` giữ chính sách chứng chỉ *fail-closed* (`RootCertStore::empty()` khi không ghim CA riêng, tuyệt đối không tắt kiểm tra TLS) và `TransportConnector` tự động chuyển sang `WSS/TLS 1.3` (`rustls-tls-webpki-roots`) trong `<= 2.000 ms` (`SEC-G4-L01`). |
| **TM-26** | Decoupled Remote Client Telemetry (`modules/telemetry/**`, `telemetry/**`) | **I**nfo Disclosure (PII Leak) / **D**oS | Vô tình hoặc cố ý gửi `user_id`, `email`, `ip_address`, `conversation_id` lên kho phân tích từ xa; hoặc spam ngập hàng đợi ghi CSDL bằng sự kiện giả. | Mặc định **opt-out (`enabled = false`)** trên cả Client lẫn Server; DTO bật cứng `#[serde(deny_unknown_fields)]` trả `400 INVALID_INPUT` ngay khi xuất hiện bất kỳ trường lạ/PII nào; bảng `telemetry_client_events` **0 cột định danh người dùng/thiết bị/IP**; áp GCRA `12 request/phút/thiết bị` (`429`), trần `<= 50 events/batch`, hàng đợi bất đồng bộ giới hạn `try_send` (quá tải tự hủy mẫu, không bao giờ chặn luồng nhắn tin). |

---

## 5. Đối Chiếu Chuẩn OWASP ASVS v4.0.3 (L2) & OWASP API Security Top 10 (2023)

| Hạng mục OWASP API Top 10 (2023) | Trạng thái GĐ4 | Đối sách Kiến trúc & Mã nguồn Thực thi (GĐ1–GĐ4, Đã Xác Minh Đóng Vòng 2) |
| :--- | :---: | :--- |
| **API1:2023 — Broken Object Level Authorization (BOLA)** | **ĐẠT** | Khóa quyền sở hữu trên REST/WS/SFU (`SEC-G2-M02`, `SEC-G3-H01`), `CLOSE_PRODUCER` (`existing.user_id == user_id` -> `403`), `GET .../prekey-bundle` chặn 2 chiều `user_blocks` (`403`), `POST/GET .../sender-keys` bắt buộc thuộc `conversation_members` (`403`), và `SingleflightCoalescer` hậu kiểm tư cách thành viên cho từng người gọi. |
| **API2:2023 — Broken Authentication** | **ĐẠT** | `Argon2id` + `Ed25519` (`EdDSA`), thu hồi phiên `0ms` toàn cụm qua `moka` + `ClusterBroker` ký `HMAC-SHA256` bắt buộc (`CLUSTER_SHARED_SECRET >= 32` ký tự, chặn `CHANGE_ME_*`, cửa sổ chống replay `<= 60.000 ms`, `SEC-G4-M02`), xác minh chữ ký `Ed25519` trên `Signed PreKey` & `Safety Number` thật (`SEC-G4-H01`), dẫn xuất khóa mở DB khôi phục bằng `Argon2id` (`m = 32 MiB, t = 2`) gắn muối `.keymeta` & khóa spool iOS NSE *fail-closed* (`SEC-G4-M01`), cấm `0-RTT` QUIC (`max_early_data_size = 0`). |
| **API3:2023 — Broken Object Property Level Authorization** | **ĐẠT** | DTO định kiểu tĩnh, `#[serde(deny_unknown_fields)]` trên toàn bộ API Telemetry (`400` khi gửi `user_id`/`email`), chặn triệt để `body_text` rõ trên mọi `MessageType` trong phòng bật E2EE (`SEC-G4-L01`), kẹp cứng `sframe_epoch >= 1`, `one_time_prekeys <= 100/lần`, `distributions <= 256`. |
| **API4:2023 — Unrestricted Resource Consumption** | **ĐẠT** | Tách giới hạn body `64 KiB / 26 MiB`, trần kho `200` OPK chưa nhận (`429 QUOTA_EXCEEDED`), GCRA Telemetry `12/phút/thiết bị` + hàng đợi `try_send`, `MAX_CLUSTER_FRAME_BYTES = 256 KiB`, tự dọn LRU `media_cache` khi đĩa `< 50 MiB`, và kẹp biên `Argon2id` (`m_cost_kib in 256..=262_144`, `t <= 10`, `p <= 4`) trên cả sao lưu máy chủ lẫn header `.bak` phía client (`SEC-G4-H02`). |
| **API5..API7 — BFLA, Business Flows & SSRF** | **ĐẠT** | RBAC `OWNER`/`ADMIN`/`MEMBER`, Unix Socket `0660`, chặn 2 chiều `user_blocks` xuyên suốt Chat/Call/MBB/E2EE, TURN IP-binding `:ip_hash_8hex` (`SEC-G2-L01`), lọc SSRF IPv4/IPv6 trên TURN, SFU UDP, `RegionMediaDirectory` và `QrPairingPayload` LAN (`session_id` `^[A-Za-z0-9_-]{1,64}$`, `chunk_size` `4 KiB..=1 MiB`, địa chỉ LAN RFC1918/loopback/link-local/ULA, đồng bộ `SAS` `X25519`, `SEC-G4-H02`). |
| **API8..API10 — Misconfiguration, Inventory & External APIs** | **ĐẠT** | Ghim `100%` `@sha256` digest ảnh container (`SEC-G2-L01`), ghim `100%` 40-char commit SHA GitHub Actions + `permissions: contents: read` + `cargo-audit` (`SEC-G2-L02`), sao lưu AEAD `0` OpenSSL (`SEC-G2-L03`), khóa hợp đồng đóng băng `48fa039..HEAD`, `CircuitBreaker` cho S3/APNs/FCM. |

---

## 6. Cổng Quét Bảo Mật Tự Động DevSecOps (Automated Security Gates — GĐ4)

Quy trình CI/CD (`.github/workflows/ci.yml` và `.github/workflows/release-5os.yml`) cưỡng chế **6 cổng chặn cứng (Fail-Fast Gates)**:

1. **Cổng 1 — Supply-Chain & CI Hardening (`SEC-G2-L01`, `SEC-G2-L02`)**: `permissions: contents: read`, kiểm tra tự động `100%` GitHub Actions ghim SHA 40 ký tự, ảnh dịch vụ/build ghim `@sha256:...` và chạy job `cargo-audit` đối chiếu RustSec Advisory DB.
2. **Cổng 2 — SAST & Khóa Cứng AST Linter (`Cargo.toml` + `clippy.toml`)**: `cargo clippy --workspace --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` (`complexity <= 15`, `lines <= 60`, cấm `Validation::default`, `unbounded_channel`, `unwrap/expect/panic`).
3. **Cổng 3 — Kiến Trúc, `0` OpenSSL, iOS NSE Isolation & Độc Quyền `unsafe` (`scripts/check-dependency-policy.{ps1,sh}`)**: Khóa `0` `openssl`/`openssl-sys`, chỉ cho phép `unsafe` tại đúng `fts_vi.rs` & `encrypted_vfs.rs` (+ `frb_generated`), `0` tham chiếu SQLite/WAL trong `NotificationServiceExtension`, `<= 400` dòng/file và FSD 6 tầng sạch `100%`.
4. **Cổng 4 — Fuzz & Property Testing Bộ Phân Tích Mạng (`SEC-G2-L03`)**: `server/sfu-node/tests/rtp_sdp_fuzz_property_test.rs` kiểm chứng 6.000+ biến thể gói `RTP/RFC 8285` cắt cụt/ngẫu nhiên và `SDP` dị dạng với `0` panic.
5. **Cổng 5 — Kiểm Chứng Sao Lưu AEAD & Ngân Sách Đóng Gói 5 OS**: Kiểm chứng niêm phong/mở khóa AEAD (`backup-seal`/`backup-open`) chống sửa đổi 1 byte và `scripts/packaging/verify-package-budgets.{ps1,sh}` (`Desktop <= 45 MB`, `AppImage <= 75 MB`, `Mobile <= 35 MB`, `0` PipeWire/DBus bundle).
6. **Cổng 6 — Kiểm Thử Xâm Nhập & Abuse-Case Động Trên PostgreSQL 18 Thực Tế (`TEST_REQUIRE_LIVE_DB=1`)**:
   - GĐ1–GĐ3: `security_and_quota_test.rs`, `media_security_and_zero_pii_test.rs`, `phase2_appsec_abuse_test.rs`, `phase3_appsec_abuse_test.rs`, `phase3_appsec_sfu_hardening_test.rs`.
   - **GĐ4 (`phase4_appsec_abuse_test.rs` & `phase4_appsec_round2_test.rs`)**: Kiểm chứng trên PG18 thật chặn BOLA `CLOSE_PRODUCER` chéo peer (`Forbidden`), chống giả mạo IP / SSRF trên TURN IP-binding (`SEC-G2-L01`), chống giả mạo chữ ký `Signed PreKey` (`400`) / cạn kiệt `OPK > 200` (`429`) / vượt rào `user_blocks` & non-member `sender-keys` (`403`), chặn lộ `body_text` rõ trên toàn bộ `MessageType` trong phòng E2EE (`SEC-G4-L01`), cưỡng chế `CLUSTER_SHARED_SECRET >= 32` ký tự + chữ ký `HMAC-SHA256` & cửa sổ chống replay `<= 60.000 ms` trên `ClusterBroker` (`SEC-G4-M02`), từ chối PII `user_id` trên Telemetry (`400`) + giới hạn lũ GCRA `12/phút/thiết bị` (`429`) + Zero-PII JSON logs, và phát hiện sửa đổi 1 byte / cắt cụt trên luồng sao lưu AEAD (`SEC-G2-L03`).
