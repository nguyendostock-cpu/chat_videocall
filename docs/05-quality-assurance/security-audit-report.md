# Báo Cáo Kiểm Toán Bảo Mật Ứng Dụng Độc Lập (AppSec Audit Report — GĐ1, GĐ2, GĐ3 & GĐ4)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Đơn vị kiểm toán độc lập**: `agile-security` (`sec-audit-p4` — Wave 4A `WP-41`, thực thi Kiểm toán Độc lập Giai đoạn 4 tuân thủ nghiêm ngặt quy tắc *Zero Self-Review*)
- **Ngày kiểm toán**: `2026-11-24`
- **Phiên bản mã nguồn kiểm toán**: Nhánh `main @ f2fa7d7` (Khóa hợp đồng đóng băng `48fa039..HEAD`, bao phủ GĐ1 `WP-00`..`WP-12`, GĐ2 `WP-13`..`WP-21`, GĐ3 `WP-22`..`WP-30` và GĐ4 `WP-31`..`WP-40`)
- **Khung tiêu chuẩn tham chiếu**: NIST SSDF (SP 800-218), OWASP ASVS v4.0.3 (Level 2), OWASP API Security Top 10 (2023), STRIDE Threat Modeling (`security-design.md` v3.0), `ADR-001`..`ADR-010`, CWE & CVSS v3.1
- **Phán quyết Kiểm toán Giai đoạn 4 (Vòng 1)**: **`[SECURITY FAIL - CẦN KHẮC PHỤC]`**

> [!WARNING]
> **Tóm tắt Điều hành Giai đoạn 4 (`WP-41` — Vòng 1)**:
> 1. **Đóng triệt để `100%` nợ bảo mật chuyển tiếp `SEC-G2-L01..L03`**: Cả 3 hạng mục **`SEC-G2-L01`** (TURN IP/ASN-binding Zero-PII `:ip_hash_8hex` + ghim `@sha256` digest toàn bộ ảnh container), **`SEC-G2-L02`** (CSPRNG `SystemRandom`/`SecRandomCopyBytes` tại lõi mật mã + `permissions: contents: read` + ghim `100%` 40-char commit SHA GitHub Actions + `cargo-audit`) và **`SEC-G2-L03`** (sao lưu máy chủ AEAD `Argon2id` + `ChaCha20-Poly1305` `0` OpenSSL + kiểm thử fuzz/property parser `RTP/SDP` 6.000+ biến thể) đều đã được xác minh **`CLOSED (VERIFIED)`**.
> 2. **Kiến trúc nền tảng Server & Lõi VFS/E2EE đạt chuẩn cao**: Ranh giới C-FFI `encrypted_vfs.rs` (`#[repr(C)]`, `catch_unwind`, `SQLITE_FCNTL_MMAP_SIZE = 0`, `.keymeta` AEAD, `Zeroize`), lõi mật mã `core-sdk/src/e2ee/**`, iOS NSE Swift (`< 24 MB`, `0` SQLite WAL), `CLOSE_PRODUCER` chống BOLA, `SingleflightCoalescer` hậu kiểm thành viên, `quinn` QUIC `max_early_data_size = 0` và Telemetry `#[serde(deny_unknown_fields)]` + GCRA `12/phút/thiết bị` đều vượt qua kiểm thử xâm nhập trên PostgreSQL 18 thật (`5/5` ca `phase4_appsec_abuse_test.rs` PASS).
> 3. **Lý do ban hành `[SECURITY FAIL - CẦN KHẮC PHỤC]`**: Quá trình rà soát mã nguồn độc lập phát hiện **`2` lỗ hổng mức `High` (`SEC-G4-H01`, `SEC-G4-H02`), `2` mức `Medium` (`SEC-G4-M01`, `SEC-G4-M02`) và `1` mức `Low` (`SEC-G4-L01`)** nằm ở tầng tích hợp FRB v2 facade (`core-sdk/src/api/phase4_*`), bộ giải mã backup/LAN QR phía client (`core-sdk/src/backup_transfer/**`) và cấu hình `ClusterBroker` tùy chọn. Theo quy tắc cổng chất lượng `agile-security`, dự án bắt buộc khắc phục triệt để tối thiểu các lỗ hổng `High` (khuyến nghị đóng trọn `5/5` mục) và chạy Tái kiểm toán Vòng 2 trước khi mở khóa Gate 3 GĐ4.

---

## 1. Xác Minh Đóng Triệt Để Nợ Bảo Mật Chuyển Tiếp (`SEC-G2-L01..L03`)

*(Ghi chú kế thừa GĐ3: `SEC-G2-M01`, `SEC-G2-M02`, `SEC-G3-H01`, `SEC-G3-H02`, `SEC-G3-M01`, `SEC-G3-L01`, `SEC-G3-L02` đã `CLOSED (VERIFIED)` từ `WP-29` Vòng 2 và tiếp tục giữ nguyên hiệu lực bảo vệ).*

| Mã phát hiện | Mức độ gốc | Trạng thái tại GĐ4 | Bằng chứng Mã nguồn, CI/Infra & Kiểm thử Xác minh |
| :--- | :---: | :---: | :--- |
| **`SEC-G2-L01`** | **Low**<br/>`CWE-1104` / `CWE-918` | **`CLOSED (VERIFIED)`** | • **TURN IP/Subnet-Binding (`server/common/src/turn_binding.rs:59-188`, `server/gateway/src/modules/calls/{domain.rs:42-74,handlers.rs:127-168}`)**: Mặc định bật `turn_ip_binding_enabled = true`, chuẩn hóa IPv4-mapped IPv6 và gắn hậu tố Zero-PII `<exp>:<uid>:<ip_hash_8hex>` (`HMAC-SHA256`, đối chiếu hằng thời gian `constant_time_eq`), kết hợp `is_forbidden_turn_peer_ip` chặn toàn diện RFC1918, loopback, link-local `169.254.169.254`, CGNAT, ULA và `::ffff:*`.<br/>• **Container SHA256 Digest Pinning (`deploy/docker-compose.yml:62,92,115,137,160,187`, `deploy/ci/Dockerfile.flutter-sdk:7`, `.github/workflows/ci.yml:37,51`)**: `100%` ảnh ngoài (`postgres:18.3`, `minio`, `mc`, `coturn`, `nginx`, `prometheus`, `ubuntu:24.04`) ghim cứng `@sha256:...`. |
| **`SEC-G2-L02`** | **Low**<br/>`CWE-338` / `CWE-829` | **`CLOSED (VERIFIED)`** | • **CSPRNG (`OsRng` / `SystemRandom`)**: Toàn bộ điểm sinh khóa mật mã dùng `ring::rand::SystemRandom` (`core-sdk/src/e2ee/crypto.rs:80,120,168,214`, `storage/{vfs_crypto.rs:101,vfs_keymeta.rs:48}`, `backup_transfer/{lan_crypto.rs:42,lan_sender.rs:201,local_backup.rs:61}`, `server/common/src/backup_aead_format.rs:101`, `gateway/src/{modules/auth/crypto.rs:26,quic/tls.rs:98}`) và `SecRandomCopyBytes` trên iOS NSE (`KeychainSpoolKeyStore.swift:41`, `SpoolCrypto.swift:31`).<br/>• **GitHub Actions & `cargo-audit` (`.github/workflows/{ci.yml:13-14,76-85,231-244,release-5os.yml:17-18}`)**: Khóa `permissions: contents: read`, `100%` `uses:` ghim commit SHA 40 ký tự (có step CI tự kiểm), và job `cargo-audit` tự động. |
| **`SEC-G2-L03`** | **Low**<br/>`CWE-327` / `CWE-20` | **`CLOSED (VERIFIED)`** | • **Sao lưu AEAD Pure-Rust (`server/common/src/{backup_aead.rs,backup_aead_format.rs}`, `server/admin-cli/src/backup_cmd.rs`, `deploy/backup/{backup-persistent.sh:104-110,wal-archive-s3.sh:105-115}`)**: Thay thế hoàn toàn `openssl enc` bằng luồng AEAD `Argon2id` + `HKDF-SHA256` + `ChaCha20-Poly1305` `64 KiB`/chunk gắn AAD `(header_raw, chunk_idx, is_final)`, ghi nguyên tử `.tmp` + `rename` và tự xóa tệp tạm khi sai tag.<br/>• **Fuzz/Property Parser RTP/SDP (`server/sfu-node/tests/rtp_sdp_fuzz_property_test.rs`)**: Kiểm chứng tất định `4.000` gói RTP ngẫu nhiên, biên cắt cụt RFC 3550/8285 và `2.000` chuỗi SDP dị dạng (`0` panic, `0` `unsafe`). |

---

## 2. Kết Quả Rà Soát Mã Nguồn Chuyên Sâu Giai Đoạn 4 (STRIDE Secure Code Review)

| Miền Kiểm Toán | Tệp Mã Nguồn Trọng Tâm | Kết Quả Đánh Giá An Toàn Thực Chất | Đánh Giá |
| :--- | :--- | :--- | :---: |
| **Pure-Rust Encrypted SQLite VFS** | `core-sdk/src/storage/{encrypted_vfs.rs,vfs_crypto.rs,vfs_keymeta.rs,encrypt_migration.rs}` | `encrypted_vfs.rs` (`316` dòng) căn chỉnh `#[repr(C)]`, đầy đủ chú giải `// SAFETY:`, bọc `catch_unwind` trên mọi callback C-FFI SQLite, kẹp cứng `SQLITE_FCNTL_MMAP_SIZE = 0` chống lách mã hóa qua `mmap`, xóa trắng buffer trang bằng `zeroize()` trong `xWrite`, xác thực canary AEAD `.keymeta` trước khi mở DB và di trú *Encrypt-in-Place* an toàn. *(Lưu ý tầng API mở khóa passphrase xem `SEC-G4-M01`)*. | **PASS (Core)** |
| **Lõi Mật Mã E2EE & FRB v2 Facade** | `core-sdk/src/e2ee/**`, `core-sdk/src/api/{phase4_e2ee.rs,phase4_e2ee_ops.rs}` | Lõi `core-sdk/src/e2ee/**` bật `#![forbid(unsafe_code)]`, từ chối điểm bậc thấp `X25519` toàn `0`, xác minh nghiêm ngặt `verify_strict` `Ed25519`, giới hạn `SkippedMessageKeys <= 256` và bitmap chống replay `SFrame` 128 gói. **Tuy nhiên**, tầng facade `phase4_e2ee*.rs` đang dẫn xuất khóa `SFrame` và khóa công khai `Safety Number` đối tác từ chuỗi định danh công khai thay vì `GroupSenderKeyStore` & `PreKeyBundle` thật (**`SEC-G4-H01`**). | **FAIL (`SEC-G4-H01`)** |
| **Sao Lưu AEAD Cục Bộ & Truyền LAN QR** | `core-sdk/src/backup_transfer/**`, `core-sdk/src/api/phase4_backup.rs` | Luồng `X25519` + `HKDF` + `ChaCha20-Poly1305` + kiểm tra `SHA-256` toàn cục + rollback nguyên tử khi đứt kết nối ở `60%` hoạt động đúng thiết kế. **Tuy nhiên**, `QrPairingPayload::validate` chưa lọc ký tự `../` trên `session_id` (gây Path Traversal ghi/xóa tệp `.lan.part`) và `local_backup_codec::parse_header` chưa kẹp biên `Argon2id` từ header `.bak` không tin cậy (**`SEC-G4-H02`**). | **FAIL (`SEC-G4-H02`)** |
| **iOS NSE `< 24 MB` & App Group Spool** | `client/ios/NotificationServiceExtension/*.swift`, `core-sdk/src/e2ee/nse_spool.rs` | Swift NSE hoàn toàn **`0` import/truy cập SQLite hay WAL**, kiểm tra ngân sách RAM `< 20 MB`, dùng `SecRandomCopyBytes` + `CryptoKit.ChaChaPoly`, ghi nguyên tử `.tmp` -> `*.spool.enc` với `.completeFileProtectionUntilFirstUserAuthentication`. `nse_spool.rs` chặn symlink, lọc tên tệp `[A-Za-z0-9._-]`, giới hạn `<= 256 KiB` và xóa tệp sau khi ghi. *(Cần bỏ fallback `db_dir_path` tại `phase4_e2ee_ops.rs` theo `SEC-G4-M01`)*. | **PASS (Swift/Core)** |
| **Stateless Cluster, Singleflight & Sharding** | `server/sync-engine/src/{broker/*,coalescer/mod.rs,sharding/*}` | Khóa `MAX_CLUSTER_FRAME_BYTES = 256 KiB`, chống lặp `origin_node_id`, `SingleflightCoalescer` hậu kiểm tư cách thành viên cho từng caller (chống rò rỉ chéo IDOR), `ReadReplicaSelector` tự ngắt về Primary khi `lag_ms > 2000`. **Tuy nhiên**, `ClusterConfig::validate` và `cluster_wire.rs` vẫn cho phép chạy `CLUSTER_ENABLED=true` khi thiếu `CLUSTER_SHARED_SECRET` và thiếu kiểm tra độ tươi `published_at_ms` (**`SEC-G4-M02`**). | **WARN (`SEC-G4-M02`)** |
| **SFU `CLOSE_PRODUCER` & `RegionMediaDirectory`** | `server/sfu-node/src/{room/producer_close.rs,region/directory.rs}` | `close_producer` bắt buộc đối chiếu `existing.user_id == user_id` (`403 Forbidden`), dọn route UDP tức thì và phát `PRODUCER_CLOSED`; `RegionMediaDirectory` từ chối mọi URL vùng trỏ tới loopback, RFC1918, link-local hoặc scheme lạ. | **PASS** |
| **Gateway QUIC, E2EE API & Zero-PII Telemetry** | `server/gateway/src/{quic/*,modules/e2ee/*,modules/telemetry/*,ws_dispatch/*}` | `quic/tls.rs` khóa cứng `max_early_data_size = 0` (`RFC 9001` anti-0-RTT replay) + `verify_zero_rtt_frame_safe`; E2EE API xác minh chữ ký `Signed PreKey`, tiêu thụ OPK nguyên tử `FOR UPDATE SKIP LOCKED` (`<= 200` -> `429`), chặn `user_blocks` & non-member `sender-keys` (`403`); Telemetry bật `#[serde(deny_unknown_fields)]`, GCRA `12/phút/thiết bị` và `0` cột PII. *(Lưu ý nhỏ `SEC-G4-L01` về `body_text` trên `MessageType != Text` và kho root cert QUIC client)*. | **PASS (Server)** |
| **5-OS Packaging & Flutter FSD Boundary** | `scripts/packaging/*`, `client/lib/{shared/sdk,app}/**` | Tách ký hiệu debug, bật `--obfuscate`, khóa `RPATH`, xóa cứng `libpipewire`/`libdbus` khỏi AppImage, kiểm tra `0` SQLite/WAL trong NSE; Flutter FSD tuân thủ ranh giới 1 chiều sạch `100%`. | **PASS** |

---

## 3. Chi Tiết Phát Hiện Lỗ Hổng Giai Đoạn 4 & Hướng Dẫn Khắc Phục (`SEC-G4-*`)

- **Tổng hợp mức độ nghiêm trọng (Vòng 1)**: **`0` Critical | `2` High | `2` Medium | `1` Low**

### 3.1. `SEC-G4-H01` — Dẫn xuất khóa `SFrame` `0`-Entropy từ định danh công khai & Khóa công khai đối tác giả lập tại tầng FRB v2 Facade
- **Mức độ & Phân loại**: **High** (`CVSS v3.1: 8.1` — `AV:N/AC:L/PR:L/UI:N/S:U/C:H/I:H/A:N`) | **`CWE-330`**, **`CWE-321`**, **`CWE-345`**
- **Vị trí tệp & dòng**:
  - `core-sdk/src/api/phase4_e2ee.rs:208-228` (`e2ee_derive_sframe_key`)
  - `core-sdk/src/api/phase4_e2ee_ops.rs:87-112, 132-143, 163-177` (`derive_sframe_seed`, `resolve_peer_safety_number`, `deterministic_peer_pubkeys`)
- **Đơn vị chịu trách nhiệm khắc phục**: `dev-wp40`
- **Mô tả kỹ thuật & Tác động**:
  1. Mặc dù lõi mật mã `core-sdk/src/e2ee/sender_keys.rs:172-183` (`GroupSenderKeyStore::derive_own_sframe_key`) đã cài đặt chuẩn việc dẫn xuất khóa `SFrame` bằng `HKDF-SHA256` từ khóa chuỗi bí mật `chain_key` sinh bởi CSPRNG `SystemRandom`, hàm API `e2ee_derive_sframe_key` lại bỏ qua `GroupSenderKeyStore` và gọi `derive_sframe_seed(room_id, conv_id, local_uid)` = `SHA256("chat-sframe-seed-v1|" || room_id || "|" || conv_id || "|" || local_uid)`. Cả 4 tham số (`room_id`, `conv_id`, `local_uid`, `epoch`) đều là định danh công khai mà máy chủ Gateway/SFU và mọi thành viên đều biết, khiến khóa đối xứng `SFrame` (`key_b64`) có **0 bit entropy bí mật**, làm mất tính bảo mật đầu-cuối của media trước máy chủ SFU bị xâm nhập.
  2. Tương tự, `resolve_peer_safety_number` gọi `deterministic_peer_pubkeys(peer_user_id)` (`SHA256("chat-e2ee-peer-sign-v1|" || peer_user_id)`) để tự tổng hợp cặp khóa công khai giả cho đối tác khi `IdentityTrustStore` chưa có bản ghi, thay vì nạp và xác minh chữ ký `PreKeyBundle` thật từ `GET /api/v1/e2ee/users/{id}/prekey-bundle`. Điều này làm vô hiệu hóa khả năng phát hiện tấn công MITM qua mã an toàn 60 chữ số (*Safety Number*) và cảnh báo *Key Change*.
- **Biện pháp khắc phục bắt buộc**:
  1. Gắn `GroupSenderKeyStore` vào `Phase4RuntimeState`; trong `e2ee_derive_sframe_key`, bắt buộc sinh/nạp `SenderKeyRecord` từ CSPRNG `SystemRandom` và gọi `GroupSenderKeyStore::derive_own_sframe_key` (phân phối tới thành viên qua `POST /api/v1/e2ee/conversations/{id}/sender-keys` bọc AEAD). Xóa bỏ hoàn toàn hàm `derive_sframe_seed`.
  2. Xóa bỏ hoàn toàn hàm `deterministic_peer_pubkeys`; trong `resolve_peer_safety_number`, nếu `IdentityTrustStore` chưa có khóa thật của đối tác thì bắt buộc truy vấn `PreKeyBundle` thật qua `rt.http()` (xác minh chữ ký `Ed25519` trên `Signed PreKey`) trước khi gọi `observe_peer_identity`, trả lỗi *fail-closed* (`NotFound` / `ServiceUnavailable`) nếu đối tác chưa đăng ký khóa E2EE.

### 3.2. `SEC-G4-H02` — Path Traversal qua `session_id` trong mã QR LAN Transfer & Thiếu giới hạn trần `Argon2id` khi đọc Header `.bak` phía Client
- **Mức độ & Phân loại**: **High** (`CVSS v3.1: 8.1` — `AV:N/AC:L/PR:N/UI:R/S:U/C:N/I:H/A:H`) | **`CWE-22`**, **`CWE-770`**
- **Vị trí tệp & dòng**:
  - `core-sdk/src/backup_transfer/lan_crypto.rs:118-133` (`QrPairingPayload::validate`)
  - `core-sdk/src/backup_transfer/lan_transfer.rs:66, 121-128, 297-300` (`staging_part_path`) & `core-sdk/src/api/phase4_backup.rs:186-211, 291-304`
  - `core-sdk/src/backup_transfer/local_backup_codec.rs:68-73, 142-158` (`parse_header` / `derive_backup_aead_key`)
- **Đơn vị chịu trách nhiệm khắc phục**: `dev-wp33` & `dev-wp40`
- **Mô tả kỹ thuật & Tác động**:
  1. **`CWE-22` Path Traversal**: `QrPairingPayload::validate()` chỉ kiểm tra `!self.session_id.is_empty()` mà không chặn dấu phân cách thư mục (`/`, `\`, `..`). Khi người dùng quét mã QR độc hại `chat-lan://v1/<base64url>`, hàm `staging_part_path` thực thi `parent.join(format!("{session_id}.lan.part"))` (trong Rust, `Path::join` với đường dẫn tương đối `../../...` thoát khỏi thư mục DB và với đường dẫn tuyệt đối sẽ ghi đè gốc), dẫn tới ghi tệp tùy ý khi nhận chunk và xóa tệp tùy ý khi gọi `lan_transfer_cancel` / `rollback_transfer`. Ngoài ra `lan_addr` chưa giới hạn trong dải IP LAN riêng tư/loopback/link-local, và `derive_preview_sas` (`phase4_backup.rs:291`) băm thiếu `receiver_pub` so với `LanSessionKeys::sas_code`.
  2. **`CWE-770` Client OOM/CPU DoS**: Khác với bản cài đặt phía server (`server/common/src/backup_aead_format.rs:75-89` khóa chặt `m_cost_kib <= 262_144`, `t_cost <= 10`, `p_cost <= 4`), hàm `core-sdk/src/backup_transfer/local_backup_codec.rs:142-146` nhận trực tiếp `m_cost_kib`, `t_cost`, `p_cost` kiểu `u32` từ 68 byte header chưa xác thực của tệp `.bak` rồi truyền thẳng vào `Argon2`. Tệp `.bak` giả mạo chỉ 68 byte đặt `m_cost_kib = 4_194_304` (`4 GiB`) sẽ gây tràn bộ nhớ (OOM kill) tức thì trên Android/iOS.
- **Biện pháp khắc phục bắt buộc**:
  1. Tại `QrPairingPayload::validate()` và `cancel_and_rollback_lan_transfer`: bắt buộc `session_id` dài `1..=64` chỉ gồm `[A-Za-z0-9_-]`; kiểm tra `lan_addr` là `SocketAddr` hợp lệ thuộc dải RFC1918 / link-local / loopback (`port != 0`); kẹp biên `chunk_size_bytes` (`4 KiB..=1 MiB`) và đồng bộ hiển thị mã `SAS` sau bước bắt tay `X25519`.
  2. Tại `core-sdk/src/backup_transfer/local_backup_codec.rs:parse_header`: áp trần `m_cost_kib <= 262_144` (`256 MiB`), `t_cost in 1..=10`, `p_cost in 1..=4` trước khi gọi `Argon2::hash_password_into`.

### 3.3. `SEC-G4-M01` — Dẫn xuất khóa mở DB khôi phục bằng `SHA-256` đơn vòng không muối & Fallback khóa Spool iOS NSE từ đường dẫn thư mục
- **Mức độ & Phân loại**: **Medium** (`CVSS v3.1: 6.2` — `AV:L/AC:L/PR:N/UI:N/S:U/C:H/I:N/A:N`) | **`CWE-916`**, **`CWE-330`**
- **Vị trí tệp & dòng**: `core-sdk/src/api/phase4_state.rs:361-378`, `core-sdk/src/api/phase4_storage.rs:75-100`, `core-sdk/src/api/phase4_e2ee_ops.rs:145-154`, `core-sdk/src/api/phase4_e2ee.rs:232-243`
- **Đơn vị chịu trách nhiệm khắc phục**: `dev-wp40`
- **Mô tả & Khắc phục**: `unlock_encrypted_db` khi nhận passphrase chữ của người dùng đang gọi `parse_or_derive_secret_key32` dùng 1 vòng `SHA-256` tĩnh thay vì `Argon2id` có muối; và `resolve_ios_nse_spool_key` fallback sang băm chuỗi `rt.config().db_dir_path` khi vắng khóa trong `SecretStore`. **Khắc phục**: Dẫn xuất passphrase khôi phục qua `Argon2id` (`m >= 32768 KiB, t >= 2`) gắn muối `.keymeta`; xóa fallback `db_dir_path` trong `resolve_ios_nse_spool_key` (*fail-closed* `Unauthenticated`) và khóa `spool_dir_path` nằm trong thư mục App Group / `db_dir_path`.

### 3.4. `SEC-G4-M02` — Cho phép `CLUSTER_ENABLED=true` không bắt buộc `CLUSTER_SHARED_SECRET`, thiếu cửa sổ chống Replay & Giá trị mặc định mẫu trong Compose
- **Mức độ & Phân loại**: **Medium** (`CVSS v3.1: 5.9` — `AV:A/AC:H/PR:N/UI:N/S:U/C:L/I:H/A:H`) | **`CWE-306`**, **`CWE-294`**, **`CWE-798`**
- **Vị trí tệp & dòng**: `server/common/src/config_phase4.rs:100-113`, `server/sync-engine/src/broker/cluster_wire.rs:103-114`, `deploy/docker-compose.yml:282,312`
- **Đơn vị chịu trách nhiệm khắc phục**: `dev-wp32`, `dev-wp36`, `dev-wp39`
- **Mô tả & Khắc phục**: Khi `CLUSTER_ENABLED=true` mà không đặt `CLUSTER_SHARED_SECRET`, `ClusterConfig::validate` vẫn cho khởi chạy và `decode_wire_body` chấp nhận khung TCP không có chữ ký `HMAC-SHA256` (cho phép tiến trình cùng mạng nội bộ tiêm `SessionRevoked` ngắt kết nối hàng loạt); đồng thời chưa kiểm tra độ lệch thời gian `published_at_ms` chống phát lại khung cũ, và `docker-compose.yml` dùng fallback `CHANGE_ME_CLUSTER_SECRET`. **Khắc phục**: Bắt buộc `CLUSTER_SHARED_SECRET` dài `>= 32` ký tự (từ chối `CHANGE_ME_*`) khi `CLUSTER_ENABLED=true`, kiểm tra `|now_ms - published_at_ms| <= 60_000` trong `ClusterBroker`, và đổi Compose sang `${CLUSTER_SHARED_SECRET:?...}`.

### 3.5. `SEC-G4-L01` — Lọt `body_text` rõ trên tin nhắn `MEDIA` trong phòng E2EE & Kho Root CA rỗng mặc định trong `build_quinn_client_config`
- **Mức độ & Phân loại**: **Low** (`CVSS v3.1: 4.3` — `AV:N/AC:L/PR:L/UI:N/S:U/C:L/I:N/A:N`) | **`CWE-319`**, **`CWE-295`**
- **Vị trí tệp & dòng**: `server/gateway/src/ws_dispatch/handlers.rs:45-57`, `core-sdk/src/transport/quic_client/tls.rs:34-45`
- **Đơn vị chịu trách nhiệm khắc phục**: `dev-wp37`, `dev-wp35`
- **Mô tả & Khắc phục**: (1) `ws_dispatch/handlers.rs:49-56` chỉ chặn `body_text` rõ khi `msg_type == Text`, cho phép gửi chú thích rõ qua `MessageType::Media` trong phòng đã bật `e2ee_enabled = true` -> cần chặn `!body_text.is_empty()` cho mọi `MessageType` khi phòng bật E2EE và `e2ee_ciphertext` rỗng. (2) `build_quinn_client_config` khởi tạo `RootCertStore::empty()` mà chưa nạp `webpki-roots` khi `custom_root_certs_der` rỗng (fail-closed sang WSS an toàn nhưng khiến kết nối QUIC tới chứng chỉ CA công cộng thất bại) -> nạp kho chứng chỉ gốc WebPKI mặc định khi không truyền custom DER.

---

## 4. Kết Quả Quét Tự Động SAST, Policy Gate & Kiểm Thử Xâm Nhập Live PG18 (`WP-41`)

### 4.1. Cổng Quét Tĩnh, Khóa Hợp Đồng & Chính Sách Phụ Thuộc

| Hạng mục Quét | Lệnh Kiểm Chứng Thực Thi | Kết quả Thực tế |
| :--- | :--- | :--- |
| **Khóa Hợp Đồng Đóng Băng GĐ4** | `git diff --name-only 48fa039..HEAD -- proto/v1 server/migrations Cargo.toml Cargo.lock server/*/Cargo.toml core-sdk/Cargo.toml client/pubspec.*` | **PASS (`0` tệp thay đổi)** |
| **Dependency, 400-Line, `0` OpenSSL, NSE & `unsafe` Gate** | `powershell -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1` | **PASS (`0 violations`)** — `0` `openssl`/`openssl-sys`, `unsafe` khóa cứng đúng 2 tệp `fts_vi.rs` & `encrypted_vfs.rs`, `0` SQLite/WAL trong iOS NSE, `100%` tệp mã nguồn `<= 400` dòng, `CR = 0`. |
| **Định dạng Chuẩn Toàn Workspace** | `cargo fmt --all -- --check` | **PASS (`exit code 0`, `0` khác biệt)** |
| **SAST Clippy (`complexity <= 15`, `lines <= 60`)** | `SQLX_OFFLINE=true cargo clippy -j 1 -p chat-gateway --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS (`0` cảnh báo, `0` lỗi trên toàn bộ lib, bins & tests)** |

### 4.2. Bộ Kiểm Thử Abuse-Case Động Trên PostgreSQL 18 Thực Tế (`phase4_appsec_abuse_test.rs`)

Tệp `server/gateway/tests/phase4_appsec_abuse_test.rs` (`360/360` dòng, `CR = 0`) đã được thực thi trực tiếp với `TEST_REQUIRE_LIVE_DB=1` trên PostgreSQL `18` (`127.0.0.1:15432`) và `UdpSocket` thật (`4/4` test functions bao phủ trọn `5/5` miền abuse-case), tự dọn sạch dữ liệu sau mỗi ca:

| Kịch bản Kiểm thử (`phase4_appsec_abuse_test`) | Mối đe dọa STRIDE & Chốt chặn kiểm chứng | Kết quả Live PG18 |
| :--- | :--- | :---: |
| `close_producer_bola_rejects_cross_peer_and_outsider_preserving_udp_live_pg18` | **Cross-Peer `CLOSE_PRODUCER` BOLA (`TM-24`)**: Phòng SFU bật `sframe_required = true`; cả người ngoài lẫn thành viên cùng phòng gửi `CLOSE_PRODUCER` lên stream của chủ sở hữu đều bị chặn `Forbidden` mà **không làm đứt luồng UDP SRTP**; chủ sở hữu đóng thành công phát `PRODUCER_CLOSED` và ngắt UDP tức thì. | **PASS** |
| `e2ee_prekey_forgery_exhaustion_blocks_and_sender_key_bola_rejected_live_pg18` | **E2EE PreKey / SenderKey Abuse (`TM-20`)**: Chặn chữ ký `Ed25519` giả mạo trên `Signed PreKey` (`400`), vượt lô `> 100` OPK (`400`), vượt trần kho `> 200` OPK chưa nhận (`429 QUOTA_EXCEEDED`), chặn `user_blocks` trên `GET .../prekey-bundle` (`403`), chặn non-member `POST/GET .../sender-keys` (`403`) và chặn hạ cấp gửi `TEXT` rõ trên WS trong phòng E2EE (`InvalidInput`). | **PASS** |
| `turn_ip_binding_ssrf_and_telemetry_pii_gcra_zero_pii_logs_live_pg18` | **`SEC-G2-L01` TURN IP-Binding/SSRF (`TM-09`, `TM-24`) + Zero-PII Telemetry & Log Hygiene (`TM-26`)**: `GET /api/v1/calls/ice-servers` cấp `<exp>:<uid>:<ip_hash_8hex>` không lộ IP thực, khớp IPv4 & mapped-IPv6, chặn IP giả mạo/sai salt/quá hạn/cắt `:ip_hash` và chặn toàn bộ SSRF RFC1918/loopback/`169.254.169.254`/CGNAT/ULA/`::ffff:*`; Telemetry từ chối `400` khi gửi `user_id`/`email`, cho phép đúng `12` lô/phút/thiết bị (`202`) rồi chặn lô thứ `13` (`429`), và xác minh log JSON `tracing` `0%` rò rỉ JWT, `TURN_SHARED_SECRET`, `TURN_IP_BINDING_SALT`, TURN `credential` hay IP thực. | **PASS** |
| `backup_aead_seal_and_open_file_reject_single_byte_tampering_and_truncation` | **`SEC-G2-L03` AEAD Backup Tamper (`TM-22`)**: Niêm phong tệp `150 KiB` (3 chunk `64 KiB`); lật 1 bit ở header AAD, ciphertext chunk 0, tag Poly1305 cuối, cắt cụt đuôi (kiểm tra cờ `is_final`) và sai passphrase đều bị từ chối *fail-closed* và **không để lại tệp giải mã dở dang**; bản nguyên vẹn mở khớp `100%` byte-for-byte. | **PASS** |

---

## 5. Kết Luận & Phán Quyết Kiểm Toán Giai Đoạn 4 (Vòng 1)

- **Nợ bảo mật chuyển tiếp (`SEC-G2-L01`, `SEC-G2-L02`, `SEC-G2-L03`)**: **`3/3 CLOSED (VERIFIED)`**.
- **Hạ tầng Server GĐ4 (Gateway, SFU, Sync-Engine, QUIC, Telemetry, AEAD Backup)**: Vượt qua `5/5` kịch bản kiểm thử xâm nhập Live PG18; cần bổ sung ràng buộc bắt buộc `CLUSTER_SHARED_SECRET` + chống replay (`SEC-G4-M02`) và chặn `body_text` rõ cho mọi loại tin nhắn trong phòng E2EE (`SEC-G4-L01`).
- **Tầng tích hợp Client `core-sdk` (`phase4_*` & `backup_transfer`)**: Cần khắc phục bắt buộc **`SEC-G4-H01`** (khóa `SFrame` & `Safety Number` thật) và **`SEC-G4-H02`** (chống Path Traversal `session_id` LAN QR & kẹp biên `Argon2id` `.bak`), cùng **`SEC-G4-M01`** (`Argon2id` cho passphrase mở DB & bỏ fallback đường dẫn khóa NSE spool).

**Phán quyết chính thức Vòng 1**: **`[SECURITY FAIL - CẦN KHẮC PHỤC]`** *(Chuyển danh mục `SEC-G4-H01..H02`, `SEC-G4-M01..M02`, `SEC-G4-L01` cho nhóm phát triển khắc phục trước khi thực hiện Tái kiểm toán Vòng 2)*.
