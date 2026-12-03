# Trạng Thái Điều Phối Dự Án (`agile-state.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Không gian làm việc**: `D:\Project\Idea\chat_videocall`
- **Cập nhật lần cuối**: `2026-12-03`
- **Chặng hiện tại**: `PHÁT HÀNH v0.4.0 LÊN GITHUB (ĐÃ PASS 100% LOCAL + DOCKER CI 2026-12-03) & LÊN KẾ HOẠCH WAVE 5.4 (OPT-W54-01..04)`
- **Trạng thái Swarm & Tiến trình**: `0` Swarm worker hoạt động · CI `main` xanh (`47033882038`), `cargo-audit` 0 CVE (`RUSTSEC-2026-0620` vá `curve25519-dalek 5.1.0` + `pin-project-lite 0.2.19`), đã vá & kiểm chứng cấu hình đóng gói 5 OS (`flutter_wrapper_plugin` Windows, `--target-platform` Android, `Xcode 26` Apple, Linux `.deb`/`AppImage` & `WiX v5.0.2`)
- **Lưu trữ lịch sử GĐ1–Wave 5**: [agile-state-archive-phase1-to-wave5.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/archive/agile-state-archive-phase1-to-wave5.md)

## 1. Trạng thái các Cổng Duyệt (Gates)

| Gate | Nội dung | Trạng thái | Ghi chú |
| :--- | :--- | :--- | :--- |
| **Gate 1** | Discovery, Phased Roadmap & Product Backlog (`9` Epics, `45` US, `258` SP) | `APPROVED (2026-11-21)` | Chốt 4 quyết định `G1-D1`..`G1-D4` (`OQ-01`..`OQ-06`) |
| **Gate 2** | Tech Stack, Architecture C4, DB/API Contracts & Sprint Plan | `APPROVED (2026-11-22)` | Chốt `G2-D1`..`G2-D3`; Critic `[APPROVED FOR GATE]` (`10/10` đóng) |
| **Gate 3 (GĐ1–4)** | Phases 1–4 (`45/45 US`, `258/258 SP`, E2EE/SFrame/SQLCipher/SFU/100k+ Scale) | `APPROVED (2026-11-25)` | GĐ4 `main @ 9a5b6a/af4bd19` tiền thân; AppSec + QA V3 (`688/688`) + Critic V2 |
| **Wave 5 Gate 3** | UX Overhaul 5 OS + Call Recovery `20s` + Android Logcat Fixes + Packaging | `APPROVED (2026-11-26)` | QA `[PASS - ĐẠT DoD]`, Critic R2 `[APPROVED FOR GATE]`, Packaging `6/6 PASS` |
| **Wave 5.1 Gate 3** | `5.1A` (`cb70b9b`) + `5.1B` (`af4bd19`) + Docs (`3b22c9a`) + Stage 4 5-OS Packaging | `APPROVED (2026-11-26)` | QA V2 `[PASS - ĐẠT DoD]`, AppSec V2 `[SECURITY PASS]`, Critic V2 `[APPROVED FOR GATE]`, `6/6 PASS` |
| **Wave 5.2 Gate 2** | Kế thừa nguyên vẹn thiết kế Wave 5.1 Gate 2 (`M2` + `S-Phase 2`, đã `[APPROVED FOR GATE]`) | `APPROVED (2026-11-27)` | Người dùng chốt `A1` (làm cục bộ trên `main`, không `git push`) & `A2` (vào thẳng Wave 5.2) |
| **Wave 5.2 Gate 3** | `M2` (Offline `SEND_MEDIA`, EXIF/HD, GIF, SHA-256, DnD/Paste/Avatar) + `S-Phase 2` | `APPROVED (2026-11-27)` | Chốt `A1` (hoãn Stage 4 5-OS gộp sau M3) & `A2` (làm cục bộ, không `git push`); `ac8e2b1` |
| **Wave 5.3 Gate 2** | Kế thừa thiết kế `M3` (E2EE Streaming Media) từ `media-attachment-review.md` §2.4.3 & §4–§5 | `APPROVED (2026-11-27)` | `ChaCha20-Poly1305` `64 KiB` (`ring`), khóa cục bộ + server `is_encrypted` |
| **Wave 5.3 Gate 3** | `M3` — E2EE Streaming Media (`CME1`, Local Key Persistence, Server `is_encrypted`) | `APPROVED (2026-11-27)` | Chốt `A1` (chạy `agile-retro-harvester` & đóng gói gộp 5-OS Stage 4 `M2+M3` cục bộ, không `git push`); `8c978b2` |

## 2. Bất Biến Kiến Trúc (`A1`–`A4`) & Chuỗi Commit Cục Bộ Trên `main`

1. **Bất biến A1–A4**: VPS `2 GB → 4 GB → Cluster 100k+`; Local-First `EncryptedPageVfs` SQLite `v3` + TTL `14 ngày`; Hybrid 1-1 P2P + Pure-Rust SFU `3–16` + `SFrame`; `core-sdk` Rust ↔ Flutter FSD 6 tầng (`<= 400 LOC/file prod`, `0` OpenSSL, `0` plugin picker ngoài, `0` diff `Cargo.*`/`pubspec.*`/`frb_generated.rs`).
2. **Chuỗi commit cục bộ trên `main` sau `3b22c9a` (KHÔNG `git push`)**:
   - `2c8432a`, `26b7b84` *(tới `origin/main`)* → `f29d536` *(5-OS `$0-cert` CI)* → `0c4c7d1`, `7ad1389`, `90117aa` *(Wave 5.2 `M2` + `S-Phase 2` & duyệt Gate 3)* → `ba1ae89` *(Wave 5.3 `M3` initial, `50` files)* → `8c978b2` *(Wave 5.3 Stage 3 Round 1 remediation, `66` files; tổng `92` files `90117aa..8c978b2`)*.

## 3. Tổng Kết Wave 5.3 (`M3` — E2EE Streaming Media) & Kiểm Chứng Vòng 2 (`8c978b2`)

- **Server (`server/`)**: Migration `20261127000006_wave53_media_is_encrypted.sql` thêm `is_encrypted` & trần `26_230_784 B`; WS `handlers.rs` + `e2ee_send.rs` cưỡng chế *fail-closed* `TEXT`/`MEDIA` có `e2ee_ciphertext` trong phòng E2EE & song ánh `is_encrypted`; ép `"encrypted.bin"`, `"application/octet-stream"`, `width/height = None/0`; `magic_bytes.rs` quét `8 KiB` BOM/UTF-16/markup.
- **Core-SDK (`core-sdk/`)**: `e2ee_stream.rs` định dạng `CME1` (`ring::aead::CHACHA20_POLY1305`, lát `64 KiB`, `Zeroize + Drop` + `fmt::Debug` `[REDACTED]`); khóa cục bộ trong `messages.metadata_json` + bảo vệ `SQL_UPSERT_MESSAGE_BATCH` / `apply.rs` / `edit_decrypt.rs` / `phase4_e2ee_bridge.rs` / `nse_spool.rs` + tải lại `< 14d`; `mappers_chat.rs` & `phase4_e2ee_ops.rs` đồng bộ `E2EE_DESYNC` qua cold restart; `decrypted_guard.rs` (`8 KiB` markup + `1..=8192` / `32 MP` raster + 64 đuôi cấm); tách `{media_id}_thumb.jpg` (`0` progress event).
- **Flutter Client (`client/`)**: `ComposerAttachmentTray` & `l10n_media_messages.dart` hiển thị huy hiệu `ChaCha20-Poly1305` (VI/EN); `GroupInspectorMediaSection` / `GroupDetailsPage` lọc bỏ `E2EE_DESYNC`; `media_cache_state.dart` + `ChatRoomController` phát hiện tệp cache đã dọn trên đĩa & làm mới theo `StoragePressureController` cleanup.
- **Kiểm chứng tổng thể sau `8c978b2` (`0` sai lệch tệp khóa vs `f29d536`/`90117aa`)**:
  - Policy & Vệ sinh: `scripts/check-dependency-policy.ps1` **PASSED (`0 violations`)**, `LOCKED_FILES_DIFF_EXIT=0`, `TEXT_NON_PS1_CR_VIOLATIONS=0`, `PROD_OVER_400=0` (cao nhất `376` LOC).
  - Rust (`SQLX_OFFLINE=true`): `cargo fmt --check` & `cargo clippy --workspace --all-targets -- -D warnings` **PASS (`0` warnings)**; **`609/609` passed** (`chat-common` `42/42`, `chat-sync-engine` `44/44`, `chat-gateway` `206/206`, `core-sdk --lib` `296/296`, `core-sdk --tests` `21/21` trên 8 suite).
  - Flutter (`chat-flutter-sdk:local`): `dart format` (`296` files, `0` changed), `flutter analyze --fatal-infos --fatal-warnings` **No issues found!**, `flutter test` **`274/274` passed**.
  - **Thẩm định Độc lập Stage 3 Vòng 2**: QA (`qa-wave53`, [wave-5-3-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/wave-5-3-qa-report.md)) **`[PASS - ĐẠT DoD]`** (`14/14` đóng); AppSec (`sec-wave53`, [wave-5-3-security-audit.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audits/wave-5-3-security-audit.md)) **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`** (`0` C/H/M/L mở, `1` Info `SEC-W53-I01`); Critic (`critic-wave53`, [wave-5-3-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/wave-5-3-critique.md)) **`[APPROVED FOR GATE]`** (`6/6` Critic + `100%` QA/AppSec đóng).
  - **Thu hoạch tri thức (`agile-retro-harvester`)**: Nạp `2` bản ghi `VERIFIED_GATE_3` vào `AgentBrain` (`asset-wave53-cme1-streaming-e2ee-media-guard`, `pit-wave53-e2ee-ratchet-replay-and-desync-mapper`; `redacted_count=0`, `delta=0`).
  - **Vá S3 SigV4 Live (`server/common/src/storage/s3_sigv4.rs`) & E2E Smoke (`chat-common` `44/44`, `chat-gateway` `206/206`)**: Ký thật `HashedPayload` (`x-amz-content-sha256`) cho presigned `PUT`, vượt qua kiểm thử thực địa với MinIO (`pgsty/silo` — reject byte giả mạo `400`, `PUT` chuẩn `200`, roundtrip khớp `100%`), cập nhật `start-emulator-backend.ps1` và đồng bộ `release-plan.md` / `deployment-checklist.md` / `rollback-plan.md` (`000001..000006`).

## 4. Artifact Đóng Gói Stage 4 Mới Nhất (Gộp 5-OS `v0.4.0` Cho `M2 + M3`, `6/6 PASS`)

| Thành phần (`dist/packages/...`) | Dung lượng | Giới hạn | SHA-256 |
| :--- | :---: | :---: | :--- |
| `android/ChatVideoCall-0.4.0-android-x86_64-emulator.apk` / `arm64` / `.aab` | `31.55` / `28.05` / `22.89 MiB` | `≤ 35 MiB` | `47d2b82f...` / `54cb6277...` / `a8275162...` |
| `linux/chat-videocall_0.4.0_amd64.deb` / `.tar.gz` | `11.36` / `15.36 MiB` | `≤ 45 MiB` | `7c108a0c...` / `2c058d3b...` |
| `server/windows-x64/{chat-gateway,chat-admin-cli}.exe` / `core_sdk.dll` | `11.50` / `0.62` / `9.99 MiB` | `≤ 45 MiB` | `851a9673...` / `e5f10796...` / `606959d6...` |
| `server/linux-x64/{chat-gateway,chat-admin-cli}` / `libcore_sdk.so` | `14.12` / `0.95` / `13.06 MiB` | — | `fb43bd95...` / `7f5e2c5f...` / `02d398c0...` |

## 5. Kế Hoạch Đợt Tiếp Theo: Wave 5.4 — Tối Ưu Vi Mô Tài Nguyên & Tiết Kiệm Pin (`OPT-W54-01`..`OPT-W54-04`)

- **`OPT-W54-01` (UI Call Timer Zero-Wakeup)**: Tạm dừng `Timer.periodic(1s)` đếm giây cuộc gọi trong `client/lib/pages/call/call_page.dart` và `client/lib/widgets/call/active_call_return_bar.dart` khi `appIsForegroundProvider == false`; tính lại thời lượng từ mốc `startedAt` khi quay lại foreground (`0` UI isolate wake-up/giây khi tắt màn hình).
- **`OPT-W54-02` (Mobile SQLite Reader Pool & Tokio Threads)**: Hạ mặc định `reader_pool_size` của `DeviceMemoryProfile::Mobile` trong `core-sdk/src/storage/factory.rs` từ `4` xuống `2` kết nối đọc (giảm trần page cache từ `32 MiB` xuống `16 MiB`) và giới hạn worker thread Tokio của `core-sdk` trên Mobile ở `2` luồng.
- **`OPT-W54-03` (Lightbox Image Decode Cap)**: Áp trần `cacheWidth` theo độ phân giải vật lý màn hình (`× 2–3` `devicePixelRatio`) cho `Image.file` trong `client/lib/pages/chat/media_lightbox_page.dart` để ngăn vọt RAM đột biến với ảnh gốc `4K`–`8K`.
- **`OPT-W54-04` (Live Resource & Idle Battery Benchmark Gate)**: Xây dựng kịch bản đo thực nghiệm tự động RSS RAM, `% CPU Idle` và số gói mạng/timer nền thực tế của `chat-gateway` + Client đối chiếu trực tiếp với SLO tại [vision-statement.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/vision-statement.md) (`Desktop Idle <= 120 MB`, `Mobile <= 90 MB`, `CPU Idle < 0.5%–1%`).
