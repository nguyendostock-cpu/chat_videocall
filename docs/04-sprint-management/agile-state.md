# Trạng Thái Điều Phối Dự Án (`agile-state.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Không gian làm việc**: `D:\Project\Idea\chat_videocall`
- **Cập nhật lần cuối**: `2026-11-27`
- **Chặng hiện tại**: `Wave 5.3 (M3 — E2EE Streaming Media) — Đang thực thi (kế thừa RFC Gate 2; main cục bộ, chưa push origin/main)`
- **Trạng thái Swarm & Tiến trình**: `0` Swarm worker hoạt động · `0` tiến trình `chat-gateway` chạy nền · Cây mã nguồn sạch (`0` vi phạm policy, `0` diff tệp khóa vs `f29d536`)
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
| **Wave 5.3 Gate 3** | `M3` — E2EE Streaming Media (`CME1`, Local Key Persistence, Server `is_encrypted`) | `ĐANG THỰC THI` | 3 slice song song (`dev-server-m3`, `dev-core-m3`, `dev-client-m3`) |

## 2. Bất Biến Kiến Trúc (`A1`–`A4`) & Chuỗi Commit Cục Bộ Trên `main`

1. **Bất biến A1–A4**: VPS `2 GB → 4 GB → Cluster 100k+`; Local-First `EncryptedPageVfs` SQLite `v3` + TTL `14 ngày`; Hybrid 1-1 P2P + Pure-Rust SFU `3–16` + `SFrame`; `core-sdk` Rust ↔ Flutter FSD 6 tầng (`<= 400 LOC/file prod`, `0` OpenSSL, `0` plugin picker ngoài, `0` diff `Cargo.*`/`pubspec.*`/`frb_generated.rs`).
2. **Chuỗi commit CI/Wave 5.2 sau `3b22c9a` (`main` hiện đi trước `origin/main` ở local, KHÔNG `git push`)**:
   - `2c8432a` & `26b7b84` *(đã tới `origin/main`)*: `fix(ci): resolve unix clippy, frb rustfmt drift, ios keyring gate, and jwt/audit checks` & `fix(ci): silence mobile dead_code on AdapterError and isolate 5-OS rust-cache keys`.
   - `f29d536` *(local `main`)*: `chore(ci): complete 5-OS $0-cert scaffolds and release-5os workflow`.
   - `0c4c7d1` *(local `main`)*: `feat(wave-5.2): deliver M2 media outbox/EXIF/DnD/avatars and S-Phase 2 storage dashboard` (`82 files`).
   - `7ad1389` *(local `main`)*: `fix(wave-5.2): remediate Stage 3 QA, AppSec, and Critic Round 1 findings` (`57 files`).

## 3. Tổng Kết Wave 5.2 (`M2` + `S-Phase 2`) & Kết Quả Kiểm Chứng Vòng 2

- **`M2` Media Integrity, Offline Outbox & Desktop DnD/Paste/Avatar**:
  - **Server (`server/`)**: Migration `20261127000005_wave52_media_thumbnail_sha256.sql` thêm `thumbnail_sha256_hex` & `idempotency_key` (`uq_media_objects_uploader_idempotency`); ký `x-amz-content-sha256` (`s3.rs`), băm chunk `<= 64 KiB` trước `fs::rename` (`stream_io.rs`), trả `sha256_hex`/`thumbnail_sha256_hex` ở `/download-url`, và hỗ trợ `Idempotency-Key` chống trừ lặp quota tại `presign_handlers.rs` (`+5` tests).
  - **Core-SDK (`core-sdk/`)**: Tách `container_strip.rs` & `gif_strip.rs` (EXIF/GPS/XMP/IPTC/ICC fail-closed + cắt multi-scan/post-`EOI` JPEG & GIF sub-block tới `0x3B`, giữ duy nhất `0x0112` ở HD); SHA-256 download check; offline `SEND_MEDIA` outbox + `OutboxDispatcher::drain_lock` single-flight + `CASE WHEN seq_id IS NOT NULL` + an toàn Crash Window `(b)` + `pinned: true` cho `STAGED_OUTBOX`; `upload_helpers.rs` giữ mọi file prod `<= 397` LOC.
  - **5-OS Native & Flutter (`client/`)**: Win32 WIC `.png` clipboard (`dib_png_encoder_win.cpp`, bỏ `.bmp`), chặn UNC/ADS/reparse/symlink trên Windows & macOS, kiểm dimensions `1..=8192` trước decode trên 3 OS desktop, `%SystemRoot%\explorer.exe`, `shareFile` D-Bus `FileManager1`; khay tối đa `5` tệp + bảo vệ batch khi đổi phòng (`_inFlightDrafts`), hủy bubble `inProgress`/`offline` (`0` ghost bubble), sửa `'FAILED_RETRYABLE'`, `AvatarPickerSection` `<= 5 MiB` + dọn staging `try/finally`.
- **`S-Phase 2` Storage Dashboard & Auto-Idle**:
  - `StorageManagementPage` (`/settings/storage-management`): `StorageBreakdownCard` (6 nhóm màu, TTL `<14d` vs `>=14d`), `StorageConversationUsageList` (`"Dọn phòng..."` giữ consent 2 tầng), `StoragePolicyCard` (`250MB`–`2GB` + opt-in `AUTO_CLEAN_RECOVERABLE_UNDER_14D`), `SqliteAutoIdleScheduler` (cooldown `>= 6h` bền hóa `.chat_sqlite_auto_idle_ms`, hủy tức thì khi có gọi 1-1/SFU), đồng bộ nhãn `SettingsPage` + `settings_test.dart`.
- **Kiểm chứng tổng thể sau `7ad1389`**:
  - Policy & Locked files: `scripts/check-dependency-policy.ps1` **PASSED (`0 violations`)**, `LOCKED_FILES_DIFF_EXIT=0`, `TEXT_NON_PS1_CR_VIOLATIONS=0`, `PROD_OVER_400=0`.
  - Rust (`SQLX_OFFLINE=true`): `cargo fmt --check` & `cargo clippy --workspace --all-targets -- -D warnings` **PASS (`0` warnings)**; `chat-common --lib` **`42/42`**, `chat-gateway --lib` **`189/189`**, `core-sdk --lib` **`269/269`**, `core-sdk --tests` **`21/21` (8 suites)** (`521/521` passed).
  - Flutter (`chat-flutter-sdk:local`): `dart format` (`294` files, `0` changed), `flutter analyze --fatal-infos --fatal-warnings` **No issues found!**, `flutter test` **`266/266` passed**.
  - 5-OS Native: `swiftc -parse` **PASS**, `chat-linux-packager:local` `g++` **`5/5` PASS**, Windows MSVC `cl.exe` **`6/6` PASS**.
  - **Thẩm định Độc lập Stage 3 Vòng 2**: QA (`qa-wave52`, [wave-5-2-qa-report.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/test-reports/wave-5-2-qa-report.md)) **`[PASS - ĐẠT DoD]`**; AppSec (`sec-wave52`, [wave-5-2-security-audit.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/security-audits/wave-5-2-security-audit.md)) **`[SECURITY PASS - AN TOÀN LÊN PRODUCTION]`** (`0` C/H/M/L mở); Critic (`critic-wave52`, [wave-5-2-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/wave-5-2-critique.md)) **`[APPROVED FOR GATE]`** (`9/9` đóng).

## 4. Artifact Đóng Gói Stage 4 Gần Nhất (Wave 5.1 Baseline — Chưa Đóng Gói Lại Cho Wave 5.2)

| Thành phần (`dist/packages/...`) | Dung lượng | Giới hạn | SHA-256 |
| :--- | :---: | :---: | :--- |
| `android/ChatVideoCall-0.4.0-android-x86_64-emulator.apk` / `arm64` / `.aab` | `31.05` / `27.58` / `22.66 MiB` | `≤ 35 MiB` | `4db1effa...` / `efde700c...` / `d88934d5...` |
| `linux/chat-videocall_0.4.0_amd64.deb` / `.tar.gz` | `11.33` / `15.31 MiB` | `≤ 45 MiB` | `5aa6f2d5...` / `612298a4...` |
| `server/windows-x64/{chat-gateway,chat-admin-cli}.exe` / `core_sdk.dll` | `12.12` / `0.62` / `9.70 MiB` | `≤ 45 MiB` | `005f6ee0...` / `9f4578e3...` / `67ae12c9...` |
| `server/linux-x64/{chat-gateway,chat-admin-cli}` / `libcore_sdk.so` | `14.46` / `0.95` / `12.67 MiB` | — | `54a72273...` / `5998194d...` / `e92e5e35...` |
