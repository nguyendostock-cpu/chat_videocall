# Trạng Thái Điều Phối Dự Án (`agile-state.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Linux, Android, iOS)
- **Không gian làm việc**: `D:\Project\Idea\chat_videocall`
- **Cập nhật lần cuối**: `2026-11-26`
- **Chặng hiện tại**: `Wave 5.1 HOÀN TẤT (Gate 3 APPROVED & Stage 4 5-OS Packaging 6/6 PASS) — Đang dừng tại Checkpoint sạch để Người dùng chạy UAT thực địa (sẵn sàng mở Wave 5.2: M2 + S-Phase 2 khi có lệnh)`
- **Trạng thái Swarm & Tiến trình**: `0` Swarm worker hoạt động · `0` tiến trình `chat-gateway` chạy nền · Cây mã nguồn sạch (`main @ af4bd19` mã nguồn, `0` vi phạm policy)
- **Lưu trữ lịch sử GĐ1–Wave 5**: [agile-state-archive-phase1-to-wave5.md](file:///D:/Project/Idea/chat_videocall/docs/04-sprint-management/archive/agile-state-archive-phase1-to-wave5.md)

## 1. Trạng thái các Cổng Duyệt (Gates)

| Gate | Nội dung | Trạng thái | Ghi chú |
| :--- | :--- | :--- | :--- |
| **Gate 1** | Discovery, Phased Roadmap & Product Backlog (`9` Epics, `45` US, `258` SP) | `APPROVED (2026-11-21)` | Chốt 4 quyết định `G1-D1`..`G1-D4` (`OQ-01`..`OQ-06`) |
| **Gate 2** | Tech Stack, Architecture C4, DB/API Contracts & Sprint Plan | `APPROVED (2026-11-22)` | Chốt `G2-D1`..`G2-D3`; Critic `[APPROVED FOR GATE]` (`10/10` đóng) |
| **Gate 3 (GĐ1)** | Phase 1: MVP Core Chat & Ops Day-1 (`23 US / 103 SP`) | `APPROVED (2026-11-23)` | `main @ 805c590`; QA `[PASS - ĐẠT DoD]` (`256/256`), Critic `[APPROVED FOR GATE]` |
| **Gate 3 (GĐ2)** | Phase 2: 1-1 P2P Call, TURN L4 SNI, Store Safety & 5-OS Lifecycle (`10 US / 62 SP`) | `APPROVED (2026-11-23)` | `main @ 856111e`; AppSec `[SECURITY PASS]`, QA V3 (`377/377`), Critic V2 |
| **Gate 3 (GĐ3)** | Phase 3: Group Call 3–16 SFU, Screen Share 5 OS, Adaptive UI `UI-D1` (`5 US / 40 SP`) | `APPROVED (2026-11-24)` | `main @ 9f6ab6a`; AppSec `[SECURITY PASS]`, QA V2 (`514/514`), Critic V2 |
| **Gate 3 (GĐ4)** | Phase 4: Đóng gói 5 OS, SQLCipher/LAN QR, E2EE/SFrame/NSE, 100k+ Scale (`7 US / 53 SP`) | `APPROVED (2026-11-25)` | `45/45` US (`258/258 SP`); AppSec `[SECURITY PASS]`, QA V3 (`688/688`), Critic V2 |
| **Wave 5 Gate 2** | Design Council: Unified 5-OS Design System v2 + Call Recovery `20s` + 3 Android Fixes | `APPROVED (2026-11-26)` | Lộ trình `A1` + 3 Đánh đổi Chiến lược; `critic-ux` V2 `[APPROVED FOR GATE]` |
| **Wave 5 Gate 3** | Wave 5: UX Overhaul 5 OS + Call Recovery `20s` + Android Logcat Fixes + Packaging | `APPROVED (2026-11-26)` | QA `[PASS - ĐẠT DoD]`, Critic R2 `[APPROVED FOR GATE]`, Packaging `6/6 PASS` |
| **Wave 5.1 Gate 2** | Design Council: Typed Preview (`5.1A`) + Đính kèm 5 OS (`M1`) + Lưu trữ & Consent (`S-Phase 1`) | `APPROVED (2026-11-26)` | Chọn `A1` (`5.1A → 5.1B`) & `A2` (Native Picker P1 `0` plugin + `ASK_BEFORE_FREE` `500 MB`) |
| **Wave 5.1 Gate 3** | Triển khai `5.1A` (`cb70b9b`) + `5.1B` (`af4bd19`) + Đóng gói Stage 4 5 OS | `APPROVED (2026-11-26)` | Người dùng duyệt **`A1`** (chấp thuận 3 Đánh đổi Chiến lược) & **`A2`** (dừng tại checkpoint sạch cho UAT); QA V2 `[PASS - ĐẠT DoD]`, AppSec V2 `[SECURITY PASS]`, Critic V2 `[APPROVED FOR GATE]`, Packaging `6/6 PASS` |

## 2. Bất Biến Kiến Trúc (`A1`–`A4`) & Quyết Định Đang Có Hiệu Lực

1. **A1 (Phân tầng phần cứng trung thực)**: VPS `2 GB` (`GĐ1–2`, `<= 1.400 MB`) → VPS `4 GB` (`GĐ3`, `<= 3.000 MB`) → Cluster đa node `100k+` (`GĐ4`, `ClusterBroker` + `Singleflight`).
2. **A2 (Local-First + Tiered TTL)**: Client dùng Pure-Rust `EncryptedPageVfs` SQLite `v3` (`WAL` + `FTS5` tiếng Việt `vi_norm`), `0` ghi WAL từ iOS NSE; Server giữ phân vùng ngày TTL mặc định `14 ngày` + `DROP PARTITION`.
3. **A3 (Hybrid Voice/Video)**: 1-1 P2P WebRTC + `coturn` L4 SNI `443`; nhóm 3–16 qua Pure-Rust Zero-Decryption SFU (`chat-sfu-node`) + `SFrame` + Screen Share 5 OS; Active Call Recovery `20s` + rejoin SFU tự nguyện.
4. **A4 (Shared Rust Core + Flutter FSD 6 tầng + 5-OS Native)**: `core-sdk` Rust ↔ Flutter via `flutter_rust_bridge` v2 (cô lập trong `client/lib/shared/sdk/`) + `100%` Native 5-OS Bridges (`0` Electron, `0` OpenSSL, `<= 400 LOC/file prod`).
5. **Quyết định Wave 5.1 (`A1` + `A2` & 3 Đánh đổi Chiến lược)**:
   - Giao diện chọn/mở/lưu tệp dùng **Native Picker P1 5 OS (`0` plugin ngoài)**; quản lý lưu trữ mặc định **`ASK_BEFORE_FREE` (`500 MB`)** không tự xóa ngầm, bắt buộc `explicit_permanent_loss_ack` cho media `>= 14 ngày`.
   - **3 Đánh đổi Chiến lược tại Wave 5.1 Gate 3**: *(1)* chưa chạy bước liên kết `flutter build windows` trên host thiếu Windows Flutter SDK (đã giảm thiểu bằng MSVC `19.44.35230` `/W4 /WX /Zs` `5/5` tệp C++ PASS); *(2)* nghiệm thu E2E trực quan qua LAN giữa MuMuPlayer/AVD ↔ `chat-gateway.exe` + MinIO thực hiện ở UAT thực địa; *(3)* ghi chú phòng thủ chiều sâu `shareFile` Linux tại `media_picker_channel.cc:295` (chuyển sang `FileManager1.ShowItems` hoặc bổ sung `IsBlockedExecutablePath` ở đợt bảo trì `M2`/`S-Phase 2`).

## 3. Tổng Kết Wave 5.1 (`5.1A` + `5.1B` + `Stage 4`) & Lộ Trình Kế Tiếp

- **Sub-Wave 5.1A (`main @ cb70b9b`)**: Chuẩn hóa Typed Conversation Preview (`\u{001F}p1|...`), tự chữa lành JSON `call_id` cụt, đồng bộ edit/revoke E2EE (`Desync`), lọc tìm kiếm sạch không dính UUID/`call_id`, `0` thay đổi FRB/Server/Proto; Rust `237/237` PASS, Flutter `224/224` PASS, QA `[PASS - ĐẠT DoD]`, Critic `[APPROVED FOR GATE]`.
- **Sub-Wave 5.1B (`main @ af4bd19` — `M1` Media 5 OS + `S-Phase 1` Storage & Consent Gate)**:
  - `M1`: `S3_PUBLIC_ENDPOINT` + dynamic `MINIO_HOST_BIND` (`docker-compose.yml`, `start-emulator-backend.ps1`), `SQLite v3` (`conversation_id` nullable), `validation.rs` (`validate_media_id`, server `expires_at`), `origin_auth.rs` + `Policy::none()`, Native 5 OS Picker & Containment (`BLOCKED_EXECUTABLE_TYPE` + allowlist Windows), Staging Tray giữ caption khi lỗi, Image Bubble `0-CLS`, `MediaLightboxPage` & `GroupInspectorMediaSection`.
  - `S-Phase 1`: `sandbox_fs.rs` 5 lớp (`0` silent evict), `PlatformStorageChannel` 5 OS + iOS `isExcludedFromBackup`, `Phase4Headroom`, `runtime_wipe.rs` xóa sạch `media_staging/` (kể cả NTFS Junction) & giữ bền vững Keychain User B, cảnh báo 3 cấp `AppThemeShell` + `StorageCleanupConsentDialog`.
  - Kiểm chứng Vòng 2 trên `af4bd19`: Policy `0 violations`, Rust (`40` + `180` + `243` lib + `21` int + `fts_100k --release` `18.258 ms`), Flutter (`249/249`), 5-OS Native (`MSVC 5/5`, `Gradle BUILD SUCCESSFUL`, `Linux g++ 5/5`, `Swift 6 OK`); QA V2 `[PASS - ĐẠT DoD]`, AppSec V2 `[SECURITY PASS]`, Critic V2 `[APPROVED FOR GATE]`.
- **Stage 4 — Đóng gói 5 OS (`verify-package-budgets.ps1`: `6/6 PASS`, [emulator-install-and-test-guide.md](file:///D:/Project/Idea/chat_videocall/docs/06-release-deployment/emulator-install-and-test-guide.md))**:

| Thành phần (`dist/packages/...`) | Dung lượng thực tế | Giới hạn | SHA-256 |
| :--- | :---: | :---: | :--- |
| `android/ChatVideoCall-0.4.0-android-x86_64-emulator.apk` | `31.05 MiB` (`32,553,434 B`) | `≤ 35 MiB` | `4db1effa58daeb8f28de9f19030a6893aefe2d58286320749057b200a110d5ee` |
| `android/ChatVideoCall-0.4.0-android-arm64-v8a.apk` | `27.58 MiB` (`28,917,246 B`) | `≤ 35 MiB` | `efde700c1c6512fb989c083864d404fdbc9d176ac57fefa253804d156ce9075e` |
| `android/ChatVideoCall-0.4.0-android-release.aab` | `22.66 MiB` (`23,761,642 B`) | `≤ 35 MiB` | `d88934d56c1ed344b64b75a9ca01440cabce1487eb3607bc6aa22a420cacac86` |
| `linux/chat-videocall_0.4.0_amd64.deb` | `11.33 MiB` (`11,878,224 B`) | `≤ 45 MiB` | `5aa6f2d59968a5df2c52d8760e08fd5ac616b6745419ef6dbd712b8d35247624` |
| `linux/ChatVideoCall-0.4.0-linux-x64-portable.tar.gz` | `15.31 MiB` (`16,053,010 B`) | — | `612298a4103e2edc17fac289b84bf8b03283d136a5309a3a0ccb7605f1a3931e` |
| `server/windows-x64/chat-gateway.exe` | `12.12 MiB` (`12,704,768 B`) | `≤ 45 MiB` | `005f6ee0119117153610162ba9e434d73ca8a7306776fb6a64fe3026389912a1` |
| `server/windows-x64/chat-admin-cli.exe` | `0.62 MiB` (`652,800 B`) | `≤ 45 MiB` | `9f4578e3d2162eb49d254999fb246ea8f6ae92f8e7a5de2026f384100fe94b51` |
| `server/windows-x64/core_sdk.dll` | `9.70 MiB` (`10,169,856 B`) | — | `67ae12c9caf731a3567b968c2d1f59788182fdc0780a4b0fc764ddb30c034191` |
| `server/linux-x64/chat-gateway` | `14.46 MiB` (`15,157,800 B`) | — | `54a72273c59e012e5d67f7ab32fa37c9c8eb56ad0f638caee7d818508026a8a7` |
| `server/linux-x64/chat-admin-cli` | `0.95 MiB` (`994,848 B`) | — | `5998194d63227a4d79c1ff89032cea4c6bb2ccb20d38c186e82e6a0b7d1bc9f3` |
| `server/linux-x64/libcore_sdk.so` | `12.67 MiB` (`13,280,440 B`) | — | `e92e5e356845fd5eb4c7111b5775b24b0b1034f92500a027dd4251e3b2eebb80` |

- **Lộ trình kế tiếp**: Người dùng chạy UAT thực địa (MuMuPlayer / AVD / WSLg theo §6.6); khi có lệnh mới sẽ chuyển sang lập kế hoạch **Wave 5.2 (`M2`: Offline `SEND_MEDIA` + EXIF Strip/HD Orientation + GIF 10-byte + SHA-256 End-to-End + Desktop DnD/Paste/Avatar Picker & `S-Phase 2`: Storage Management Dashboard + Auto-Idle)** rồi tới **Wave 5.3 (`M3`: E2EE Streaming Media)**.
