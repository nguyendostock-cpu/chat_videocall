# RFC Đánh Giá & Thiết Kế Quản Lý Dữ Liệu SQLite, Tệp & Ảnh Client (`client-storage-management-review.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Đợt công việc (Wave)**: **Sub-Wave 5.1B** (`S-Phase 1` hợp nhất cùng Request B `M1`, triển khai **SAU** khi merge Sub-Wave 5.1A) → `S-Phase 2`
- **Vai trò chủ trì**: `agile-tech-lead` (tổng hợp & kiểm chứng mã nguồn độc lập cùng `agile-researcher` `#219`, `agile-ui-ux` `#218`, và đã vá triệt để Vòng 1 `critic-preview` `#223`: `BLK-W51-01..04`, `HRK-W51-05/06`, `MED-W51-03..05`, `LOW-W51-01/02`)
- **Trạng thái**: Revised (Post-Critique Round 1) — Sẵn sàng Gate 2 Re-Review (`critic-preview`)
- **Cập nhật lần cuối**: 2026-11-26
- **Tài liệu liên quan**:
  - [message-preview-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/message-preview-architecture.md) *(Request A — Sub-Wave 5.1A, `BACKUP_PAYLOAD_FORMAT_VERSION = 2`)*
  - [media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md) *(Request B — Sub-Wave 5.1B, dùng chung `migrations_v3.rs` & 1 lần regen FRB v2)*
  - [wave-5-1-design-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/wave-5-1-design-critique.md)
  - [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)

---

## 1. Tóm Tắt Điều Hành & Bản Đồ Lưu Trữ Trên Đĩa 5 OS

### 1.1. Kết luận tổng quan & Trình tự phân đợt (`BLK-W51-04`)
Lõi SQLite của `core-sdk` đã vững chắc về cấu hình cơ sở (`WAL`, `auto_vacuum = INCREMENTAL`, `mmap_size = 0`, Single-Writer, `query_only = ON`, `chat_chacha20_vfs`, AEAD `.bak`/LAN QR, bảo toàn 100% tin nhắn chữ). Tuy nhiên kiểm toán mã nguồn chỉ ra **4 lỗ hổng P0 (`STO-01..STO-04`)**, **3 lỗ hổng P1 (`STO-05..STO-07`)** và **1 thiếu hụt chính sách P2 (`STO-08`)** cần xử lý triệt để theo triết lý **Minh bạch — An toàn Sandbox — Hỏi trước khi giải phóng (Consent-First)**.

**Kỷ luật phân đợt**: Sau khi **`Sub-Wave 5.1A`** (Request A, SQLite `v2`, `0` FRB diff) merge vào `main`, **`Sub-Wave 5.1B`** hợp nhất Request B (`M1`) + Request C (`S-Phase 1`) trên cùng 1 lần nâng cấp **SQLite `v3` (`migrations_v3.rs`)** và **1 lần chạy `flutter_rust_bridge_codegen` duy nhất**.

### 1.2. Bản đồ tệp lưu trữ trên đĩa 5 OS (On-Disk Architecture Map)

```mermaid
flowchart TD
    ROOT["App Private Sandbox Root (5 OS)\nWin: %LOCALAPPDATA%/chat_videocall\nmacOS/iOS: ~/Library/Application Support/chat_videocall\nLinux: $XDG_DATA_HOME/chat_videocall\nAndroid: context.filesDir/chat_videocall"]
    ROOT --> DBDIR["db/ (Bao ve tuyet doi - 0 tu xoa)"]
    ROOT --> MCDIR["media_cache/ (Gan ExcludedFromBackup tren iOS/macOS)"]
    ROOT --> NSE["ios_nse_spool/*.spool.enc (iOS NSE append-only AEAD)"]
    CACHE["OS Cache / Temp Dir\nAndroid: context.cacheDir/media_staging\niOS: NSTemporaryDirectory()/media_staging"] --> STAGE["File staging upload/download .part (Don khi huy / > 1h)"]

    DBDIR --> DB1["chat_core.db (SQLite v3, page_size=4096, INCREMENTAL)\nBang: conversations, messages, fts_messages, media_cache, e2ee_*"]
    DBDIR --> DB2["chat_core.db-wal & -shm (WAL journal)"]
    DBDIR --> DB3["chat_core.db.keymeta (AEAD salt + KCV khi bat VFS)"]
    DBDIR --> DB4["chat_core.db.enc.tmp (Staging Encrypt-in-Place, doi >= 2x DB + 16 MiB)"]

    MCDIR --> MC1["<media_id>_file_<name> (Tep trong sandbox)"]
    MCDIR --> MC2["<media_id>_thumb_<name> & thumb_<uuid>.jpg (Anh thu nho)"]
    MCDIR --> MC3["avatars/<media_id>.jpg (Anh dai dien, conversation_id=NULL)"]
    MCDIR --> MC4["*.part (Tep tai do dang / mo coi)"]
```

### 1.3. Ma trận lỗ hổng trọng yếu (`STO-01`..`STO-08`)

| Mã | Mức độ | Vị trí mã nguồn chính xác | Chi tiết lỗi & Tác động thực tế |
| :--- | :--- | :--- | :--- |
| **STO-01** | **P0 (Silent Evict & Bug)** | [phase4_disk_probe.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/phase4_disk_probe.rs#L71-L108), [phase4_storage.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/phase4_storage.rs#L169-L246), [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L132-L147), [low_storage_banner.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/storage/low_storage_banner.dart#L71-L87) | `get_storage_health()`, `check_storage_pressure()`, `download_media_file()` tự động xóa ngầm khi `< 50 MiB`; nút banner xóa 1 chạm không hỏi; `evict_media_cache_for_low_storage()` (`L224`) kẹp `probe_bytes = before.min(50 MiB - 1)` nên chỉ xóa tối đa `~14 MiB`; `evict_media_cache_lru()` (`api/media.rs:143-147`) cũng xóa thẳng không lọc TTL 14d hay sandbox guard (`HRK-W51-06`). |
| **STO-02** | **P0 (Mất tệp gốc)** | [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L51-L164), [low_disk.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/low_disk.rs#L193-L204), [cache.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/cache.rs#L87-L108) | `upload.rs` lưu đường dẫn file gốc ngoài sandbox vào `media_cache.local_path`; cả `low_disk.rs` lẫn `cache.rs` gọi `fs::remove_file` không kiểm tra containment/symlink → nguy cơ xóa mất tệp gốc của người dùng. |
| **STO-03** | **P0 (Mất vĩnh viễn > 14d)** | [migrations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/migrations.rs#L183-L197), [low_disk.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/low_disk.rs#L75-L103), `presign_handlers.rs:182-186` | Server xóa media tin nhắn sau `14 ngày` (avatar không hết hạn). `media_cache` thiếu cột TTL/scope/pinned; LRU xóa **tệp cũ nhất trước** → xóa đúng tệp `>= 14 ngày` gây mất vĩnh viễn! |
| **STO-04** | **P0 (Mù cảnh báo Mobile)** | [phase4_disk_probe.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/phase4_disk_probe.rs#L54-L66), [phase4_disk_probe.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/phase4_disk_probe.rs#L136-L169), `phase4_state.rs:34` | `probe_os_available_bytes()` gọi `fsutil`/`df -Pk` hỏng trên iOS sandbox & không ổn định trên Android SELinux, rồi fallback im lặng về `512 MiB`. |
| **STO-05** | **P1 (Thiếu phân tích)** | [phase4_storage.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/phase4_storage.rs#L299-L313), [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L153-L159), `storage_security_page.dart:56-116` | Chỉ có `SUM(media_cache.size_bytes)`; thiếu `chat_core.db` + `-wal` + `freelist`, thiếu tách loại media, dung lượng theo phòng, và file mồ côi (`.part`, `media_staging/*` > 1h). |
| **STO-06** | **P1 (Bảo trì & ENOSPC)** | [system.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/system.rs#L114-L129), [worker.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/worker.rs#L340-L355), [encrypt_migration.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/encrypt_migration.rs#L43-L57), [phase4_backup.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/phase4_backup.rs#L28-L86), [settings_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/settings/settings_page.dart#L258-L281) | `run_idle_maintenance` báo sai `reclaimed_bytes = checkpointed_pages * 4096` và nhãn UI gây hiểu nhầm; thiếu guard dung lượng trống trước `Encrypt-in-Place`, `export_encrypted_backup`, **`import_encrypted_backup`**, **`lan_transfer_start_receiver`** và full `VACUUM` (`HRK-W51-06`). |
| **STO-07** | **P1 (iOS 2.23 & Privacy)** | [platform_storage_paths.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/sdk/platform_storage_paths.dart#L152-L171), [auth.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/auth.rs#L74-L181), [auth.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/auth.rs#L257-L276) | `media_cache` iOS thiếu `NSURLIsExcludedFromBackupKey` (App Store Guideline 2.23); `delete_account` không xóa `chat_core.db` & `media_cache`; `auth_logout`/`auth_login` giữ nhầm `device_id` & DB của tài khoản trước. |
| **STO-08** | **P2 (Chính sách ngưỡng)** | [low_disk.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/low_disk.rs#L14-L47), [low_storage_banner.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/storage/low_storage_banner.dart#L28-L31) | Chỉ có 1 ngưỡng cứng `< 50 MiB`, thiếu cảnh báo 3 cấp, thiếu hạn mức cache và chế độ mặc định `Luôn hỏi trước khi giải phóng`. |

---

## 2. Các Quyết Định Kiến Trúc Cốt Lõi (Deep Architectural Decisions — ADRs)

### 2.1. ADR-S1 — Sandbox Containment Guard Chuẩn Windows/POSIX (`STO-02`, `HRK-W51-06`)

Tạo 1 cổng xóa duy nhất `safe_remove_sandboxed_file(cache_dir: &Path, candidate: &Path) -> Result<u64, StorageError>` tại `core-sdk/src/storage/sandbox_fs.rs`, bắt buộc dùng ở **mọi** điểm xóa (`low_disk.rs`, `media/transfer/cache.rs`, `storage_cleanup.rs`):
1. **Nguồn dữ liệu sạch**: `upload.rs` luôn sao chép tệp vào `media_cache_dir_path` trước khi lưu `media_cache.local_path`.
2. **Kiểm tra 5 lớp chống vượt sandbox trên cả Windows & POSIX (`HRK-W51-06`)**:
   - **Bước 1 (Chuẩn hóa verbatim Windows an toàn)**: Xử lý tiền tố **`\\?\UNC\` → `\\` TRƯỚC khi cắt `\\?\`** (tránh lỗi biến `\\?\UNC\server\share` thành `UNC\server\share`).
   - **Bước 2 (Kiểm tra symlink từng thành phần)**: Không chỉ kiểm tra tệp đích mà duyệt từng đoạn đường dẫn con bên dưới `cache_dir` gọi `fs::symlink_metadata` — từ chối tuyệt đối bất kỳ symlink / junction / reparse point nào.
   - **Bước 3 (Canonicalize & So sánh `Component` không phân biệt hoa-thường trên Windows)**: Trong Rust, `Path::starts_with` phân biệt hoa-thường kể cả trên Windows (`c:\` ≠ `C:\`). Do đó trên `#[cfg(windows)]` bắt buộc so sánh tiền tố `canon_candidate` với `canon_cache_dir` theo từng `Component` bằng `eq_ignore_ascii_case` (hoặc chuỗi UTF-16 lowercase), và khẳng định `canon_candidate != canon_cache_dir`.
   - **Bước 4 (Từ chối an toàn với hàng legacy trỏ ra ngoài)**: Nếu vi phạm containment, **không gọi `fs::remove_file`**, chỉ đặt `local_path = NULL` trong SQLite và ghi cảnh báo Zero-PII.
   - **Bước 5**: Đo `meta.len()` rồi gọi `fs::remove_file`, trả số byte thực sự thu hồi.

---

### 2.2. ADR-S2 — Tách Biệt `Inspect` (Read-Only), `Consent-First Execute` & `migrations_v3.rs` (`BLK-W51-01/04`, `HRK-W51-06`, `STO-01/03/05`)

1. **Triệt tiêu 100% xóa ngầm trong API đọc & khóa cổng `evict_media_cache_lru` (`STO-01`, `HRK-W51-06`)**:
   - Gỡ toàn bộ `probe_and_evict_if_low_disk` / `evict_lru_media_if_low_disk` khỏi `get_storage_health()`, `download_media_file()` và `check_storage_pressure()` (khi `storage_cleanup_mode == "ASK_BEFORE_FREE"` — mặc định).
   - **Khóa cổng `evict_media_cache_lru` (`api/media.rs:143-147` & `cache.rs:25-52`)**: Bắt buộc chỉ chọn các hàng `recoverable_under_14d` (`(usage_scope = 'AVATAR' OR expires_at_ms > now_ms + 86_400_000) AND pinned = 0`) và xóa duy nhất qua `safe_remove_sandboxed_file`.
   - Cấu hình mặc định trong `local_meta`: `storage_cleanup_mode = "ASK_BEFORE_FREE"`, `media_cache_quota_bytes = "524288000"` (`500 MiB`).
2. **`inspect_storage_breakdown(host_available_bytes: Option<u64>)` (100% Read-Only)**:
   - Đo kích thước thực trên đĩa của `chat_core.db` + `-wal` + `-shm` + `.keymeta`, đọc `PRAGMA page_count`/`freelist_count`/`page_size` → tính `sqlite_reclaimable_bytes`.
   - Quét kết hợp `media_cache` + `media_cache_dir_path` + `<OS_Cache>/media_staging/` (tệp cũ hơn `1 giờ` theo `MED-W51-03`) → trả chi tiết `images_bytes`, `videos_bytes`, `audio_bytes`, `documents_bytes`, `thumbnails_bytes`, `orphans_and_temp_bytes`, `per_conversation`, và tách rõ:
     - **`recoverable_under_14d`**: `AVATAR` hoặc `MESSAGE` có `expires_at_ms > now_ms + 24h` *(buffer lệch đồng hồ 24 giờ)*.
     - **`local_only_over_14d`**: `MESSAGE` có `expires_at_ms <= now_ms + 24h` hoặc `expires_at_ms IS NULL` *(fail-safe cho dữ liệu cũ)*.
   - Tính 3 cấp cảnh báo: `Critical` (`< 50 MiB`), `Warning` (`< 200 MiB` hoặc `< 2 × (DB + WAL) + 16 MiB`), `Info` (`< 500 MiB` hoặc vượt hạn mức cache), `None`.
3. **`execute_storage_cleanup(plan: StorageCleanupPlanDto)` (Chỉ chạy sau Consent Gate)**:
   - 4 cờ độc lập: `clean_orphans_and_temp` (gồm `.part` + `media_staging/` > 1h), `clean_recoverable_media_under_14d`, `clean_local_only_media_over_14d` *(bắt buộc `explicit_permanent_loss_ack == true`)*, `optimize_sqlite_in_place`, kèm `conversation_id_filter: Option<String>`. Không kẹp `50 MiB - 1`, bảo toàn 100% bảng `messages` & `fts_messages`.
4. **Chiến lược `migrations_v3.rs` — 12-Step Table Rebuild (`BLK-W51-01`, `BLK-W51-04`)**:
   - SQLite **không hỗ trợ `ALTER COLUMN DROP NOT NULL`**, trong khi `media_cache.conversation_id` ở `v1` đang là `TEXT NOT NULL REFERENCES conversations(id)`.
   - Vì vậy `core-sdk/src/storage/migrations_v3.rs` (chạy ở **Sub-Wave 5.1B**, nâng `CURRENT_SCHEMA_VERSION = 3`) thực hiện **12-step table rebuild nguyên tử trong 1 giao dịch `IMMEDIATE`**:
     1. Tạo `media_cache_v3` (`WITHOUT ROWID`) với **`conversation_id TEXT`** *(nullable — hợp lệ với `FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE CASCADE` khi `NULL` cho `AVATAR`!)* và thêm 7 cột mới: `media_kind TEXT NOT NULL DEFAULT 'FILE'`, `usage_scope TEXT NOT NULL DEFAULT 'MESSAGE'`, `origin_kind TEXT NOT NULL DEFAULT 'DOWNLOADED'`, `expires_at_ms INTEGER`, `sha256_hex TEXT`, `is_encrypted INTEGER NOT NULL DEFAULT 0`, `pinned INTEGER NOT NULL DEFAULT 0`.
     2. `INSERT INTO media_cache_v3 (...) SELECT ... FROM media_cache;`, `DROP TABLE media_cache;`, `ALTER TABLE media_cache_v3 RENAME TO media_cache;`.
     3. Tạo lại `idx_media_cache_lru` và `PRAGMA user_version = 3;`.
   - **Tương thích `BackupPayload`**: `archive.rs` giữ `BACKUP_PAYLOAD_FORMAT_VERSION: u32 = 2` (tách khỏi `CURRENT_SCHEMA_VERSION = 3`) và kiểm tra `1..=CURRENT_SCHEMA_VERSION` trong `merge_snapshot_into_db`, nên backup/LAN tương thích 2 chiều `v2 ↔ v3`.

---

### 2.3. ADR-S3 — Native 5-OS Disk Free Probe (`STO-04`, `0` `unsafe` Rust)

Mở rộng kênh `chat.videocall/platform_storage` trên đủ 5 OS:
- **Android (`PlatformStorageChannel.kt`)**: `StatFs(path).availableBytes`.
- **iOS & macOS (`PlatformStorageChannel.swift` — tách riêng khỏi `AppDelegate.swift` theo `LOW-W51-01`)**: `URL.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])`.
- **Windows (`flutter_window.cpp`)**: `GetDiskFreeSpaceExW(path, &freeBytesAvailableToCaller, ...)`.
- **Linux (`my_application.cc`)**: `statvfs(path, &buf)` → `f_bavail * f_frsize`.
- Khi kênh native không có (thuần unit test), trả `disk_probe_source = "FALLBACK"` để UI báo trung thực thay vì giả lập `"512 MB"`.

---

### 2.4. ADR-S4 — Vòng Đời SQLite, Headroom Guard (`QuotaExceeded`) & Vệ Sinh Tài Khoản (`BLK-W51-02`, `HRK-W51-06`, `MED-W51-04`, `STO-06/07`)

1. **Tối ưu SQLite không khóa Single-Writer & Đo `reclaimed_bytes` thật (`MED-W51-04`, `STO-06`)**:
   - **Không chạy 20 vòng `incremental_vacuum` đồng bộ bên trong Single-Writer thread!** Giữ mỗi lệnh `writer.run_incremental_vacuum_step(512)` là 1 bước đơn lẻ ngắn trong `writer/maintenance_ops.rs` (truyền `db_path` vào writer để đo kích thước đĩa thật `size(db) + size(wal)` trước/sau).
   - Đặt vòng lặp tối đa `20` bước (tối đa `~40 MiB`/lượt) ở tầng **`async` bên ngoài** (`system.rs` / `storage_cleanup.rs`), xen kẽ `tokio::task::yield_now().await` sau mỗi bước và **dừng ngay lập tức nếu `rt.call_state().has_active_call()`** hoặc `freelist_count == 0`.
   - Khóa cứng full `VACUUM;` trừ khi `available_bytes >= 2.2 * (db_bytes + wal_bytes)`.
2. **Pre-Flight Headroom Guard dùng `CoreErrorCode::QuotaExceeded` (`BLK-W51-02`, `HRK-W51-06`)**:
   - Tập trung tại `core-sdk/src/api/phase4_headroom.rs` (`~90` LOC), **bảo toàn 100% 17 mã lỗi canonical** trong `core-sdk/src/api/error.rs` bằng **`CoreErrorCode::QuotaExceeded`** + **`user_hint_key = "error.storage.insufficient_headroom"`** (không thêm biến thể thứ 18!):
     - `enable_encrypted_db()` & `export_encrypted_backup()`: đòi `available_bytes >= 2 * (db_bytes + wal_bytes) + 16 MiB`.
     - `import_encrypted_backup()`: đòi `available_bytes >= 2 * backup_file_bytes + 16 MiB`.
     - `lan_transfer_start_receiver()`: đòi `available_bytes >= 2 * qr.total_bytes + 16 MiB`.
3. **iOS iCloud Exclusion (`STO-07`)**: Trong `PlatformStorageChannel.swift` (iOS/macOS), gắn `isExcludedFromBackup = true` cho `media_cache/` và `ios_nse_spool/` ngay khi khởi tạo (đáp ứng App Store Guideline 2.23).
4. **Quy trình `wipe_and_reopen_local_storage` an toàn khóa tệp Windows & bảo toàn phiên User B (`HRK-W51-06`, `STO-07`)**:
   - **Chống `OS error 32` (`ERROR_SHARING_VIOLATION`) trên Windows**: Mọi thao tác xóa `chat_core.db*` bắt buộc đi qua hàm `wipe_and_reopen_local_storage` trong `runtime_bootstrap.rs` theo đúng trình tự đã kiểm chứng ở `reopen_runtime_with_encryption_key` ([runtime_bootstrap.rs:99-109](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/runtime_bootstrap.rs#L99-L109)):
     1. Thực hiện `swap_runtime(None)` → gọi `old_rt.shutdown().await` → `drop(old_rt)` (không giữ `Arc<CoreRuntime>` trên stack gọi!).
     2. Chờ `weak_old.strong_count() == 0` (vòng 50 × 10ms) để đóng sạch Single-Writer, 4 kết nối `SqliteReadOnlyPool` và task nền `run_sdk_event_bridge`.
     3. Xóa sạch `chat_core.db`, `-wal`, `-shm`, `.keymeta`, toàn bộ tệp trong `canonical_media_cache_dir`, `ios_nse_spool/` và `media_staging/`.
     4. Mở lại runtime & DB trắng sạch.
   - **Trường hợp `delete_account()` (`auth.rs:257-276`)**: Sau khi server trả `204 No Content`, xóa toàn bộ `SecretStore` (refresh token, DB key, E2EE keys) rồi gọi `wipe_and_reopen_local_storage`.
   - **Trường hợp `auth_logout()` & Đổi tài khoản tại `auth_login()`/`auth_register()` (`HRK-W51-06`)**:
     - Trong `auth_logout()`: xóa `META_CURRENT_USER_ID` và **`META_DEVICE_ID`** (và `http.clear_device_id()`) để không bao giờ gửi lại `device_id` của User A khi User B đăng nhập.
     - Trong `auth_login()`/`auth_register()`: đọc `prev_owner = local_meta['db_owner_user_id']`; sau khi gọi HTTP nhận `resp` cho `new_user_id`: nếu `prev_owner.is_some_and(|old| old != resp.user.id)`:
       1. **Trích giữ tạm trong RAM bộ phiên mới của User B** (`access_token`, `refresh_token`, `resp.user`, `resp.device_id`) trước khi dọn;
       2. Xóa các khóa `SecretStore` cũ của User A + gọi `wipe_and_reopen_local_storage` (đóng hết lock DB trước khi xóa!);
       3. Nạp lại bộ phiên của User B vào runtime/DB trắng mới mở và ghi `local_meta['db_owner_user_id'] = resp.user.id`.
     - Nếu `prev_owner == Some(resp.user.id)` (đăng nhập lại đúng tài khoản cũ) → giữ nguyên 100% lịch sử offline cục bộ!

---

## 3. Hợp Đồng UX Cảnh Báo 3 Cấp & Hộp Thoại Hỏi Trước Khi Giải Phóng

Tích hợp `#218` từ `@ui-ux-preview` cùng bản vá vị trí Shell cho Mobile `< 720px` (`HRK-W51-05`) và đồng bộ `locale` (`LOW-W51-02`):

1. **Vị trí gắn Banner Cảnh báo Mức 2 & Mức 3 cho ĐỦ 5 OS (`HRK-W51-05`)**:
   - Vì [router.dart:68-75,192-198](file:///D:/Project/Idea/chat_videocall/client/lib/app/router.dart#L68-L75) không dùng `AdaptiveWorkspaceShell` trên màn hình `< 720px` (toàn bộ điện thoại Android/iOS/MuMuPlayer), **gắn dải cảnh báo dung lượng duy nhất tại `AppThemeShell` (`client/lib/app/app_theme_shell.dart`)** khi `authSessionProvider != null && !currentPath.startsWith('/calls/')` và gỡ bỏ mọi bản sao `LowStorageBanner` lặp ở `AdaptiveWorkspaceShell` / `ChatRoomPage`.
   - **Quy tắc chống chồng 3 banner**: Khi đang hiển thị `ActiveCallReturnBar` hoặc `ActiveSfuRoomBanner`, tạm ẩn cảnh báo Mức 2 (`< 200 MiB`); chỉ giữ Mức 3 (`< 50 MiB`) dạng 1 dòng gọn bên dưới khi thật sự nguy cấp.
   - Truyền nhất quán `locale: resolveAppLocale(context)` xuống `LowStorageBanner`, `StorageCleanupConsentDialog` và `StorageManagementPage` (`LOW-W51-02`).
2. **Màn hình `"Quản lý dung lượng & Dữ liệu"` (`StorageManagementPage`)**:
   - Stacked Bar 6 nhóm (`12dp`, thuần Flutter `Row`, `0` thư viện biểu đồ): **CSDL Tin nhắn** (gắn khóa *"Được bảo vệ — không bao giờ tự xóa"*), **Ảnh**, **Video**, **Tệp & Âm thanh**, **Thumbnail & Tệp tạm**, **Trống thiết bị**.
   - Huy hiệu tách rõ **`Có thể tải lại (< 14 ngày)`** vs **`Chỉ còn trên máy (>= 14 ngày — xóa là mất vĩnh viễn!)`** + nút phụ **`"Sao lưu trước"`**.
   - Danh sách **Dung lượng theo từng cuộc trò chuyện** (chạm để mở Consent Dialog lọc theo phòng).
   - Thẻ **`"Tối ưu CSDL SQLite (không xóa tin nhắn)"`** hiển thị dung lượng `formatFileSize()` (thay nhãn `'Chạy bảo trì bộ nhớ đệm'` ở `settings_page.dart:270-280`).
   - Cài đặt hạn mức (`250 MB` | **`500 MB` (Mặc định)** | `1 GB` | `Không giới hạn`) & chế độ xử lý (**`Luôn hỏi trước khi giải phóng (Mặc định)`** vs opt-in `Tự dọn ảnh & tệp tạm < 14 ngày`).
3. **3 Cấp Cảnh báo (`500 MB / 200 MB / 50 MB`) & Hộp thoại `StorageCleanupConsentDialog`**:
   - **Mức 1 (`info`, `< 500 MiB` hoặc vượt quota)**: Badge Settings + inline card ẩn tạm 24h → `"Xem & dọn dẹp"`.
   - **Mức 2 (`warning`, `< 200 MiB` hoặc thiếu `2× DB`)**: Top strip `AppThemeShell` → `"Xem & Chọn giải phóng"` (0 xóa ngay).
   - **Mức 3 (`storageCritical`, `< 50 MiB`)**: `LowStorageBanner` tại `AppThemeShell`, tạm dừng auto-download & backup, CTA `"Chọn mục giải phóng..."` mở Consent Dialog.
   - **`StorageCleanupConsentDialog`** (BottomSheet `< 720px` / Dialog `480dp` `>= 720px`):
     1. `[x]` Tệp tạm, `.part`, `media_staging/` > 1h & thumbnail dư thừa *(An toàn 100%)*
     2. `[x]` Ảnh & tệp còn trên máy chủ (`< 14 ngày`) *(Có thể tải lại)*
     3. `[ ]` *(mặc định **KHÔNG** tích!)* Ảnh & tệp đã hết hạn trên máy chủ (`>= 14 ngày`) — nhấn đỏ `errorContainer` + **"Cảnh báo: Xóa là mất vĩnh viễn!"** + nút **`"Sao lưu trước"`** + yêu cầu xác nhận lớp 2 `showAdaptiveConfirmDialog(isDestructive: true)` khi bấm giải phóng.
     4. `[x]` Nén & tối ưu CSDL SQLite *(Bảo toàn 100% tin nhắn chữ & FTS5)*.
     - Dòng tóm tắt `liveRegion: true`: **"Sẽ giải phóng ~`<A>` MB. Toàn bộ tin nhắn chữ được bảo toàn 100%."**

---

## 4. Lộ Trình Triển Khai Phân Pha (`S-Phase 1` & `S-Phase 2`)

| Pha | Đợt triển khai | Phạm vi & Lỗ hổng đóng |
| :--- | :--- | :--- |
| **S-Phase 1 — Vá Khẩn Cấp An Toàn Dữ Liệu & Consent Gate** | **Sub-Wave 5.1B** *(gộp cùng Request B `M1`, SQLite `v3`, 1 lần regen FRB)* | Gỡ 100% silent auto-evict + vá bug kẹp `50 MiB - 1` + khóa `evict_media_cache_lru`; `sandbox_fs.rs` (`\\?\UNC\`, symlink từng đoạn, Windows case-insensitive `Component`); `migrations_v3.rs` 12-step rebuild (`conversation_id` nullable + 7 cột); Native 5 OS `getAvailableDiskBytes`; `phase4_headroom.rs` (`QuotaExceeded` guard cho Encrypt/Export/Import/LAN); sửa `reclaimed_bytes` thật + async `incremental_vacuum` loop; iOS `NSURLIsExcludedFromBackupKey` + `wipe_and_reopen_local_storage` (delete account + đa tài khoản bảo toàn token User B); gắn banner 3 cấp tại `AppThemeShell` + `StorageCleanupConsentDialog`. (`STO-01..04, 06, 07`) |
| **S-Phase 2 — Dashboard Toàn Diện, Per-Room & Auto-Idle** | Wave 5.2 | Hoàn thiện `StorageManagementPage` (Stacked Bar 6 nhóm, TTL 14d badges, Per-Conversation cleanup, cài đặt quota & opt-in auto-clean `< 14d`); lịch idle SQLite tự động (tạm dừng khi có cuộc gọi); đổi nhãn bảo trì ở `SettingsPage` + đồng bộ `settings_test.dart:99,110`. (`STO-05, STO-08`) |

---

## 5. Bản Thiết Kế Phân Chia File (`<= 400` LOC, VSA/FSD) & Ma Trận Kiểm Thử

Mọi số liệu baseline và module con đã chốt kín theo `BLK-W51-03` & `LOW-W51-01`:

| Tầng / Slice | Tệp tạo mới / sửa đổi (Baseline LOC thật → Dự kiến) | Ghi chú giữ `<= 400` LOC |
| :--- | :--- | :--- |
| **`core-sdk` Storage (`core-sdk/src/storage/`)** | `sandbox_fs.rs` *(mới, `~140`)*, `migrations_v3.rs` *(mới, `~95`)*, `storage_breakdown.rs` *(mới, `~260`)*, `storage_cleanup.rs` *(mới, `~240`)*, mở rộng `writer/maintenance_ops.rs` *(tạo ở 5.1A, `~90 → ~170`)*; sửa `migrations.rs` (`241 → ~255`), `low_disk.rs` (`224 → ~210`), `encrypt_migration.rs` (`154 → ~165`), `writer/{mod,worker}.rs` (`<= 375 / <= 355`) | Tách `maintenance_ops.rs` bảo đảm `writer/mod.rs` (`363`d) và `writer/worker.rs` (`355`d) luôn dưới `380` LOC; `0` `unsafe`. |
| **`core-sdk` API (`core-sdk/src/api/`)** | **`phase4_headroom.rs`** *(mới, `~95`)*; sửa `phase4_backup.rs` (`388 → ~394`), `phase4_storage.rs` (`329 → ~310`), `phase4_disk_probe.rs` (`211 → ~170`), `dto_phase4.rs`, `system.rs` (`164 → ~195`), `auth.rs` (`276 → ~315`), `runtime_bootstrap.rs` (`333 → ~375`), `media.rs` | `phase4_headroom.rs` giữ `phase4_backup.rs` (`388`d) an toàn dưới `395` LOC (chỉ chèn 1 dòng gọi guard tại 3 hàm Export/Import/LAN Receive). |
| **Native 5 OS** | `PlatformStorageChannel.kt` (`+35`), **`PlatformStorageChannel.swift`** *(mới cho iOS & macOS, `~75` — `LOW-W51-01`)*, `flutter_window.cpp` (`+30`), `my_application.cc` (`+30`) | Tách `PlatformStorageChannel.swift` khỏi `AppDelegate.swift`; gắn `isExcludedFromBackup = true`. |
| **Flutter FSD (`client/lib/`)** | `shared/l10n/l10n_storage_messages.dart` *(FSD 1, `~140`)*, `entities/storage/storage_management_entities.dart` *(FSD 2, `~180`)*, `features/storage/storage_pressure_controller.dart` *(FSD 3, `<= 280`)*, `widgets/storage/{storage_breakdown_card,storage_cleanup_consent_dialog,storage_conversation_usage_list}.dart` *(FSD 4, mỗi file `<= 250`)*, `widgets/storage/low_storage_banner.dart` *(sửa)*, `pages/storage/storage_management_page.dart` *(FSD 5, `~260`)*, **`app/app_theme_shell.dart`** *(FSD 6 — `HRK-W51-05`)*, sửa `settings_page.dart` (`343 → ~355`), `storage_security_page.dart` | Gắn cảnh báo 3 cấp duy nhất tại `app/app_theme_shell.dart` (phủ cả `< 720px` lẫn `>= 720px`); gỡ banner lặp ở trang con. |

### 5.2. Ma trận kiểm thử bắt buộc & Danh sách Test Cũ Cần Cập Nhật (`MED-W51-05`)
- **Containment & Zero Silent Evict (`core-sdk`)**:
  1. `safe_remove_sandboxed_file` chặn đường dẫn ngoài sandbox, `..`, symlink/reparse point ở cả tệp đích lẫn thư mục trung gian, xử lý `\\?\UNC\` và `c:\` vs `C:\` trên Windows.
  2. `get_storage_health()`, `check_storage_pressure(10 MiB)` (mặc định `ASK_BEFORE_FREE`), `download_media_file()` xóa đúng **`0` tệp**.
  3. `evict_media_cache_lru` & `execute_storage_cleanup` không bao giờ chạm tệp `>= 14 ngày` nếu thiếu `explicit_permanent_loss_ack == true`, không kẹp `14 MiB`, dọn `media_staging/` > 1h, bảo toàn `100%` `messages` & `fts_messages`.
- **SQLite, Headroom & Account Wipe (`core-sdk`)**:
  1. `migrations_v3.rs` migrate sạch từ DB `v2` (có sẵn dữ liệu `media_cache`) sang `v3` với `conversation_id` nullable; insert dòng `AVATAR` (`conversation_id = NULL`) thành công 100% với `PRAGMA foreign_keys = ON`.
  2. `enable_encrypted_db`, `export_encrypted_backup`, `import_encrypted_backup`, `lan_transfer_start_receiver` trả `CoreErrorCode::QuotaExceeded` (`error.storage.insufficient_headroom`) khi thiếu chỗ trống.
  3. Vòng async `incremental_vacuum` trả `reclaimed_bytes` khớp hiệu số đĩa thực và dừng sớm khi có cuộc gọi đang hoạt động.
  4. `delete_account` xóa sạch DB + `media_cache` (0 lỗi Windows lock `OS error 32`); `auth_logout` + `auth_login` User B xóa sạch dữ liệu User A **nhưng giữ nguyên token mới của User B** và không gửi lại `device_id` User A.
- **Flutter Unit & Widget Tests**:
  1. `AppThemeShell` hiển thị cảnh báo Mức 2 & Mức 3 trên **cả Mobile `390px` lẫn Desktop `1280px`**, không chồng 3 banner khi đang có `ActiveCallReturnBar`, đồng bộ `locale: resolveAppLocale(context)`.
  2. `StorageCleanupConsentDialog`: mục #3 (`>= 14d`) mặc định unchecked, tích mục #3 kích hoạt xác nhận lớp 2 `isDestructive: true`, nút Xác nhận khóa khi chưa tích mục nào.
- **Cập nhật đồng bộ test hiện hữu (`MED-W51-05`)**:
  - Rust: cập nhật các test trong `core-sdk/src/api/phase4_tests.rs` và `core-sdk/src/api/phase4_wave4c_tests.rs` trước đây kỳ vọng `check_storage_pressure`/`get_storage_health` tự xóa ngầm khi `< 50 MiB` sang kiểm chứng chế độ mặc định `ASK_BEFORE_FREE` (`0` xóa ngầm) + gọi `execute_storage_cleanup` (hoặc opt-in) để giải phóng.
  - Flutter: cập nhật `client/test/features/settings/settings_test.dart:99,110` khớp nhãn mới `"Tối ưu CSDL SQLite (không xóa tin nhắn)"` và chuỗi `formatFileSize()`.
