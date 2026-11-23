# Báo Cáo Kiểm Toán Bảo Mật Ứng Dụng Độc Lập (AppSec Audit Report — GĐ1, GĐ2 & GĐ3)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Đơn vị kiểm toán độc lập**: `agile-security` (`sec-audit-p3` — Wave 4 `WP-29`, thực thi Vòng 1 & Tái kiểm toán Vòng 2 tuân thủ nghiêm ngặt quy tắc *Zero Self-Review*)
- **Ngày kiểm toán**: `2026-11-24`
- **Phiên bản mã nguồn kiểm toán**: Nhánh `main @ 4d1da31` (Bao phủ GĐ1 `WP-00`..`WP-12`, GĐ2 `WP-13`..`WP-21`, GĐ3 `WP-22`..`WP-28f` và bản vá bảo mật GĐ3 `34f7357`)
- **Khung tiêu chuẩn tham chiếu**: NIST SSDF (SP 800-218), OWASP ASVS v4.0.3 (Level 2), OWASP API Security Top 10 (2023), STRIDE Threat Modeling (`security-design.md` v2.0), `ADR-009`, CWE & CVSS v3.1
- **Phán quyết Kiểm toán Giai đoạn 3 (Sau Tái Kiểm Toán Vòng 2)**: **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`**

> [!IMPORTANT]
> **Tóm tắt Điều hành Giai đoạn 3 (`WP-29` — Vòng 1 & Vòng 2)**:
> 1. **Đóng triệt để nợ bảo mật GĐ2**: Cả **`SEC-G2-M01`** (tách giới hạn HTTP body `64 KiB` JSON vs `26 MiB` độc quyền `PUT /api/v1/media/{id}/upload-stream` trên Axum lẫn Nginx), **`SEC-G2-M02`** (`POST /api/v1/reports` kiểm tra tư cách thành viên `conversation_members` + đối chiếu `messages.conversation_id`) và **`SEC-G2-L03` (Texture)** (kẹp cứng `1..=4096` trên 5/5 hồ `GpuTexturePool`) đã được xác minh **`CLOSED (VERIFIED)`**.
> 2. **Chu trình Phát hiện Vòng 1 → Khắc phục → Tái kiểm toán Vòng 2**: Tại Vòng 1 (`main @ 714815e`), `sec-audit-p3` phát hiện `2` lỗ hổng mức `High` (`SEC-G3-H01`, `SEC-G3-H02`), `1` `Medium` (`SEC-G3-M01`) và `2` `Low` (`SEC-G3-L01`, `SEC-G3-L02`) và ban hành `[SECURITY FAIL]`. Sau khi `agile-developer` khắc phục trên bản vá `34f7357` (`merge 4d1da31`), tái kiểm toán độc lập Vòng 2 xác nhận **toàn bộ `5/5` phát hiện GĐ3 đã được đóng tận gốc (`CLOSED (VERIFIED)`)** với **`0` lỗ hổng `Critical` / `High` / `Medium` / `Low` tồn đọng ở phạm vi GĐ3**, đủ điều kiện mở khóa `WP-30` (QA VPS 4 GB) và Gate 3 GĐ3.

---

## 1. Xác Minh Đóng Triệt Để Các Phát Hiện AppSec Giai Đoạn 2 (`SEC-G2-M01..M02`, `L01..L03`)

| Mã phát hiện GĐ2 | Mức độ gốc | Trạng thái tại GĐ3 | Bằng chứng Mã nguồn & Kiểm thử Thực nghiệm |
| :--- | :---: | :---: | :--- |
| **`SEC-G2-M01`** | **Medium** (`CWE-770`) | **`CLOSED (VERIFIED)`** | • **Axum (`server/gateway/src/app/router.rs:23-103`, `modules/media/handlers/mod.rs:75,92-94`)**: Toàn bộ router áp `DefaultBodyLimit::max(64 * 1024)` + middleware `enforce_route_body_limit` kiểm tra cả `Content-Length` lẫn `body().size_hint().lower()`, chỉ mở `26 MiB` độc quyền cho đúng phương thức `PUT /api/v1/media/<single_segment>/upload-stream`.<br/>• **Nginx (`deploy/nginx/nginx.conf:189-222`, `nginx.docker.conf:186-221`)**: `location /api/` khóa `client_max_body_size 64k;`, tách riêng regex `location ~ ^/api/v1/media/[^/]+/upload-stream$` với `client_max_body_size 26m; proxy_request_buffering off;`.<br/>• **Abuse Test**: Xác minh chặn `413` cho cả `Content-Length > 64 KiB` (`/sfu-token`, `/login`, `/reports`, `/conversations`), `Transfer-Encoding: chunked` `> 64 KiB` không có `Content-Length`, và giả mạo phương thức `POST .../upload-stream`. |
| **`SEC-G2-M02`** | **Medium** (`CWE-863`) | **`CLOSED (VERIFIED)`** | • **Repository (`server/gateway/src/modules/reports/repo.rs:73-143`)**: `PgReportsRepository::verify_report_scope` kiểm tra bắt buộc `(conversation_id, reporter_id)` trong `conversation_members`; khi truyền `message_id` thì đối chiếu `messages.conversation_id == cid`, trả lỗi đồng nhất `403 FORBIDDEN` chống dò UUID phòng.<br/>• **Abuse Test**: Kiểm chứng trên PG18 thật cả kịch bản người ngoài phòng lẫn kịch bản **ghép chéo `conversation_id` phòng kẻ tấn công với `message_id` phòng nạn nhân** đều bị chặn `403 FORBIDDEN` (`0` dòng lọt vào `abuse_reports`). |
| **`SEC-G2-L01`** | **Low** (`CWE-1104` / `CWE-918`) | **`CLOSED (2/3)` / `DEFERRED GĐ4 (1/3)`** | Đã đồng bộ bí danh `JWT_PRIVATE_PEM` / `JWT_ED25519_PRIVATE_KEY_PEM` tại `server/gateway/src/state/config_env.rs:135-137` và bổ sung `denied-peer-ip=::` + `::ffff:0:0-::ffff:ffff:ffff` trong `deploy/coturn/turnserver.conf`. Ghim SHA256 digest ảnh container phát hành giữ theo lộ trình GĐ4 (`agile-state.md` §4). |
| **`SEC-G2-L02`** | **Low** (`CWE-276` / `CWE-829`) | **`DEFERRED TO GĐ4`** | Khai báo `permissions: contents: read`, ghim commit SHA cho GitHub Actions và job `cargo-audit` tự động trong `.github/workflows/ci.yml` giữ sang GĐ4 Release Pipeline theo quyết định Gate 3 GĐ2 (`agile-state.md` §4). |
| **`SEC-G2-L03`** | **Low** (`CWE-789` / `CWE-327`) | **`CLOSED (Texture)` / `DEFERRED GĐ4 (Backup AEAD)`** | Toàn bộ **5/5 hệ điều hành** (`gpu_texture_pool.cpp`, `MacOsGpuTexturePool.swift`, `linux_gpu_texture_pool.cc`, `GpuTexturePool.kt`, `IosGpuTexturePool.swift`) kẹp cứng kích thước `1..=4096` bảo toàn tỷ lệ khung hình và khóa trần `64` textures đồng thời. Nâng cấp mã hóa sao lưu sang AEAD (`age`) giữ theo lộ trình GĐ4. |

---

## 2. Kết Quả Rà Soát Mã Nguồn Chuyên Sâu Giai Đoạn 3 (Secure Code Review)

### 2.1. Lõi `server/sfu-node` (`chat-sfu-node`) & Báo Hiệu Gateway (`server/gateway`)

| Hạng mục kiểm toán | Tệp mã nguồn đã kiểm toán | Kết quả Đánh giá Thực chất (Sau Vòng 2) | Trạng thái |
| :--- | :--- | :--- | :---: |
| **Safe Rust `100%`, `0` OpenSSL & Khóa Hợp đồng** | `server/sfu-node/{Cargo.toml,src/lib.rs}`, `Cargo.toml`, `Cargo.lock` | `server/sfu-node/src/lib.rs` bật `#![forbid(unsafe_code)]`; `0` crate ngoài mới; `0` `openssl`/`openssl-sys` trên toàn cây phụ thuộc; `0` sửa đổi trên `proto/v1/*.proto`, `server/migrations/*.sql`, `client/pubspec.yaml`. | **PASS** |
| **Zero-Decryption UDP RTP/SRTP & Chống Spoof UDP** | `server/sfu-node/src/router/{rtp_parser.rs,udp_forwarding.rs,udp_pool.rs,udp_routes.rs}` | `parse_rtp_packet_metadata` chỉ đọc header 12 byte (`RFC 3550`), CSRC và extension `RFC 8285` dùng phép tính kiểm tra tràn (`checked_add`, `checked_mul`, `.get(..)`), giữ nguyên vẹn payload `SRTP` (`0%` giải mã); đối chiếu `src == expected` khi `remote_addr` đã kết nối và ngẫu nhiên hóa `next_ssrc_seed` (`SEC-G3-L01`). | **PASS** |
| **Xác thực `CallJoinToken <= 5m` (`EdDSA`)** | `server/common/src/security.rs`, `server/gateway/src/modules/calls/sfu_token.rs`, `server/sfu-node/src/token/mod.rs` | `CallJoinTokenSigner` xóa trắng seed/PKCS#8 bằng `Zeroize`. `SfuTokenVerifier` khóa cứng `Validation::new(Algorithm::EdDSA)` + `header.alg == Algorithm::EdDSA` (chặn tuyệt đối `alg: none` và `HS256` alg-confusion), xác minh `iss="chat-gateway"`, `aud="chat-sfu"`, `room_id`, `sub == user_id`, `did == device_id`, `iat <= now + 30s`, `0 < exp - iat <= 300s`. | **PASS** |
| **Ràng buộc Phòng SFU, Chống BOLA & Replay sau Reap** | `server/gateway/src/modules/calls/{handlers.rs:188-229,sfu_token.rs:215-238}`, `server/sfu-node/src/room/registry.rs:69-113,199-205` | `SfuRoomSummary` gắn chặt `conversation_id`; `ensure_sfu_room_capacity` cưỡng chế `existing.conversation_id == validated.conversation_id` (`403 FORBIDDEN`) và tách namespace `sfu-{conversation_id}` chống pre-squat; bộ đệm thu hồi `SFU_REVOCATION_TTL_SECS = 330s` giữ dấu vết xuyên chu kỳ reap `60s` trên cả Gateway lẫn `SfuRoomRegistry` (`SEC-G3-H01`). | **PASS** |
| **Chống SSRF & Hạn Ngạch Tài Nguyên UDP SFU** | `server/sfu-node/src/room/{peer_addr.rs,media_actions.rs,types.rs,control.rs}`, `backend/control_dispatch.rs` | Khóa cứng `MAX_ROOMS = 10` × `MAX_PEERS = 16`, hạn ngạch mỗi peer (`MAX_TRANSPORTS_PER_PEER = 4`, `MAX_PRODUCERS_PER_PEER = 4`, `MAX_CONSUMERS_PER_PEER = 64`, chặn trùng consumer `(user_id, producer_id)`, rollback `remove_transport` chống TOCTOU), trần `json_params <= 16 KiB` (`SEC-G3-L02`), và `validate_remote_udp_addr` chặn SSRF IPv4/IPv6/mapped-v6 (`SEC-G3-H02`). | **PASS** |
| **Kick Mid-Call `< 3s` & Thu Hồi Phiên Toàn Cục** | `server/gateway/src/modules/conversations/handlers/member_handlers.rs`, `signaling/sfu_events.rs`, `app/lifecycle.rs:238-253` | Kick nhóm cưỡng chế ngắt `< 3s` (`PEER_KICKED`); `spawn_session_revocation_listener` đăng ký `BrokerTopic::SessionRevocations` trước khi mở HTTP/WS, tự động gọi `evict_device_session` ngắt tức thì socket UDP SFU và chặn replay token thiết bị trên cả 5 luồng thu hồi (`logout`, `TOKEN_REUSE`, `DELETE /devices/{id}`, `DELETE /users/me`, `admin kick`) (`SEC-G3-M01`). | **PASS** |
| **Zero-PII Logging & Vệ sinh Phản hồi Lỗi** | `server/gateway/src/signaling/{redacted.rs,sfu_types.rs}`, `server/gateway/src/modules/calls/types.rs` | `RedactedSignalSummary`, `IssueSfuTokenResponse` & `ValidatedSfuControl` che kín toàn bộ `call_join_token` thành `"[REDACTED]"` (chỉ ghi kích thước byte JSON); `0%` rò rỉ khóa ký, JWT hay SDP trên luồng log JSON thực tế. | **PASS** |

---

### 2.2. Kiểm Toán Quyền Riêng Tư & Bảo Vệ Tài Nguyên 5-OS Screen Share (`client/**`, `core-sdk/src/sfu/**`)

| Nền tảng / Thành phần | Tệp mã nguồn đã kiểm toán | Kết quả Kiểm toán Quyền Riêng tư & Tài nguyên | Trạng thái |
| :--- | :--- | :--- | :---: |
| **macOS (`TCC ScreenCapture`)** | `client/macos/Runner/{MacOsScreenShareChannel.swift,MacOsScreenCaptureEngine.swift,MacOsGpuTexturePool.swift}` | Gọi `CGPreflightScreenCaptureAccess()` bắt buộc ở cả 3 cổng `preflightPermission`, `listSources` và `handleStartScreenShare`, trả `MACOS_TCC_DENIED` (`requiresRestart: true`) thay vì phát nền màn hình trống; loại trừ `selfPid`; watchdog `300 ms` + `SCStreamDelegate` tự dừng sạch khi cửa sổ đóng; kẹp `5..=15 fps`, `200..=800 kbps`, `1..=4096` (`<= 64` textures). | **PASS** |
| **Linux Ubuntu/Debian (`Wayland Portal + PipeWire` & `X11`)** | `client/linux/{wayland_portal_screencast.cc,screen_share_channel.cc,linux_gpu_texture_pool.cc,CMakeLists.txt}` | Giao tiếp bất đồng bộ qua GIO `g_dbus_connection_call` tới `org.freedesktop.portal.ScreenCast` (`0` chặn luồng UI), bảo vệ vòng đời callback bằng `alive_` + `active_generation_` + `g_autoptr`; xử lý hủy hộp thoại gọi `Session.Close` sạch sẽ; báo rõ gói thiếu khi vắng portal/PipeWire; `0` bundle `libpipewire`; kẹp `1..=4096` (`<= 64` textures). | **PASS** |
| **Android 14+ (`API 34/35 MediaProjection FGS`)** | `client/android/app/src/main/{AndroidManifest.xml,kotlin/.../AndroidScreenShareChannel.kt,kotlin/.../MediaProjectionForegroundService.kt,kotlin/.../GpuTexturePool.kt}` | Khai báo `FOREGROUND_SERVICE_MEDIA_PROJECTION` và `MediaProjectionForegroundService` (`android:exported="false"`, `foregroundServiceType="mediaProjection"`). Tuân thủ tuyệt đối trình tự Android 14+: tiêu thụ `RESULT_OK` một lần duy nhất (`cachedConsent = null`) → `ServiceCompat.startForeground(..., FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)` bọc `try/catch (SecurityException)` → `getMediaProjection` + `Callback.onStop()`; `FLAG_IMMUTABLE`; kẹp `1..=4096` (`<= 64` textures). | **PASS** |
| **Windows (`WGC + Per-Monitor DPI v2`)** | `client/windows/runner/{runner.exe.manifest,screen_share_channel.cpp,wgc_capture_session.cpp,gpu_texture_pool.cpp}` | Bật `<dpiAwareness>PerMonitorV2</dpiAwareness>`; gắn `IGraphicsCaptureItem::add_Closed` + luồng giám sát `250 ms` tự dừng chia sẻ mà không ngắt cuộc gọi khi nguồn đóng; double-buffer RGBA an toàn luồng và kẹp `1..=4096` (`<= 64` textures). | **PASS** |
| **iOS (`ReplayKit` & Sandbox Isolation)** | `client/ios/Runner/{IosScreenShareChannel.swift,IosGpuTexturePool.swift}` | Khóa `RPScreenRecorder.shared().isMicrophoneEnabled = false` (chống thu âm ngoài ý muốn), tự dừng khi `UIScreen.capturedDidChangeNotification` báo kết thúc, kẹp `1..=4096` (`<= 64` textures), và `0` truy cập SQLite `WAL` từ tiến trình phụ (`BLK-02`). | **PASS** |
| **`core-sdk` SFU & Viewport FSM** | `core-sdk/src/sfu/{session.rs,session_control.rs,viewport.rs,screen_share.rs}` | Lưu `CallJoinToken` trong `SecretString` (`Debug` in `[REDACTED]`), kiểm tra hạn token trước `JOIN`, rollback nguyên tử về `Active1to1` khi nâng cấp Make-Before-Break thất bại, debounce `250 ms` và trần băng thông `1,2 Mbps` up / `1,5 Mbps` down. | **PASS** |

---

## 3. Kết Quả Quét Tự Động SAST, Policy Gate, SCA & Secret Scan (GĐ3 Vòng 2)

| Hạng mục Quét | Lệnh Kiểm Chứng Thực Thi | Kết quả Thực tế |
| :--- | :--- | :--- |
| **Dependency, 400-Line, `0` OpenSSL & `unsafe` Gate** | `powershell -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1` | **PASS (`0 violations`)** — `0` `openssl`/`openssl-sys`, `0` `unbounded_channel`, duy nhất `fts_vi.rs` (+ `frb_generated`) có `unsafe`, `100%` tệp `<= 400` dòng, `0` tên `utils`/`helpers`, VSA & FSD 6 tầng sạch `100%`. |
| **Khóa Hợp Đồng Đóng Băng GĐ3** | `git diff --name-only 4b8967e..HEAD -- proto/v1 server/migrations client/pubspec.yaml` | **PASS (`0` tệp thay đổi)** |
| **Định dạng Chuẩn Toàn Workspace** | `cargo fmt --all -- --check` | **PASS (`exit code 0`, `0` khác biệt)** |
| **SAST Clippy (`complexity <= 15`, `lines <= 60`)** | `SQLX_OFFLINE=true cargo clippy -j 2 -p chat-gateway -p chat-sfu-node --all-targets -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings` | **PASS (`0` cảnh báo, `0` lỗi trên toàn bộ lib, bins & tests)** |
| **Bộ Kiểm Thử Bảo Mật Lõi SFU (`chat-sfu-node`)** | `cargo test -j 2 -p chat-sfu-node --tests` | **PASS (`30/30`: `19` unit + `11` integration, gồm `sfu_security_hardening_test.rs` `4/4`)** |
| **SCA Supply-Chain & Secret Scan** | Đối chiếu `Cargo.lock`, `client/pubspec.lock` & quét regex toàn kho Git | **PASS (`0` crate/package mới, `0` bí mật thật bị lộ)** |

---

## 4. Kết Quả Kiểm Thử Xâm Nhập & Abuse-Case Live PG18 (`phase3_appsec_*`)

Hai bộ kiểm thử tích hợp độc lập `server/gateway/tests/phase3_appsec_abuse_test.rs` (`358/360` dòng, `CR = 0`) và `server/gateway/tests/phase3_appsec_sfu_hardening_test.rs` (`269/360` dòng, `CR = 0`) đã được thực thi trực tiếp với `TEST_REQUIRE_LIVE_DB=1` trên PostgreSQL `18` (`127.0.0.1:15432`) và `UdpSocket` thật, tự dọn sạch toàn bộ dữ liệu sau mỗi ca test:

| Tệp & Kịch bản Kiểm thử | Mối đe dọa STRIDE & Lỗ hổng kiểm chứng | Kết quả Live PG18 |
| :--- | :--- | :---: |
| `phase3_appsec_abuse_test` :: `sfu_join_rejects_forged_expired_hs256_wrong_room_and_peer_mismatch_tokens_live_pg` | **Token Forgery / Alg-Confusion / Replay (`TM-13`)**: Giả mạo chữ ký `Ed25519` khác khóa, hạ cấp `HS256`, vượt trần `exp - iat = 600s > 300s`, phát lại sang phòng khác, đánh cắp token peer (`Forbidden`) và token hết hạn `301s` (`Unauthenticated`). | **PASS** |
| `phase3_appsec_abuse_test` :: `sfu_bola_blocks_outsider_token_control_and_third_party_invite_abuse_live_pg` | **SFU & MBB BOLA / Harassment (`TM-07`, `TM-13`, `TM-15`)**: Người ngoài xin `/sfu-token` (`403`), gửi 4 lệnh control khi chưa `JOIN` (`Forbidden`), giả mạo khung server `ReconnectMedia` (`InvalidInput`), chèn `CallInviteThirdParty` trái phép và mời người đang chặn 2 chiều `user_blocks` (`Forbidden`). | **PASS** |
| `phase3_appsec_abuse_test` :: `sfu_mid_call_kick_evicts_under_3s_blocks_reconnect_and_preserves_zero_pii_live_pg` | **Mid-Call Eviction `< 3s` & Zero-PII (`TM-02`, `TM-16`)**: Xóa thành viên giữa cuộc gọi SFU `< 3s` (`PEER_KICKED`), chặn kết nối lại & xin vé mới, chặn `/sfu-token` sau `logout` (`401 SESSION_REVOKED`), và xác minh `0%` lộ token/SDP trên log JSON. | **PASS** |
| `phase3_appsec_abuse_test` :: `sec_g2_m01_and_m02_reject_oversized_sfu_json_and_cross_conv_report_spoofing_live_pg` | **Adversarial `SEC-G2-M01` & `SEC-G2-M02` (`TM-04`, `TM-05`)**: Chặn `413` cho JSON `> 64 KiB` (`/sfu-token`), `chunked > 64 KiB` (`/reports`) & sai method `POST .../upload-stream`; chặn `403` cho cả non-member report lẫn ghép chéo `(conversation_id, message_id)`. | **PASS** |
| `phase3_appsec_sfu_hardening_test` :: `sec_g3_h01_blocks_cross_conversation_room_id_bola_and_presquatting_live_pg` | **Đóng `SEC-G3-H01` (Cross-Conv BOLA & Pre-Squat)**: Kẻ tấn công truyền `conv_evil` + `victim_room_id` đang hoạt động -> `403`; cố pre-squat `sfu-{conv_victim}-planned` hoặc `sfu-up-hijack` -> `403`; thành viên hợp lệ vẫn cấp phát bình thường -> `200`. | **PASS** |
| `phase3_appsec_sfu_hardening_test` :: `sec_g3_h01_blocks_post_reap_token_replay_across_room_reallocation_live_pg` | **Đóng `SEC-G3-H01` (Post-Reap Token Replay)**: Kick `Bob`, phòng rỗng bị `reap_empty_sfu_rooms` dọn sau `61s` rồi mở lại cùng `room_id`; `Bob` phát lại vé 5 phút chưa hết hạn bị chặn cứng `Forbidden` nhờ bộ đệm thu hồi `330s`. | **PASS** |
| `phase3_appsec_sfu_hardening_test` :: `sec_g3_m01_and_l02_evict_sfu_udp_media_on_logout_and_cap_control_json_live_pg` | **Đóng `SEC-G3-M01` & `SEC-G3-L02` (Real UDP Cutoff & JSON Cap)**: Đang truyền gói SRTP thật qua SFU, `Bob` gọi `POST /auth/logout` -> phát `PEER_LEFT`, ngắt tức thì chuyển tiếp UDP (`None` sau `logout`); gửi `SfuControlRequest` `json_params = 17 KiB > 16 KiB` -> `InvalidInput`. | **PASS** |

---

## 5. Nhật Ký Khắc Phục & Xác Minh Đóng Toàn Bộ Phát Hiện Giai Đoạn 3 (Vòng 1 → Vòng 2)

- **Thống kê tồn đọng sau Tái kiểm toán Vòng 2**: **`0` Critical | `0` High | `0` Medium | `0` Low** *(5/5 phát hiện Vòng 1 đã `CLOSED (VERIFIED)`)*

| Mã phát hiện | Mức độ gốc & CWE | Trạng thái Vòng 2 | Bằng chứng Mã nguồn Bản vá (`34f7357` / `4d1da31`) & Kiểm thử Xác minh |
| :--- | :---: | :---: | :--- |
| **`SEC-G3-H01`** | **High** (`8.3`)<br/>`CWE-639` / `CWE-863` / `CWE-294` | **`CLOSED (VERIFIED)`** | • `SfuRoomSummary` bổ sung `conversation_id: Uuid` (`sfu-node/src/backend/types.rs:131`); `ensure_sfu_room_capacity` (`gateway/src/modules/calls/handlers.rs:195-215`) chặn `is_member_revoked`, bắt buộc `existing.conversation_id == validated.conversation_id` (`403`) và cưỡng chế `is_room_id_scoped_to_conversation` (`sfu_token.rs:217-224`) chống pre-squat.<br/>• `SFU_REVOCATION_TTL_SECS = 330` lưu vết thu hồi xuyên chu kỳ reap `60s` trên cả `SfuRoomRegistry`, `TrackedSfuBackend` và `SfuUpgradeRegistry`. Đã kiểm chứng qua `phase3_appsec_sfu_hardening_test` & `sfu_security_hardening_test`. |
| **`SEC-G3-H02`** | **High** (`8.2`)<br/>`CWE-918` / `CWE-406` / `CWE-770` | **`CLOSED (VERIFIED)`** | • `validate_remote_udp_addr` (`sfu-node/src/room/peer_addr.rs:21-77`) áp trên cả `SfuRoomRegistry::connect_transport` lẫn `UdpForwardingPool::connect_transport`: luôn chặn `port == 0`, unspecified (`0.0.0.0/8`, `::`), broadcast, multicast, link-local (gồm IPv4-mapped IPv6), và khi `!bind_ip.is_loopback()` chặn thêm loopback, RFC1918, CGNAT (`100.64.0.0/10`), ULA (`fc00::/7`).<br/>• Khóa cứng mỗi peer `MAX_TRANSPORTS_PER_PEER = 4`, `MAX_PRODUCERS_PER_PEER = 4`, `MAX_CONSUMERS_PER_PEER = 64`, chặn trùng consumer `(user_id, producer_id)` và rollback `remove_transport` chống TOCTOU (`control_dispatch.rs:42-44`). Đã kiểm chứng qua `sfu_security_hardening_test`. |
| **`SEC-G3-M01`** | **Medium** (`5.9`)<br/>`CWE-613` | **`CLOSED (VERIFIED)`** | • `RunningGateway::start` (`app/lifecycle.rs:238-253`) đăng ký `CallSignalingManager::spawn_session_revocation_listener` trên `BrokerTopic::SessionRevocations`; mọi sự kiện `SessionRevoked` (`logout`, `TOKEN_REUSE`, `DELETE /devices/{id}`, `DELETE /users/me`, `admin kick`) gọi `evict_device_session` xóa ngay route/task `UdpSocket`, phát `PRODUCER_CLOSED` + `PEER_LEFT` và ghi `revoked_devices` (`330s`). Đã kiểm chứng truyền UDP thật trên Live PG18. |
| **`SEC-G3-L01`** | **Low** (`3.7`)<br/>`CWE-290` / `CWE-940` | **`CLOSED (VERIFIED)`** | • `resolve_forwarding_targets` (`sfu-node/src/router/udp_forwarding.rs:195-200`) từ chối gói UDP khi `transport.remote_addr == Some(expected) && src != expected`; `allocate_room` (`room/registry.rs:158`) ngẫu nhiên hóa `next_ssrc_seed` qua `rand::rng().random_range(1..=u32::MAX)`. Đã kiểm chứng chống chèn gói giả mạo trong `sfu_security_hardening_test`. |
| **`SEC-G3-L02`** | **Low** (`3.1`)<br/>`CWE-770` | **`CLOSED (VERIFIED)`** | • Khóa cứng `MAX_SFU_JSON_PARAMS_BYTES = 16 * 1024` tại `ValidatedSfuControl::parse` (`signaling/sfu_types.rs:142-148`) và `MAX_SFU_CONTROL_JSON_BYTES = 16 * 1024` tại `sfu-node/src/room/control.rs:118-150`. Đã kiểm chứng trên Live PG18. |

---

## 6. Kết Luận & Phán Quyết Mở Khóa Giai Đoạn 3 (`[SECURITY PASS]`)

Toàn bộ hạng mục kiểm toán bảo mật độc lập Giai đoạn 3 (`WP-29`) — bao gồm đóng triệt để nợ GĐ2 (`SEC-G2-M01`, `SEC-G2-M02`, `SEC-G2-L03`), kiểm toán lõi Pure-Rust `chat-sfu-node` (`#![forbid(unsafe_code)]`, `0` OpenSSL, `0%` giải mã SRTP), quyền riêng tư 5-OS Screen Share, và xác minh đóng `5/5` phát hiện GĐ3 (`SEC-G3-H01..H02`, `M01`, `L01..L02`) bằng kiểm thử thực nghiệm trên PostgreSQL 18 thật (`7/7` kịch bản Live PG18 + `30/30` kịch bản `chat-sfu-node` PASS `100%`) — đều hoàn tất mỹ mãn.

**Phán quyết chính thức**: **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`** *(Đủ điều kiện chuyển sang `WP-30` QA Load/Chaos VPS 4 GB và nghiệm thu Gate 3 Giai đoạn 3)*.
