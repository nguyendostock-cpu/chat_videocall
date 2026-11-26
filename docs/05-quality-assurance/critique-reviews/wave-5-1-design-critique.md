# Báo Cáo Kiểm Toán Độc Lập & Phản Biện Thiết Kế Wave 5.1 (`wave-5-1-design-critique.md`) — `[APPROVED FOR GATE]`

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Đa nền tảng 5 OS (Android, iOS, Windows, macOS, Linux)
- **Đợt thẩm định**: **Wave 5.1 Design Council — Gate 2 Independent Architecture & AppSec Critique (Vòng 1 `#223` → Tái Thẩm Định Vòng 2 sau `#225`)**
- **Vai trò thực hiện**: `critic-preview` (*Independent Devil's Advocate & Principal Architecture/AppSec Critic* — chế độ **100% chỉ-đọc mã nguồn**, `0` sửa source code)
- **Ngày hoàn tất**: `2026-11-26`
- **Trạng thái phán quyết cuối cùng**: ✅ **`[APPROVED FOR GATE]`** (`0 Blocker` · `0 High Risk` · `0 Medium` · `2 Low Implementation Guardrails`)
- **Hồ sơ RFC đã kiểm chứng chéo 100% với mã nguồn thực tế (`CR = 0` xác nhận trên cả 3 tệp)**:
  1. **Request A (`Sub-Wave 5.1A`)**: [message-preview-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/message-preview-architecture.md) (`303` dòng, `CR = 0` — *Sửa rò rỉ JSON `call_id` & Typed Conversation Preview*)
  2. **Request B (`Sub-Wave 5.1B` → `M2`/`M3`)**: [media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md) (`176` dòng, `CR = 0` — *Đính kèm & Gửi/Nhận/Xem Tệp & Ảnh 5 OS*)
  3. **Request C (`Sub-Wave 5.1B` → `S-Phase 2`)**: [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md) (`201` dòng, `CR = 0` — *Quản lý SQLite + File + Ảnh Client, Cảnh báo 3 Cấp & Hỏi Trước Khi Giải Phóng*)
- **Đối chứng mã nguồn thực tế**: `Cargo.toml`, `Cargo.lock`, `clippy.toml`, [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1), `server/common/`, `server/gateway/`, `core-sdk/src/`, `client/lib/`, `client/{android,ios,macos,windows,linux}/`, `client/test/`.

---

## 1. Phán Quyết Tổng Thể Sau Tái Thẩm Định Vòng 2 (Gate 2 Re-Review Verdict)

> ### ✅ PHÁN QUYẾT CUỐI CÙNG: **`[APPROVED FOR GATE]`**
>
> Sau vòng phản biện độc lập thứ nhất (`#223` — `[REVISE REQUIRED]`), `@tech-lead-preview` (`#225`) đã khắc phục **thực chất, chính xác và đồng bộ 100% (`18/18` hạng mục)** toàn bộ **4 lỗi chặn cổng 🔴 `Blocker` (`BLK-W51-01..04`)**, **6 rủi ro cao 🟠 `High Risk` (`HRK-W51-01..06`)**, **5 điểm tinh chỉnh 🟡 `Medium` (`MED-W51-01..05`)** và **3 điểm hoàn thiện 🟢 `Low` (`LOW-W51-01..03`)** xuyên suốt cả 03 bản RFC mà không phát sinh bất kỳ mâu thuẫn chéo hay vi phạm chính sách nào.
>
> Bộ 03 RFC của **Wave 5.1 (`Sub-Wave 5.1A` → `Sub-Wave 5.1B`)** hiện đạt **`0` Blocker · `0` High Risk · `0` Medium** (kèm **2 lưu ý bảo vệ thực thi nhẹ `LOW-W51-R2-01..02`** không chặn cổng), đủ điều kiện kỹ thuật, bảo mật, quyền riêng tư và kỷ luật kiến trúc (`<= 400` LOC, FSD 6 tầng, VSA SQL isolation, `0` crate ngoài `Cargo.lock`) để trình duyệt **Gate 2** và mở khóa triển khai.

### Bảng Tổng Hợp Trạng Thái Vòng 1 → Vòng 2

| Phân loại | Vòng 1 (`#223`) | Vòng 2 (Hiện tại) | Kết Quả Đối Chiếu Trực Tiếp Mã Nguồn & Liên-RFC |
| :--- | :---: | :---: | :--- |
| 🔴 **Blocker (`BLK`)** | `4` (`BLK-W51-01..04`) | **`0`** | **Đã đóng `4/4` (`VERIFIED CLOSED`)** — Tái dùng `'SEND_MEDIA'` khớp `CHECK` `outbox_queue`; `migrations_v3.rs` 12-step rebuild nullable `conversation_id` + 7 cột; dùng `ring::aead::CHACHA20_POLY1305` + `SystemRandom` + GIF 10-byte parser (`0` crate mới) + `CoreErrorCode::QuotaExceeded` + macOS `DebugProfile.entitlements`; tách đủ 8 submodule giữ 100% file `<= 400` LOC; khóa lộ trình `Sub-Wave 5.1A` (`v2`, `0` FRB diff) → `Sub-Wave 5.1B` (`v3`, `1` FRB regen) & `BACKUP_PAYLOAD_FORMAT_VERSION = 2`. |
| 🟠 **High Risk (`HRK`)** | `6` (`HRK-W51-01..06`) | **`0`** | **Đã đóng `6/6` (`VERIFIED CLOSED`)** — Phân xử Tầng (a) vs (b) theo `created_at_ms` & lọc permanent-failed; gán thẳng `None` khi phòng trống + `edit_decrypt.rs` cho E2EE offline edit + `upsert_user_cache` khi thêm thành viên; ưu tiên `$LanIps[0]` & khóa 3 điều kiện Bearer JWT; thêm `ImageGuardScope::Avatar`, biên `AEAD_MAX_OVERHEAD_BYTES`, lưu khóa media E2EE cục bộ ở cả sender/receiver & bảo toàn tag TIFF `0x0112` `Orientation` ở `HD`; chuyển banner lên `AppThemeShell` phủ đủ `< 720px` & `>= 720px`; `wipe_and_reopen_local_storage` an toàn lock Windows + giữ phiên User B + xóa `META_DEVICE_ID` + `sandbox_fs.rs` 5 lớp + khóa `evict_media_cache_lru` & headroom guard Import/LAN. |
| 🟡 **Medium (`MED`)** | `5` (`MED-W51-01..05`) | **`0`** | **Đã đóng `5/5` (`VERIFIED CLOSED`)** — Suy diễn `outcome = completed` khi `duration_secs > 0` trên JSON cụt 120 ký tự; lọc `U+2028/2029` & Bidi overrides; dọn `media_staging/` khi hủy & `> 1h`; vòng `async` `incremental_vacuum` có yield + dừng khi gọi + đo `db_path` thật; liệt kê đầy đủ test cũ cần đồng bộ. |
| 🟢 **Low / Guardrail** | `3` (`LOW-W51-01..03`) | **`2` (`LOW-W51-R2-01..02`)** | **Đã đóng `3/3` Vòng 1** (`PlatformStorageChannel.swift`, `resolveAppLocale`, trần kéo-thả Desktop). Ghi nhận 2 guardrail nhỏ hỗ trợ Dev khi viết code — **không chặn Gate 2**. |

---

## 2. Xác Minh Đóng Từng Hạng Mục Vòng 1 (`18/18 VERIFIED CLOSED`)

### 2.1. Xác Minh Nhóm `Blocker` (`4/4 VERIFIED CLOSED`)

1. ✅ **`BLK-W51-01` — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - **Kiểm chứng trên [media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md#L94) (§2.3 `L94, L101-106`) & [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md#L89-L95) (§2.2.4 `L89-95`)**:
     - Đã loại bỏ hoàn toàn `'UPLOAD_AND_SEND_MEDIA'`; tái sử dụng chính xác `PAYLOAD_TYPE_SEND_MEDIA = "SEND_MEDIA"` (`req.media_id.is_empty() && item.local_file_path.is_some()`), tuân thủ 100% `CHECK` constraint tại [migrations.rs:167](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/migrations.rs#L167).
     - Cả hai RFC B & C đã thống nhất 1 đặc tả `migrations_v3.rs` dùng **12-step table rebuild** trong giao dịch `BEGIN IMMEDIATE` cho `media_cache` (`WITHOUT ROWID`), đổi `conversation_id TEXT` sang **nullable** (`FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE CASCADE` hợp lệ khi `NULL` cho `AVATAR` hoặc tải trước sync) + thêm đủ 7 cột (`media_kind`, `usage_scope`, `origin_kind`, `expires_at_ms`, `sha256_hex`, `is_encrypted`, `pinned`) + dựng lại `idx_media_cache_lru`. Đối chiếu schema hiện tại xác nhận **không có bảng con nào tham chiếu khóa ngoại tới `media_cache`**, nên phép `DROP TABLE media_cache` + `RENAME` chạy an toàn ngay cả khi `PRAGMA foreign_keys = ON`.

2. ✅ **`BLK-W51-02` — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - **Kiểm chứng trên [media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md#L63) (§2.1 `L63`, §2.4 `L122, L127`, §5.1 `L169`) & [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md#L117) (§2.4.2 `L117`)**:
     - Đã gỡ bỏ mọi tham chiếu tới `chacha20poly1305`, `OsRng` và feature `"gif"`: sử dụng đúng `ring::aead::CHACHA20_POLY1305` + `ring::rand::SystemRandom` sẵn có trong `Cargo.toml`/`Cargo.lock` và parser header 10-byte thuần Rust `GIF87a`/`GIF89a` trong `image_guard.rs` (`0` crate mới).
     - Đã thay `CoreErrorCode::InsufficientStorage` bằng `CoreErrorCode::QuotaExceeded` + `user_hint_key = "error.storage.insufficient_headroom"`, giữ nguyên vẹn 17 mã lỗi canonical tại [error.rs:13-54](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/error.rs#L13-L54).
     - Đã bổ sung [DebugProfile.entitlements](file:///D:/Project/Idea/chat_videocall/client/macos/Runner/DebugProfile.entitlements) (`com.apple.security.files.user-selected.read-write`) cho macOS Debug/Profile.

3. ✅ **`BLK-W51-03` — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - **Kiểm chứng trên bảng phân chia file của cả 3 RFC** (Request A §6.1 `L251-263`, Request B §5.1 `L165-170`, Request C §5.1 `L179-184`):
     - Đã cập nhật đúng số dòng thực tế và chỉ định tách rõ **8 module mới** chống vượt trần `<= 400` LOC của [check-dependency-policy.ps1](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1#L314-L330):
       1. `core-sdk/src/storage/writer/maintenance_ops.rs` (giữ `writer/mod.rs` `<= 375`d và `writer/worker.rs` `<= 355`d qua cả 5.1A + 5.1B);
       2. `core-sdk/src/sync/watermark_sync/edit_decrypt.rs` (giữ `apply.rs` `<= 380`d);
       3. `core-sdk/src/api/phase4_headroom.rs` (giữ `phase4_backup.rs` `388 → ~394`d);
       4. `core-sdk/src/media/transfer/{origin_auth.rs, stream_io.rs}` (giảm `upload.rs` `362 → ~295`d và `download.rs` `368 → ~310`d);
       5. `core-sdk/src/sync/outbox/media_upload_worker.rs` (giữ `dispatcher.rs` `<= 370`d);
       6. `server/gateway/src/modules/media/handlers/stream_io.rs` (giảm `stream_handlers.rs` `370 → ~250`d);
       7. `client/lib/widgets/chat/group_inspector_media_section.dart` (giảm `group_inspector_sections.dart` `366 → ~285`d);
       8. `client/lib/widgets/chat/chat_room_attachment_coordinator.dart` (giữ `chat_room_page.dart` `353 → ~365`d).

4. ✅ **`BLK-W51-04` — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - **Kiểm chứng đồng bộ trên cả 3 RFC** (Request A §1.2 `L30-32` & §4.3.4 `L182-184`, Request B §1.1 `L21-23`, Request C §1.1 `L22` & §2.2.4 `L95`):
     - Trình tự 2 bước đã khóa cứng đồng nhất: **`Sub-Wave 5.1A`** (Request A, SQLite `v2`, `0` FRB diff, Dev Rust + Dev Flutter chạy song song) → merge → **`Sub-Wave 5.1B`** (Request B `M1` + Request C `S-Phase 1`, SQLite `v3`, `1` lần chạy `flutter_rust_bridge_codegen` duy nhất).
     - Đã tách `BACKUP_PAYLOAD_FORMAT_VERSION: u32 = 2` khỏi `CURRENT_SCHEMA_VERSION = 3` trong [archive.rs:160-195](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs#L160-L195) kèm kiểm tra `1..=CURRENT_SCHEMA_VERSION` trong `merge_snapshot_into_db`, đảm bảo tương thích 2 chiều `v2 ↔ v3` và từ chối an toàn định dạng lạ tương lai.

---

### 2.2. Xác Minh Nhóm `High Risk`, `Medium` & `Low` (`14/14 VERIFIED CLOSED`)

5. ✅ **`HRK-W51-01` & `HRK-W51-02` (Request A) — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - [message-preview-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/message-preview-architecture.md#L148-L173) (§4.3.3 `L148-173`, §4.4 `L192-196`): Truy vấn đồng thời `cand_a` (`seq_id IS NULL`) và `cand_b` (`seq_id IS NOT NULL`), loại bỏ `cand_a` nếu mang trạng thái lỗi vĩnh viễn (`FAILED_NO_PERMISSION` / `FAILED_PAYLOAD_TOO_LARGE`) khi `cand_b` tồn tại, và chỉ chọn `cand_a` khi `cand_a.created_at_ms >= cand_b.created_at_ms`; bỏ `if preview.is_some()` để gán thẳng `None` khi phòng trở về rỗng; giải mã `edited.e2ee_ciphertext` qua `edit_decrypt.rs`; bổ sung `upsert_user_cache` trong `add_conversation_members`.

6. ✅ **`HRK-W51-03` & `HRK-W51-04` (Request B) — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - [media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md#L78-L84) (§2.2 `L78-84`, §2.4 `L118-130`): `start-emulator-backend.ps1` mặc định chọn `$LanIps[0]` (fallback `10.0.2.2`), thông suốt cho cả MuMuPlayer lẫn Windows Host; `HttpClient::is_gateway_media_stream_url` khóa đủ 3 điều kiện (same-origin + `/api/v1/media/` + không có `X-Amz-Signature`/`X-Amz-Credential`); bổ sung `ImageGuardScope::Avatar` (`5 MiB`), biên `AEAD_MAX_OVERHEAD_BYTES` (`16 KiB` main / `1 KiB` thumb) khi `is_encrypted == true`, lưu khóa media E2EE cục bộ ở cả sender & receiver (phục vụ tải lại `< 14d`), và bảo toàn tag TIFF `0x0112` `Orientation` khi strip EXIF ở chế độ `HD`.

7. ✅ **`HRK-W51-05` & `HRK-W51-06` (Request C) — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md#L64-L71) (§2.1 `L64-71`, §2.2.1 `L79`, §2.4 `L117-135`, §3.1 `L143-146`):
     - Chuyển vị trí gắn dải cảnh báo Mức 2 & Mức 3 lên **`AppThemeShell`** ([app_theme_shell.dart](file:///D:/Project/Idea/chat_videocall/client/lib/app/app_theme_shell.dart)) kèm luật chống chồng 3 banner khi đang gọi — bao phủ trọn vẹn cả Mobile `< 720px` lẫn Desktop `>= 720px`.
     - `wipe_and_reopen_local_storage` tuân thủ chặt trình tự `swap_runtime(None)` → `shutdown` → `drop` → đợi `weak_old.strong_count() == 0` trước khi xóa `chat_core.db*` trên Windows; xóa `META_DEVICE_ID` khi `auth_logout`; trích giữ tạm phiên mới của User B trước khi wipe dữ liệu User A khi đổi tài khoản.
     - `sandbox_fs.rs` chuẩn hóa `\\?\UNC\` trước `\\?\`, chặn symlink/reparse từng đoạn đường dẫn con và so sánh `Component` không phân biệt hoa-thường trên Windows; khóa `evict_media_cache_lru` theo TTL 14d; bổ sung headroom guard cho cả `import_encrypted_backup` & `lan_transfer_start_receiver`.

8. ✅ **`MED-W51-01..05` & `LOW-W51-01..03` — ĐÃ ĐÓNG (`VERIFIED CLOSED`)**:
   - Đã tích hợp đầy đủ: suy diễn `outcome = completed` khi `duration_secs > 0` trên JSON cụt 120 ký tự (Request A `L176-178`); lọc `U+2028/2029` + Bidi overrides `U+202A..=U+202E`/`U+2066..=U+2069` (Request A `L112-114`); dọn `media_staging/` ngay khi hủy & quét `> 1h` (Request B `L69`, Request C `L83, L88`); vòng `async` `incremental_vacuum` có yield + dừng khi gọi + đo `db_path` thật (Request C `L112-115`); tách `PlatformStorageChannel.swift`, truyền `resolveAppLocale(context)`, giới hạn kéo-thả nhiều tệp Desktop (`1` ở `M1`, `<= 5` ở `M2`), và ghi rõ danh sách test hồi quy cần cập nhật (`phase4_tests.rs`, `phase4_wave4c_tests.rs`, `chat_conversation_and_room_test.dart:344`, `settings_test.dart:99,110`).

---

## 3. Ghi Chú Bảo Vệ Thực Thi Nhẹ Cho Giai Đoạn Code (`LOW` — Không Chặn Gate 2)

1. 🟢 **`LOW-W51-R2-01` (SQLite `migrations_v3.rs` Defensive Copy & Ghi Chú LOC `commands.rs`)**:
   - Khi viết câu lệnh sao chép dữ liệu trong `migrations_v3.rs` (`INSERT INTO media_cache_v3 (...) SELECT ... FROM media_cache`), khuyến nghị bọc cột `conversation_id` bằng `CASE WHEN EXISTS (SELECT 1 FROM conversations c WHERE c.id = media_cache.conversation_id) THEN media_cache.conversation_id ELSE NULL END` để ngay cả CSDL cũ có hàng mồ côi cũng di trú mượt sang `NULL` dưới `PRAGMA foreign_keys = ON`. *(Ghi chú nhỏ: `core-sdk/src/storage/writer/commands.rs` hiện `166` dòng → `~183` dòng sau 5.1A, cách xa trần `400` dòng.)*
2. 🟢 **`LOW-W51-R2-02` (Giữ Chiều FSD Cho `chat_room_attachment_coordinator.dart`)**:
   - Tệp mới `client/lib/widgets/chat/chat_room_attachment_coordinator.dart` thuộc FSD Tầng 4 (`widgets`); khi triển khai ở `Sub-Wave 5.1B`, lưu ý chỉ import từ `widgets/`, `features/chat/`, `entities/`, `shared/` (**tuyệt đối không import ngược lên `pages/*`**) để [check-dependency-policy.ps1:458](file:///D:/Project/Idea/chat_videocall/scripts/check-dependency-policy.ps1#L458) (`[Arch 5/5]`) xanh 100%.

---

## 4. Kết Luận Nghiệm Thu Gate 2 (`Gate 2 Sign-Off`)

- **Phán quyết cuối cùng**: ✅ **`[APPROVED FOR GATE]`**
- **Khuyến nghị điều phối triển khai**:
  1. Mở khóa ngay **`Sub-Wave 5.1A`** ([message-preview-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/message-preview-architecture.md)) với 2 nhánh song song độc lập (`core-sdk/` vs `client/`), nghiệm thu `0` FRB diff & E2E nâng cấp tại chỗ trên MuMuPlayer.
  2. Ngay sau khi `Sub-Wave 5.1A` hợp nhất sạch, mở khóa **`Sub-Wave 5.1B`** ([media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md) `M1` + [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md) `S-Phase 1`) với `migrations_v3.rs` hợp nhất và `1` lần chạy `flutter_rust_bridge_codegen` duy nhất trên cả 5 OS.
