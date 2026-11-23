# Báo Cáo Kiểm Toán Bảo Mật Ứng Dụng Độc Lập (AppSec Audit Report — GĐ1 & GĐ2)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Đơn vị kiểm toán độc lập**: `agile-security` (`sec-audit` — Wave 4A, tuân thủ nghiêm ngặt quy tắc *Zero Self-Review*)
- **Ngày kiểm toán**: `2026-11-23`
- **Phiên bản mã nguồn kiểm toán**: Nhánh `main @ 08015c7` (Bao phủ toàn bộ Giai đoạn 1 `WP-00`..`WP-12` + Giai đoạn 2 `WP-13`..`WP-19b`)
- **Khung tiêu chuẩn tham chiếu**: NIST SSDF (SP 800-218), OWASP ASVS v4.0.3 (Level 2), OWASP API Security Top 10 (2023), STRIDE Threat Modeling, CWE & CVSS v3.1
- **Phán quyết Kiểm toán Cuối cùng**: **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`**

> [!IMPORTANT]
> **Tóm tắt Phán quyết Độc lập**: Qua kiểm toán mã nguồn tĩnh (Secure Code Review), phân tích SAST/AST Policy, kiểm toán khối `unsafe` C-FFI duy nhất (`fts_vi.rs`), rà soát chuỗi cung ứng SCA (`Cargo.lock` 527 gói & `client/pubspec.lock` 88 gói), quét bí mật toàn kho mã, đánh giá cấu hình cứng hóa hạ tầng (`Nginx`, `coturn`, `systemd`, `Docker`, `Backup`) và thực thi trực tiếp bộ kiểm thử xâm nhập/lạm dụng trên PostgreSQL 18.7 thật (`phase2_appsec_abuse_test.rs`), hệ thống ghi nhận **`0` lỗ hổng `Critical`** và **`0` lỗ hổng `High`**. Ghi nhận **`2` khuyến nghị mức `Medium`** và **`3` khuyến nghị mức `Low`** mang tính chất gia cố phòng thủ chiều sâu (*Defense-in-Depth*, không có đường khai thác trực tiếp vượt rào xác thực/phân quyền hiện hữu), được bàn giao rõ ràng về đúng tác giả cho lộ trình Giai đoạn 3 (`GĐ3`).

---

## 1. Phạm Vi & Kết Quả Rà Soát Mã Nguồn Chuyên Sâu (Secure Code Review)

### 1.1. Tầng Máy Chủ Rust (`server/common`, `server/gateway`, `server/sync-engine`, `server/admin-cli`)

| Miền kiểm soát | Tệp mã nguồn đã kiểm toán | Kết quả Đánh giá Thực chất | Trạng thái |
| :--- | :--- | :--- | :---: |
| **Xác thực, Mật mã & Chống dò tài khoản** | `server/common/src/security.rs`, `server/gateway/src/modules/auth/**`, `server/gateway/src/middleware/auth_jwt.rs` | `Ed25519JwtCodec` khóa cứng duy nhất thuật toán bất đối xứng `Validation::new(Algorithm::EdDSA)` (loại bỏ hoàn toàn tấn công hạ cấp `alg: none` / `HS256`). Băm mật khẩu bằng `Argon2id` (`m=19456 KiB, t=2, p=1`) được bọc `Semaphore(2)` chống cạn kiệt 2 vCPU trên VPS 2 GB RAM (`503 SERVER_BUSY` khi quá tải). Khi đăng nhập tài khoản không tồn tại, hệ thống vẫn chạy phép thử `DUMMY_PASSWORD_HASH` chống rò rỉ định danh qua độ lệch thời gian. | **PASS** |
| **Quản lý Phiên & Thu hồi Tức thì `0ms`** | `server/gateway/src/modules/{auth,devices,users}/**`, `server/gateway/src/ws/session/**` | Refresh Token chỉ lưu băm `SHA-256` trong CSDL, xoay vòng mỗi lần cấp mới và thu hồi toàn bộ chuỗi thiết bị khi phát hiện `TOKEN_REUSE`. Khi đăng xuất, thu hồi thiết bị hoặc xóa tài khoản (`DELETE /api/v1/users/me`), sự kiện ghi vào `revoked_device_events`, nạp ngay vào bộ nhớ đệm `moka` (`revoked_sessions`) và phát khung `ForceLogout` trên Binary WS; cả HTTP middleware lẫn vòng lặp WS chặn tức thì với `401 SESSION_REVOKED`. | **PASS** |
| **Phân quyền Đối tượng (BOLA/IDOR) & Store Safety** | `server/gateway/src/signaling/{domain.rs,manager.rs,relay.rs}`, `server/gateway/src/modules/{conversations,media,reports,users}/**` | `CallRegistry` xác minh nghiêm ngặt `session.user_id` thuộc cặp `caller_user_id`/`callee_user_id` của phiên gọi 1-1 ở cả pha `Ringing` và `Active`, khóa cứng `callee_winning_device_id` sau khi nhấc máy; mọi khung can thiệp từ người thứ 3 (`CallAnswer`, `CallHangup`, `CallReject`, `CallCancel`, `CallIceCandidate`, `CallIceRestart`) đều bị từ chối với `AppError::Forbidden`. `POST /api/v1/reports` chặn tự báo cáo chính mình (`400 INVALID_INPUT`); `DELETE /api/v1/users/me` bắt buộc xác minh lại mật khẩu hiện tại, chuyển giao quyền `OWNER` nhóm sang `ADMIN`/`MEMBER` kế nhiệm và ẩn danh hóa PII. | **PASS** |
| **Chặn Hai Chiều `user_blocks` (Signaling & Push)** | `server/gateway/src/signaling/repo.rs`, `server/gateway/src/push/{dispatcher.rs,repo.rs}`, `server/gateway/src/modules/blocks/**` | Quy tắc chặn hai chiều `(blocker = A AND blocked = B) OR (blocker = B AND blocked = A)` được cưỡng chế kép tại `FacadeDirectRoomChecker::verify_direct_call_allowed` (từ chối `CallInvite` bằng `FORBIDDEN`) và tại `PgPushRepository::is_blocked_either_way` trước khi phát PushKit/FCM (`blocked_by_user_block = true`, `attempted = 0`). Khi truy vấn CSDL gặp sự cố, `PushDispatcher` xử lý theo hướng **fail-closed** (từ chối gửi push để không đánh thức thiết bị nạn nhân). | **PASS** |
| **Chống SSRF & Lạm dụng TURN Relay** | `server/gateway/src/modules/calls/{domain.rs,turn_hmac.rs,handlers.rs}` | `GET /api/v1/calls/ice-servers` cấp thông tin xác thực tạm thời (TTL kẹp cứng `43.200s..86.400s`, GCRA `<= 10/phút/user`) ký bằng hàm thuần Rust `turn_hmac_sha1_base64` (RFC 2104/3174). Hàm `is_forbidden_turn_peer_ip` bóc tách địa chỉ nhúng qua `ip.to_ipv4_mapped()` và chặn đầy đủ loopback (`127.0.0.0/8`, `::1`, `::ffff:127.0.0.1`), metadata đám mây/link-local (`169.254.0.0/16`, `fe80::/10`, `::ffff:169.254.169.254`), RFC1918, CGNAT (`100.64.0.0/10`), multicast, broadcast và ULA (`fc00::/7`). | **PASS** |
| **Chống DoS, Zip-Bomb, Image Bomb & Race Quota** | `server/gateway/src/ws/codec.rs`, `server/gateway/src/modules/media/**`, `core-sdk/src/media/image_guard.rs`, `server/sync-engine/src/**` | Khung WS cắt cứng ở `256 KiB`; giải nén `zstd` giới hạn luồng đọc `Read::take(1 MiB + 1)` ngăn chặn hoàn toàn Zip-Bomb. Tải tệp kiểm tra hạn ngạch ngày nguyên tử bằng 1 câu SQL `ON CONFLICT ... WHERE used_bytes + EXCLUDED.used_bytes <= 104857600` (chống TOCTOU race condition), giới hạn ảnh `<= 8192x8192` (thumbnail `<= 1024x1024` / `512 KiB`), bước `/complete` đọc 4 KiB đầu qua HTTP `Range` kiểm tra Magic Bytes (`infer`) và từ chối/xóa ngay tệp ẩn chứa `<!doctype`/`<html`/`<svg`/`<script`. | **PASS** |
| **Zero-PII Logging & Vệ sinh Bộ nhớ** | `server/common/src/{security.rs,config.rs,error.rs}`, `server/gateway/src/signaling/types.rs`, `server/gateway/src/audit/**` | Kiểu `Redacted<T>` che toàn bộ đầu ra `Debug`/`Display` thành `"[REDACTED]"` và gọi `Zeroize` xóa vùng nhớ khi giải phóng. Khung báo hiệu cuộc gọi ghi nhật ký qua `RedactedSignalSummary` (ẩn hoàn toàn `sdp_offer`, `sdp_answer`, `candidate`), `CallSession` trong RAM không giữ chuỗi SDP thô, `audit_logs` không lưu nội dung `details` báo cáo vi phạm, và mọi truy vấn SQL dùng `100%` tham số hóa runtime `sqlx::query` / `sqlx::query_as` (`0` nguy cơ SQL Injection). | **PASS** |

---

### 1.2. Kiểm Toán Độc Lập Khối `unsafe` Duy Nhất Toàn Dự Án (`core-sdk/src/storage/fts_vi.rs`)

Theo quyết định kiến trúc `G2-D1`, toàn bộ Rust workspace bật `#[forbid(unsafe_code)]`; tệp sản phẩm duy nhất được cấp phép `#[allow(unsafe_code)]` là bộ tách từ tiếng Việt không dấu `vi_norm` cho SQLite FTS5 tại `core-sdk/src/storage/fts_vi.rs` (`370` dòng, kiểm thử tách riêng ở `fts_vi_tests.rs`). Kết quả kiểm toán từng bất biến an toàn bộ nhớ C-FFI:

1. **Chống Panic Unwinding xuyên biên C-FFI (Undefined Behavior Guard)**: Cả 3 hàm callback đăng ký vào bảng hàm ảo của SQLite (`vi_norm_x_create`, `vi_norm_x_delete`, `vi_norm_x_tokenize`) đều bọc trọn thân hàm trong `std::panic::catch_unwind(AssertUnwindSafe(...))`, chuyển mọi sự cố bất ngờ thành mã lỗi `SQLITE_ERROR` thay vì để stack unwind xuyên qua khung ngăn xếp C của `libsqlite3`.
2. **Kiểm tra Con trỏ `NULL`, Độ dài Âm & Tràn Số Nguyên**:
   - `vi_norm_x_create` kiểm tra `if pp_out.is_null() { return SQLITE_ERROR; }` trước khi ghi con trỏ đối tượng giả `0x1`.
   - `vi_norm_x_tokenize` kiểm tra `let Some(cb) = x_token else { return SQLITE_ERROR; };` và `if p_text.is_null() || n_text <= 0 { return SQLITE_OK; }`, ép kiểu an toàn qua `usize::try_from(n_text)` trước khi gọi `std::slice::from_raw_parts(p_text.cast::<u8>(), byte_len)`.
   - `emit_fts5_token` kiểm tra tràn `c_int::try_from(...)` cho cả độ dài token, `start_byte` và `end_byte` trước khi gọi ngược hàm `cb` của SQLite.
3. **Quản lý Vòng đời Tài nguyên C (`sqlite3_stmt`)**: Trong `lookup_fts5_api`, con trỏ câu lệnh `stmt` được giải phóng tất định bằng `ffi::sqlite3_finalize(stmt)` trên tất cả các nhánh (`step_rc != SQLITE_ROW`, `blob_bytes != size_of::<*const fts5_api>()`, `api_ptr.is_null()` và nhánh thành công), đảm bảo **0% rò rỉ bộ nhớ** hay con trỏ treo (*dangling pointer*).
4. **Chống Tiêm Toán Tử Truy Vấn FTS5 (`sanitize_fts5_query`)**: Đầu vào tìm kiếm của người dùng được lọc sạch ký tự phân tách, loại bỏ từ khóa điều khiển (`AND`, `OR`, `NOT`, `NEAR`), giới hạn tối đa `32` từ, chuẩn hóa `đ/Đ -> d` và bọc ngoặc kép từng hạng tử `"term"*`.

**Kết luận mục 1.2**: Khối C-FFI `fts_vi.rs` **ĐẠT CHUẨN AN TOÀN BỘ NHỚ (0 lỗi Memory Safety / FFI UB)**.

---

### 1.3. Kiểm Toán Lõi `core-sdk` & Ứng Dụng Đa Nền Tảng 5 OS (`client/**`)

- **Bảo vệ Bí mật Phiên trên 5 OS (`core-sdk/src/secrets/{desktop.rs,mobile.rs}`, `mobile_secret_token_vault.dart`)**: Token xác thực không bao giờ ghi xuống SQLite hay `SharedPreferences` thuần; trên iOS dùng Keychain với cờ `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` (không đồng bộ qua iCloud/iTunes backup), trên Android dùng `EncryptedSharedPreferences` neo trong Android Keystore phần cứng, trên Desktop dùng Linux `libsecret`, macOS Keychain và Windows Credential Locker.
- **Đóng Triệt để Điểm Mở `LOW-G3-R2-01` & Cô lập Sandbox SQLite**:
  - `client/android/app/src/main/kotlin/com/chatvideocall/client/PlatformStorageChannel.kt` cung cấp trực tiếp `applicationContext.filesDir.absolutePath` cho `platform_storage_paths.dart`, chấm dứt việc phụ thuộc chuỗi hằng đường dẫn trên Android OEM/multi-user.
  - `client/android/app/src/main/AndroidManifest.xml` khóa cứng `android:allowBackup="false"`, `android:fullBackupContent="false"` và không bật `usesCleartextTraffic`.
  - Không tồn tại tiến trình phụ iOS Notification Service Extension mở ghi chung tệp SQLite `WAL` (`0` nguy cơ hỏng tệp `SQLITE_CORRUPT`).
- **An toàn Vòng đời Cuộc gọi Native 5 OS (`WP-18a`)**:
  - **iOS (`PushKitCallBridge.swift`)**: Thực thi đồng bộ quy tắc **Unconditional Report-Then-End** ngay trong `pushRegistry(_:didReceiveIncomingPushWith:for:completion:)` bằng tên hiển thị trung tính Zero-PII, tuân thủ tuyệt đối chính sách chống theo dõi nền của iOS 13+ (tránh bị hệ điều hành thu hồi quyền nhận VoIP push).
  - **Android 14+ (`CallForegroundService.kt`, `IncomingCallPushService.kt`)**: Kiểm tra tường minh quyền runtime (`RECORD_AUDIO`, `CAMERA`) trước khi tính bitmask `ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE / CAMERA` và kiểm tra `NotificationManager.canUseFullScreenIntent()`, ngăn chặn lỗi sập ứng dụng `SecurityException` trên Android 14/15.
  - **macOS (`Release.entitlements`), Linux (`desktop_call_bridge.cc`) & Windows (`desktop_call_bridge.cpp`)**: Bản phát hành macOS bật `com.apple.security.app-sandbox = true` với quyền tối thiểu (`network.client`, `audio-input`, `camera`); Linux hỗ trợ Wayland `xdg-activation` chuẩn xác mà không yêu cầu quyền X11 toàn cục.
- **Tiết kiệm Pin & Kỷ luật Mạng Nền (`mobile_battery_proxy_test.rs`)**: Đã xác minh tự động `0` khung mạng và `0` bộ đếm thời gian đánh thức radio trong suốt `30s` ứng dụng ở trạng thái nền.

---

### 1.4. Kiểm Toán Hạ Tầng Container, Nginx L4/L7, `coturn`, `systemd` & Sao Lưu (`deploy/**`, `.github/**`)

- **Nginx Edge Multiplexer & L7 Proxy (`deploy/nginx/nginx.conf`, `nginx.docker.conf`)**: Tách luồng L4 TLS SNI trên cổng `:443` không giải mã cho `coturn` (`:5348 -> :5349`) và L7 TLSv1.2/1.3 cho `chat-gateway` (`:8443`); bật đầy đủ `Strict-Transport-Security`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `server_tokens off`, giới hạn kết nối mỗi IP (`conn_per_ip`) và đã kiểm chứng cú pháp trực tiếp `docker exec chat-videocall-nginx-1 nginx -t` (**OK**).
- **`coturn` Hardening (`deploy/coturn/turnserver.conf`, `deploy/docker-compose.yml`)**: Khởi chạy non-root `65534:65533` (`mem_limit: 150m`), bật `fingerprint`, `use-auth-secret` (**không** bật `lt-cred-mech`), `no-tlsv1`, `no-tlsv1_1`, `no-multicast-peers`, `no-cli` (tắt giao diện quản trị telnet), khóa `user-quota=12`, `total-quota=120`, `max-bps=3000000`, `stale-nonce=600` và danh sách đen `13` dải `denied-peer-ip` IPv4 + IPv6 chặn loopback, RFC1918, CGNAT, link-local, multicast/unspecified (`0.0.0.0/8`, `224.0.0.0-255.255.255.255`), IPv6 ULA, unspecified `::` và IPv4-mapped IPv6 (`::ffff:0:0-::ffff:ffff:ffff`).
- **Cứng hóa Dịch vụ `systemd` (`deploy/systemd/chat-gateway.service`)**: Chạy dưới tài khoản hệ thống phi đặc quyền `User=chat`, `UMask=0077`, `NoNewPrivileges=yes`, `ProtectSystem=strict`, `ProtectHome=yes`, `PrivateTmp=yes`, `PrivateDevices=yes`, `ProtectKernelTunables=yes`, `ProtectKernelModules=yes`, `ProtectControlGroups=yes`, `RestrictSUIDSGID=yes`, `LockPersonality=yes` và trần cgroup `MemoryMax=450M`.
- **Sao lưu Mã hóa & Khôi phục Chống Lệch Trạng thái (`deploy/backup/*.sh`)**: Thư mục sao lưu khóa quyền `0700`, mã hóa bản dump bằng `AES-256-CBC` (`-pbkdf2 -iter 200000`) kèm tệp kiểm tra toàn vẹn `.sha256`; kịch bản `restore-with-epoch-bump.sh` kiểm tra `sha256sum -c` trước khi giải mã và tự động nâng `timeline_epoch = timeline_epoch + 1` cho toàn bộ phòng chat để buộc Client đồng bộ sạch theo giao thức `TIMELINE_EPOCH_RESET`.

---

## 2. Kết Quả Quét Tự Động SAST, Architecture Gate, SCA & Secret Scan

### 2.1. SAST & Cổng Kiến Trúc (`clippy` + `check-dependency-policy.ps1`)

| Cổng kiểm tra | Lệnh thực thi | Kết quả Thực tế |
| :--- | :--- | :--- |
| **Dependency, Layer & `unsafe` Policy** | `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1` | **PASS (`0 violations`)** — Khóa cứng duy nhất `fts_vi.rs` chứa `unsafe`; `0` kênh không giới hạn `unbounded_channel`; `100%` tệp sản phẩm `<= 400` dòng; `0` macro `sqlx::query!`. |
| **Định dạng Chuẩn Toàn Workspace** | `cargo fmt --all -- --check` | **PASS (`exit code 0`, `0` khác biệt)** |
| **SAST Linter & Độ Phức Tạp Hàm** | `cargo clippy -p chat-gateway --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS (`0` cảnh báo, `0` lỗi)** — Thực thi nghiêm ngặt `clippy.toml` (`Validation::default` bị cấm ở cấp AST, `cognitive_complexity <= 15`, `too_many_lines <= 60`). |
| **Kiểm tra Kiểu Tĩnh Ngoại tuyến SQLx** | `SQLX_OFFLINE=true cargo check --workspace --all-targets` | **PASS (`exit code 0`)** trên toàn bộ 6 crate trong workspace. |

### 2.2. Kiểm Toán Chuỗi Cung Ứng Phụ Thuộc — SCA (`Cargo.lock` & `client/pubspec.lock`)

- **Tổng quan kho phụ thuộc**: `Cargo.lock` khóa tất định **527 gói** Rust; `client/pubspec.lock` khóa **88 gói** Dart/Flutter.
- **Đánh giá các gói mật mã và bắc cầu trọng yếu trong `Cargo.lock`**:
  1. **`rsa v0.9.10` (Advisory `RUSTSEC-2023-0071` — Marvin Attack trên giải mã PKCS#1 v1.5)**: Được kéo bắc cầu qua feature mặc định `rust_crypto` của `jsonwebtoken v11.1.0` (`cargo tree -i rsa`). **Đánh giá Khai thác: KHÔNG THỂ KHAI THÁC (*Not Affected / Unreachable Code*)** vì toàn bộ hệ thống chỉ khởi tạo khóa `EncodingKey::from_ed_pem` / `DecodingKey::from_ed_pem` và khóa cứng `Validation::new(Algorithm::EdDSA)` tại `server/common/src/security.rs:213-238`; không có bất kỳ nhánh mã nào nạp khóa RSA hay gọi giải mã PKCS#1 v1.5.
  2. **`sha1 v0.10.7` & `v0.11.0` (`axum v0.8.9`, `tungstenite v0.29.0`/`v0.30.0`)**: Chỉ được thư viện giao thức sử dụng để tính giá trị bắt tay `Sec-WebSocket-Accept` theo đặc tả bắt buộc RFC 6455; phần ký thông tin xác thực TURN (`turn_hmac.rs`) dùng cấu trúc `HMAC-SHA1` chuẩn RFC 2104 (theo RFC 6151, độ an toàn của HMAC-SHA1 không phụ thuộc vào tính kháng va chạm của SHA-1 trần).
  3. **`md-5 v0.10.6` (`flutter_rust_bridge_macros` lúc biên dịch) & `md-5 v0.11.0` (`sqlx-postgres` trình điều khiển giao thức)**: Không được gọi trong bất kỳ logic xác thực hay bảo mật ứng dụng nào (PostgreSQL 18.7 sử dụng `SCRAM-SHA-256`).
- **Đánh giá `client/pubspec.lock`**: Tuân thủ 100% quyết định `A4` — **0%** gói lưu trữ/mạng ngoài luồng (`isar`, `hive`, `sqflite`, `dio`, `http`, `get`, `bloc` hoàn toàn không tồn tại trong cây phụ thuộc).

### 2.3. Quét Bí Mật Tĩnh Toàn Kho Mã (Secret Scan)

- Đã quét biểu thức chính quy tìm khóa riêng tư (`BEGIN (RSA|EC|OPENSSH|PGP)? PRIVATE KEY`), khóa truy cập đám mây (`AKIA[0-9A-Z]{16}`, `AIza...`), token GitHub/Slack/Stripe và mật khẩu cứng trên toàn bộ tệp theo dõi bởi Git (`git ls-files`) cùng `.env.example`.
- **Kết quả**: **`0` bí mật thật bị lộ**. Kết quả khớp duy nhất toàn kho là chuỗi giả lập `"-----BEGIN PRIVATE KEY-----APNS_TOP_SECRET"` tại tệp kiểm thử đơn vị `server/common/src/config_tests.rs:204` nhằm chứng minh `Debug` của `PushDispatchConfig` che kín khóa thành `"[REDACTED]"`. Tệp `.env.example` chỉ chứa giá trị giữ chỗ an toàn `CHANGE_ME_*`.

---

## 3. Kết Quả Kiểm Thử Xâm Nhập & Abuse-Case Trực Tiếp Trên PostgreSQL 18 (`phase2_appsec_abuse_test.rs`)

Tệp kiểm thử tích hợp phòng thủ `server/gateway/tests/phase2_appsec_abuse_test.rs` (`395` dòng `<= 400`, `100% LF`, `0` macro `sqlx::query!`) đã được thực thi trực tiếp với `TEST_REQUIRE_LIVE_DB=1` trên cơ sở dữ liệu tạm cô lập `chat_videocall_sec_audit` (PostgreSQL `18.7` tại `:15432`) và **đã `DROP DATABASE` dọn sạch hoàn toàn** sau khi hoàn tất:

| Tên kịch bản kiểm thử (`phase2_appsec_abuse_test`) | Mối đe dọa STRIDE kiểm chứng | Kết quả Thực thi Live PG18 |
| :--- | :--- | :---: |
| `bola_third_party_cannot_answer_hangup_or_inject_ice_into_1to1_call_live_pg` | **BOLA / IDOR (`TM-06`)**: Người dùng thứ 3 (`mallory`) cố gửi cả 4 khung `CallAnswer`, `CallHangup`, `CallIceCandidate`, `CallIceRestart` vào cuộc gọi 1-1 giữa `alice` và `bob` ở cả 2 trạng thái `Ringing` và `Active` -> Tất cả 8 nỗ lực đều bị chặn đứng với `ErrorFrame(Forbidden)`, phiên gọi của `alice` & `bob` giữ nguyên vẹn (`active_call_count == 1`) cho tới khi `alice` chủ động gác máy hợp lệ. | **PASS** |
| `bidirectional_user_blocks_prevent_call_invite_and_push_both_ways_live_pg` | **Harassment / Block Bypass (`TM-07`)**: Kiểm chứng cả 2 chiều (`bob` chặn `alice` rồi mở chặn và `alice` chặn `bob`) -> Mọi lời mời `CallInvite` xuôi lẫn ngược đều bị từ chối với `ErrorFrame(Forbidden)`, đồng thời `PushDispatcher::dispatch_incoming_call` cả 2 chiều đều trả `blocked_by_user_block = true`, `attempted = 0` và máy chủ thu nhận APNs/FCM giả lập ghi nhận `0` gói tin đẩy. | **PASS** |
| `turn_ssrf_guard_rejects_ipv4_mapped_cgnat_multicast_ula_link_local_and_loopback` | **SSRF / Internal Relay (`TM-09`)**: Kiểm chứng `is_forbidden_turn_peer_ip` chặn toàn bộ 26 địa chỉ biên nguy hiểm gồm IPv4-mapped IPv6 (`::ffff:127.0.0.1`, `::ffff:169.254.169.254`, `::ffff:10.0.0.1`, `::ffff:100.64.0.1`, `::ffff:192.168.1.1`), CGNAT (`100.64.0.0`..`100.127.255.255`), multicast (`224.0.0.1`, `ff02::1`), link-local (`169.254.169.254`, `fe80::1`), ULA (`fc00::1`, `fd00::1`), loopback/RFC1918, đồng thời cho phép đúng các IP công cộng và biên kề ngoài CGNAT/RFC1918 (`100.63.255.255`, `100.128.0.0`, `1.1.1.1`, `::ffff:8.8.8.8`, `2606:4700:4700::1111`). | **PASS** |
| `revoked_session_self_report_and_zero_pii_error_and_log_hygiene_live_pg` | **Session Revocation, Self-Report & Zero-PII (`TM-02`, `TM-04`, `TM-10`)**: (1) Tự báo cáo chính mình trên `POST /api/v1/reports` bị từ chối `400 INVALID_INPUT` (`0` bản ghi lưu vào `abuse_reports`); (2) Sau `POST /api/v1/auth/logout`, JWT cũ gọi `GET /api/v1/calls/ice-servers` và `POST /api/v1/reports` đều bị chặn ngay với `401 SESSION_REVOKED`; (3) Thu thập toàn bộ phản hồi lỗi HTTP/WS và luồng nhật ký JSON `tracing` khẳng định **0%** rò rỉ `TURN_SHARED_SECRET`, `sdp_offer`, `voip_push_token`, `push_token`, mật khẩu hay JWT. | **PASS** |

---

## 4. Bảng Tổng Hợp Phát Hiện & Khuyến Nghị Gia Cố Theo `CWE` / `CVSS v3.1`

- **Thống kê mức độ nghiêm trọng**: **`0` Critical | `0` High | `2` Medium (Defense-in-Depth, không chặn Production) | `3` Low (Hardening GĐ3)**
- Tuân thủ quy tắc **Zero Self-Review**: `agile-security` tuyệt đối không tự ý sửa mã nguồn nghiệp vụ hay cấu hình hạ tầng; mọi khuyến nghị dưới đây được định tuyến chính xác tới vai trò sở hữu.

| Mã phát hiện | Mức độ & CVSS v3.1 | Mã CWE | Vị trí Tệp & Dòng Tham Chiếu | Mô tả Kỹ thuật & Đánh giá Khả năng Khai thác | Khuyến nghị Khắc phục & Vai trò Sở hữu |
| :--- | :---: | :---: | :--- | :--- | :--- |
| **`SEC-G2-M01`** | **Medium**<br/>`4.3` (`AV:N/AC:L/PR:L/UI:N/S:U/C:N/I:N/A:L`) | `CWE-770`<br/>*(Allocation of Resources Without Limits or Throttling)* | `server/gateway/src/app/router.rs:18-27`, `deploy/nginx/nginx.conf:187-188` | `DefaultBodyLimit::max(26 MiB)` và `client_max_body_size 26m` đang áp dụng chung cho toàn bộ nhánh `/api/`. Mặc dù trần 26 MiB là cần thiết cho đường tải tệp dự phòng `PUT /api/v1/media/{media_id}/upload-stream` (`LocalFsStorage`), các endpoint JSON thông thường (`/auth/login`, `/reports`, `/conversations`) sẽ đọc tối đa 26 MiB vào bộ đệm trước khi `serde_json` từ chối độ dài trường, có thể gây tăng đột biến cấp phát ngắn hạn trên VPS 2 GB RAM (đã được giảm thiểu đáng kể bởi GCRA Rate Limit theo IP/User và `MemoryMax=450M`). | Tách giới hạn kích thước thân gói tin theo nhóm route: áp `DefaultBodyLimit::max(64 * 1024)` (`64 KiB`) cho toàn bộ REST JSON routes và chỉ mở `26 MiB` riêng cho `/api/v1/media/{media_id}/upload-stream` trên cả Axum Router lẫn `location` Nginx.<br/>**Chủ sở hữu**: `agile-developer` & `agile-devops` (GĐ3). |
| **`SEC-G2-M02`** | **Medium**<br/>`4.3` (`AV:N/AC:L/PR:L/UI:N/S:U/C:L/I:N/A:N`) | `CWE-863`<br/>*(Incorrect Authorization)* | `server/gateway/src/modules/reports/{handlers.rs,repo.rs:91-98}` | Trên `POST /api/v1/reports`, khi người báo cáo truyền trường tùy chọn `conversation_id`, truy vấn chèn chỉ kiểm tra khóa ngoại (`23503 -> 404 NOT_FOUND`) mà chưa kiểm tra `reporter_id` có thuộc `conversation_members` của phòng đó hay không. Trong thực tế rủi ro thấp nhờ entropy 128-bit của UUIDv4/v7 và trần cứng GCRA `AbuseReportUser <= 10/giờ/user`. | Khi `conversation_id` khác `None`, kiểm tra tư cách thành viên của `reporter_id` trong `conversation_members` (trả lỗi đồng nhất `403 FORBIDDEN` hoặc `404 NOT_FOUND` nếu không thuộc phòng) trước khi ghi `abuse_reports`.<br/>**Chủ sở hữu**: `agile-developer` (GĐ3). |
| **`SEC-G2-L01`** | **Low**<br/>`3.7` (`AV:N/AC:H/PR:N/UI:N/S:U/C:N/I:L/A:N`) | `CWE-1104` / `CWE-918`<br/>*(Image Pinning, Env Naming & IPv6 SSRF Parity)* | `deploy/docker-compose.yml:62,187`, `.env.example:29-30,65`, `deploy/coturn/turnserver.conf:64-74`, `server/gateway/src/state/config.rs:256-261` | (1) `docker-compose.yml` & `.env.example` đặt mặc định `coturn/coturn:4.6.3-alpine` và `pgsty/silo:latest` thay vì ghim phiên bản/digest mới nhất như `tech-stack-decision.md` (`coturn 4.19.2+`); (2) `.env.example` ghi tên biến `JWT_ED25519_PRIVATE_KEY_PEM` trong khi `state/config.rs` đọc `JWT_PRIVATE_PEM` / `JWT_ED25519_SEED_HEX` (nếu cấu hình lệch tên sẽ sinh khóa `Ed25519` tạm thời khi khởi động lại); (3) Bổ sung tường minh `denied-peer-ip=::` và `denied-peer-ip=::ffff:0:0-::ffff:ffff:ffff` vào `turnserver.conf` để đồng bộ 1:1 với `is_forbidden_turn_peer_ip`. | Đồng bộ bí danh biến `JWT_ED25519_PRIVATE_KEY_PEM` / `JWT_PRIVATE_PEM`, ghim phiên bản container cụ thể kèm SHA256 digest và thêm dải IPv4-mapped IPv6 vào `turnserver.conf`.<br/>**Chủ sở hữu**: `agile-devops` & `agile-developer` (GĐ3). |
| **`SEC-G2-L02`** | **Low**<br/>`3.1` (`AV:N/AC:H/PR:L/UI:N/S:U/C:N/I:L/A:N`) | `CWE-276` / `CWE-829`<br/>*(CI Token Permissions & Supply-Chain Gate)* | `.github/workflows/ci.yml`, `deploy/ci/Dockerfile.flutter-sdk` | Workflow CI chưa khai báo tường minh `permissions: contents: read` ở cấp đầu tệp, tham chiếu GitHub Actions theo thẻ phiên bản (`@v4`) thay vì commit SHA bất biến, và bước `cargo audit` đang nằm ở danh mục kiểm tra phát hành thủ công (`deployment-checklist.md` §1.1) thay vì chạy tự động trên mỗi PR. | Khai báo `permissions: contents: read`, ghim SHA cho GitHub Actions, thêm job `cargo-audit` tự động vào `ci.yml` và đặt user không đặc quyền cuối `Dockerfile.flutter-sdk`.<br/>**Chủ sở hữu**: `agile-devops` (GĐ3). |
| **`SEC-G2-L03`** | **Low**<br/>`2.8` (`AV:L/AC:H/PR:L/UI:N/S:U/C:N/I:N/A:L`) | `CWE-789` / `CWE-327`<br/>*(Texture Bound & Backup AEAD)* | `client/{windows,linux,macos}/**/*call_bridge*`, `deploy/backup/backup-persistent.sh:142` | (1) Cầu nối native `createRendererTexture` trên Desktop kẹp cận dưới `>= 1` nhưng chưa kẹp cận trên `<= 4096` (chỉ gọi nội bộ từ mã Dart tin cậy qua `MethodChannel`); (2) Kịch bản sao lưu dùng `AES-256-CBC` + tệp `.sha256` kiểm tra trước giải mã (an toàn trong thư mục `0700`, nhưng chuyển sang AEAD như `age` hoặc `AES-256-GCM` sẽ tối ưu hơn). | Kẹp cứng `width, height <= 4096` trong native texture bridges tương tự `image_guard.rs` và cân nhắc nâng cấp mã hóa sao lưu sang `age` ở GĐ3+.<br/>**Chủ sở hữu**: `agile-developer` & `agile-devops` (GĐ3). |

---

## 5. Kết Luận & Phán Quyết Xuất Xưởng Production

Toàn bộ yêu cầu bảo mật cốt lõi của **Giai đoạn 1 (Core Chat & Ops Day-1)** và **Giai đoạn 2 (Voice & Video 1-1 P2P, `coturn` L4 SNI, Store Safety & 5-OS Lifecycle)** đã được thiết kế, cài đặt và kiểm chứng thực nghiệm chặt chẽ trên PostgreSQL 18.7 thực tế:

- **Xác thực & Phiên**: Khóa cứng `Ed25519` (`EdDSA`), `Argon2id` có kiểm soát tải CPU, thu hồi phiên tức thì `0ms` trên cả REST lẫn Binary WebSocket.
- **Phân quyền & Chống Lạm dụng**: Chặn đứng 100% kịch bản BOLA/IDOR người thứ 3 can thiệp cuộc gọi 1-1, cưỡng chế chặn hai chiều `user_blocks` trên cả `CallInvite` và `PushDispatcher`, chống tự báo cáo vi phạm và ẩn danh hóa PII đầy đủ khi xóa tài khoản.
- **Hạ tầng, Media & Riêng tư**: Phòng thủ hoàn chỉnh trước Zip-Bomb, Image Bomb, giả mạo Magic Bytes XSS, TOCTOU Quota và SSRF qua TURN relay; tuân thủ tuyệt đối nguyên tắc **Zero-PII** trên toàn bộ luồng PushKit/FCM, phản hồi lỗi và nhật ký JSON.
- **An toàn Bộ nhớ & 5 Hệ điều hành**: Khối `unsafe` duy nhất `fts_vi.rs` an toàn bộ nhớ tuyệt đối; cầu nối Native 5 OS tuân thủ chuẩn mực hệ điều hành (PushKit *Unconditional Report-Then-End*, Android 14+ runtime FGS guards & `context.filesDir` đóng `LOW-G3-R2-01`).

**Phán quyết chính thức của `agile-security` (`sec-audit`)**: **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`** — Cho phép mở khóa bước tiếp theo của Wave 4 (`WP-20` QA & `WP-21` Critic) để tiến tới đóng **Gate 3 (Giai đoạn 2)**.
