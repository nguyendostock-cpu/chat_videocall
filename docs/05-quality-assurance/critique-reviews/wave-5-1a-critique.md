# Báo Cáo Phản Biện Độc Lập — Sub-Wave 5.1A (`wave-5-1a-critique.md`) — `[APPROVED FOR GATE]`

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Đa nền tảng 5 OS (Android, iOS, Windows, macOS, Linux)
- **Đợt thẩm định**: **Sub-Wave 5.1A — Gate 3 Independent Code, Architecture & AppSec Critique (`Typed Conversation Preview & call_id JSON Self-Heal`)**
- **Phạm vi kiểm toán**:
  - **Round 1 (`32b659c`)**: `git diff 42b9319..32b659c` (`40` tệp)
  - **Round 2 (`cb70b9b` — Hiện hành)**: Delta vá lỗi `git diff 32b659c..cb70b9b` (`14` tệp, commit `2d5d15f` → merge `cb70b9b`) & đối chiếu toàn trình `git diff 42b9319..cb70b9b` (`41` tệp: `26` Rust production, `7` Dart production, `6` Rust test, `2` Dart test)
- **Vai trò thực hiện**: `critic-wave51a` (*Independent Devil's Advocate & Principal Architecture/Security Reviewer* — `100%` chỉ-đọc mã nguồn, `0` sửa code Rust/Dart)
- **Ngày hoàn tất**: `2026-11-26`
- **Tài liệu đối chiếu bắt buộc**:
  - [message-preview-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/message-preview-architecture.md)
  - [wave-5-1-design-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/wave-5-1-design-critique.md)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)
- **Lịch sử Phán quyết**:
  - **Round 1 (`32b659c`)**: `[CHANGES REQUESTED]` (`0` Blocker · `0` High Risk · `3` Medium · `2` Low)
  - **Round 2 (`cb70b9b` — Hiện hành)**: ✅ **`[APPROVED FOR GATE]`** (**`0` Blocker · `0` High Risk · `0` Medium · `0` Low tồn đọng** — toàn bộ `5/5` phát hiện Round 1 đã được đóng triệt để, `0` hồi quy)

---

## 1. Tóm Tắt Điều Hành (Executive Summary)

Sau vòng phản biện độc lập thứ nhất trên `32b659c` (`#235`) và bản vá mục tiêu `2d5d15f` hợp nhất lên **`main @ cb70b9b`** (`32b659c..cb70b9b`), toàn bộ triển khai **Sub-Wave 5.1A (`Typed Conversation Preview & call_id JSON Self-Heal`)** đã đạt độ hoàn thiện xuất sắc và khép kín 100% cả luồng chính lẫn các ca biên bảo mật/đồng bộ:

- **Đóng trọn vẹn `5/5` phát hiện của Gate 3 Round 1 (`MED-W51A-01..03`, `LOW-W51A-01..02`)** kèm **`9` bài test hồi quy mới** (`228 → 237/237` Rust tests PASS, `224/224` Flutter tests PASS).
- **Tuân thủ tuyệt đối các bất biến kiến trúc tĩnh trên `main @ cb70b9b`**:
  - `scripts/check-dependency-policy.ps1`: **`PASSED (0 violations)`**.
  - **`100%` tệp production (`33/33` tệp Rust + Dart chạm tới trong `42b9319..cb70b9b`) nằm dưới trần `<= 400` dòng** (cao nhất `399` dòng tại [preview.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs#L1-L399), `389` dòng tại [archive.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs#L1-L389), `378` dòng tại [writer/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/mod.rs#L1-L378), trong khi [apply.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/apply.rs#L1-L337) giảm từ `382` xuống `337` dòng nhờ ủy quyền sạch sang [edit_decrypt.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/edit_decrypt.rs#L1-L189)).
  - **Khóa cứng biên bất biến (`IMMUTABLE_EXIT = 0`)**: **`0` thay đổi** tại `client/lib/src/rust/**`, `core-sdk/src/frb_generated.rs`, `proto/**`, `server/**`, `Cargo.toml`, `Cargo.lock`, `client/pubspec.yaml`; giữ nguyên `CURRENT_SCHEMA_VERSION = 2`.
  - **Zero-Panic & Zero-Unsafe**: **`0` `unsafe`**, **`0` `.unwrap()` / `.expect()` / `panic!()`** trong toàn bộ đường dẫn production Rust (kể cả mọi phép tách chuỗi UTF-8 trong `preview.rs` đều dùng `.strip_prefix` / `.get(...)` an toàn biên ký tự); **`CR = 0`** (thuần LF) trên toàn bộ `41/41` tệp.

| Phân loại | Round 1 (`32b659c`) | Round 2 (`cb70b9b`) | Trạng thái Kiểm chứng Độc lập |
| :--- | :---: | :---: | :--- |
| 🔴 **Blocker (`BLK`)** | `0` | **`0`** | Không phát sinh vi phạm chặn cổng ở cả 2 vòng. |
| 🟠 **High Risk (`HRK`)** | `0` | **`0`** | Không lộ raw `e2ee_ciphertext`, `0%` spoofing `\u{001F}p1\|`, giao dịch SQLite `BEGIN IMMEDIATE` nguyên tử. |
| 🟡 **Medium (`MED`)** | `3` (`MED-W51A-01..03`) | **`0`** | **Đã đóng `3/3` (`VERIFIED CLOSED`)** — Đầy đủ code fix + 8 Rust SQLite/FTS5/Sync regression tests. |
| 🟢 **Low (`LOW`)** | `2` (`LOW-W51A-01..02`) | **`0`** | **Đã đóng `2/2` (`VERIFIED CLOSED`)** — Guard `edited_at_ms`, `max_ver` trong `archive.rs`, và lọc đủ 12/12 ký tự `Bidi_Control` trên cả Rust & Dart. |

---

## 2. Kiểm Toán Chi Tiết Theo 3 Trục Tiêu Chuẩn Bắt Buộc (Trên `main @ cb70b9b`)

### 2.1. Trục 1 — Ranh Giới Kiến Trúc & Clean Code (`PASS 100%`)

1. **Bảng đo dòng lệnh (`<= 400` LOC) & `CR = 0` trên toàn bộ tệp production trong `42b9319..cb70b9b`**:

   | Nhóm | Tệp mã nguồn | LOC (`cb70b9b`) | `CR` | Đánh giá trần `<= 400` |
   | :--- | :--- | :---: | :---: | :---: |
   | **Rust Prod** | [preview.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs) | `399` | `0` | ✅ Đạt (`<= 400`, Pure Core `0%` SQL/IO) |
   | **Rust Prod** | [archive.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs) | `389` | `0` | ✅ Đạt |
   | **Rust Prod** | [writer/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/mod.rs) | `378` | `0` | ✅ Đạt |
   | **Rust Prod** | [dispatcher.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/dispatcher.rs) | `377` | `0` | ✅ Đạt |
   | **Rust Prod** | [delta.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/delta.rs) / [enqueue.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/enqueue.rs) | `370` / `369` | `0` | ✅ Đạt |
   | **Rust Prod** | [conversation_sync.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/conversation_sync.rs) / [runtime_bootstrap.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/runtime_bootstrap.rs) | `345` / `345` | `0` | ✅ Đạt |
   | **Rust Prod** | [writer/worker.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/worker.rs) / [apply.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/apply.rs) | `341` / `337` | `0` | ✅ Đạt (`apply.rs` giảm `45` dòng so với R1) |
   | **Rust Prod** | [storage/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/mod.rs) / [domain.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/domain.rs) / [messages_sql.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/messages_sql.rs) | `316` / `302` / `282` | `0` | ✅ Đạt |
   | **Rust Prod** | [preview_backfill.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_backfill.rs) / [watermark_sync/repo.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/repo.rs) / [conversations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/conversations.rs) | `257` / `256` / `225` | `0` | ✅ Đạt |
   | **Rust Prod** | [watermark_sync/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/mod.rs) / [outbox/repo.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/repo.rs) / [header.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/header.rs) / [edit_decrypt.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/edit_decrypt.rs) | `218` / `217` / `192` / `189` | `0` | ✅ Đạt |
   | **Rust Prod** | [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs) / [commands.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/commands.rs) / [backup_transfer/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/mod.rs) / [maintenance_ops.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/maintenance_ops.rs) / [outbox/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/mod.rs) / [sync/mod.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/mod.rs) | `177` / `176` / `85` / `70` / `19` / `17` | `0` | ✅ Đạt |
   | **Dart Prod** | [l10n_keys.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/l10n/l10n_keys.dart) / [conversation_master_tiles.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/conversation_master_tiles.dart) / [conversation_list_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/chat/conversation_list_page.dart) | `358` / `340` / `339` | `0` | ✅ Đạt |
   | **Dart Prod** | [conversation_master_pane.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/conversation_master_pane.dart) / [conversation_preview_formatter.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/ui/conversation_preview_formatter.dart) / [app_formatters.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/ui/app_formatters.dart) / [l10n_preview_messages.dart](file:///D:/Project/Idea/chat_videocall/client/lib/shared/l10n/l10n_preview_messages.dart) | `287` / `277` / `116` / `73` | `0` | ✅ Đạt (FSD Tầng 1 `shared` thuần 100%) |

2. **Tách tệp kiểm thử & tuân thủ FSD**:
   - Toàn bộ `8` tệp test (`preview_tests.rs`, `tests/preview_sync.rs`, `outbox/tests.rs`, `api/tests/local_chat_and_push.rs`, `backup_transfer_tests.rs`, `conversation_preview_formatter_test.dart`, `conversation_master_tile_preview_test.dart`) tách biệt hoàn toàn khỏi tệp production (`0` inline `#[cfg(test)] mod tests { ... }`).
   - `client/lib/shared/**` giữ độ thuần tuyệt đối của FSD Tầng 1 (`0` import ngược tầng, `0` import trực tiếp `src/rust/`).

---

### 2.2. Trục 2 — Bảo Mật, Chống Giả Mạo & Quyền Riêng Tư (`PASS 100%`)

- **Chống giả mạo `\u{001F}p1|` & chống Bidi Spoofing toàn diện (`12/12` ký tự `Bidi_Control`)**:
  - Cả [preview.rs:157-169](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs#L157-L169) lẫn [conversation_preview_formatter.dart:30-32](file:///D:/Project/Idea/chat_videocall/client/lib/shared/ui/conversation_preview_formatter.dart#L30-L32) lọc sạch toàn bộ `is_control()` (`U+0000..=U+001F`, `U+007F`, `U+0080..=U+009F`), `U+2028`/`U+2029`, 9 ký tự Bidi override/isolate (`U+202A..=U+202E`, `U+2066..=U+2069`) và 3 ký tự định hướng ngầm (`U+061C` `ALM`, `U+200E` `LRM`, `U+200F` `RLM`).
  - Tin `TEXT` của người dùng không bao giờ bắt đầu bằng `\u{001F}` và không bao giờ bị ép parse JSON ở Dart (`0%` false-positive).
- **Không rò rỉ JSON / UUID / Plaintext cũ khi thu hồi hoặc sửa E2EE**:
  - `heal_legacy_call_json` ([preview.rs:250-300](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs#L250-L300)) xử lý kín mọi biến thể JSON `call_id` bị cắt cụt ở phòng orphan (`< 68` ký tự, `call_id` dài `91..=128` ký tự, nháy đơn `{'call_id':...`, khoảng trắng quanh `{`/`:`, hậu tố `'…'`/`"..."`, cắt giữa `"outcome":"misse…"`).
  - `apply_offline_edit_item` ([edit_decrypt.rs:50-80](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/edit_decrypt.rs#L50-L80)) xóa sạch `body_text = NULL` (kích hoạt trigger `trg_messages_au` xóa plaintext cũ khỏi `fts_messages`), gắn `"e2ee_desync": true` và chuyển preview sang `\u{001F}p1|e2ee|desync` ngay khi một bản sửa E2EE ngoại tuyến bị `Desync`, đồng thời gỡ sạch cờ `"e2ee_desync"` khi giải mã phục hồi thành công.

---

### 2.3. Trục 3 — Edge Cases, Tính Nguyên Tử SQLite & Rủi Ro Hồi Quy (`PASS 100%`)

- **Trọng tài 3 tầng tất định & cô lập lỗi vĩnh viễn ([preview_backfill.rs:19-21, 74-95](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_backfill.rs#L19-L21))**:
  - `SQL_SELECT_TIER_A_PENDING` loại trừ trực tiếp `send_status NOT IN ('FAILED_NO_PERMISSION', 'FAILED_PAYLOAD_TOO_LARGE')` ngay trên đường quét ngược `idx_messages_pending_outbox`, đảm bảo phòng mới (`cand_b == None`) quay về `None` khi tin đầu tiên lỗi vĩnh viễn và không bao giờ che khuất tin `SENDING`/`FAILED_RETRYABLE` đứng trước.
  - Tie-break `(a.created_at_ms, a.local_rowid) >= (b.created_at_ms, b.local_rowid)` tất định tuyệt đối khi hai ứng viên trùng mili-giây `created_at_ms`.
- **Backup / LAN Transfer & SQLite Atomicity ([archive.rs:168-188](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs#L168-L188))**:
  - Tách sạch `BACKUP_PAYLOAD_FORMAT_VERSION = 2`, kiểm tra `1..=BACKUP_PAYLOAD_FORMAT_VERSION.max(CURRENT_SCHEMA_VERSION)`, thực thi trọn gói merge + tombstones + `SQL_REBUILD_FTS5` + `recompute_all_conversation_previews_in_tx` trong 1 giao dịch `BEGIN IMMEDIATE` có rollback tự động khi lỗi.

---

## 3. Lưu Vết Phát Hiện Round 1 (`32b659c`) & Xác Minh Đóng Ở Round 2 (`cb70b9b`)

| Mã phát hiện | Mức độ R1 | Trạng thái trên `cb70b9b` | Bằng chứng mã nguồn & Kiểm thử hồi quy đã kiểm chứng |
| :--- | :---: | :---: | :--- |
| **`[MED-W51A-01]`** | `MED` | ✅ **ĐÃ ĐÓNG 100%** | 1) [preview.rs:234-248](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs#L234-L248): ưu tiên `input.body_text` đã làm sạch khác rỗng trước `e2ee_desync`.<br>2) [messages_sql.rs:30, 54-63](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/messages_sql.rs#L30): thêm `metadata_json = excluded.metadata_json` vào `SQL_UPSERT_MESSAGE_BATCH` và cập nhật `body_text = ?1` (`Option<&str>`), `metadata_json = COALESCE(?3, metadata_json)` trong `SQL_EDIT_MESSAGE`.<br>3) [edit_decrypt.rs:15-148](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/edit_decrypt.rs#L15-L148): `OfflineEditResolution::{Plaintext, Desync, Skip}` xóa `body_text = NULL` + xóa khỏi `fts_messages` + gắn `e2ee_desync` khi `Desync`, và gỡ `e2ee_desync` khi phục hồi.<br>4) **Tests hồi quy**: `plaintext_body_takes_precedence_over_stale_e2ee_desync_flag` ([preview_tests.rs:401](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_tests.rs#L401)), `offline_e2ee_edit_desync_clears_stale_body_fts_and_marks_desync_preview` ([preview_sync.rs:282](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/tests/preview_sync.rs#L282)), `e2ee_desync_recovery_via_offline_edit_clears_desync_flag` ([preview_sync.rs:405](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/tests/preview_sync.rs#L405)), `e2ee_desync_recovery_via_batch_upsert_updates_metadata_and_preview` ([preview_sync.rs:457](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/tests/preview_sync.rs#L457)). |
| **`[MED-W51A-02]`** | `MED` | ✅ **ĐÃ ĐÓNG 100%** | 1) [preview_backfill.rs:19-21, 80-89](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_backfill.rs#L19-L21): lọc `AND send_status NOT IN ('FAILED_NO_PERMISSION', 'FAILED_PAYLOAD_TOO_LARGE')` ngay trong `SQL_SELECT_TIER_A_PENDING` và tie-break bằng `(a.created_at_ms, a.local_rowid) >= (b.created_at_ms, b.local_rowid)`.<br>2) **Tests hồi quy**: `tier_a_permanent_failed_alone_clears_preview_to_none` ([preview_tests.rs:492](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_tests.rs#L492)), `tier_a_permanent_failed_does_not_shadow_older_sending_message` ([preview_tests.rs:527](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_tests.rs#L527)), `tier_a_vs_tier_b_tie_breaks_deterministically_by_local_rowid` ([preview_tests.rs:576](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_tests.rs#L576)). |
| **`[MED-W51A-03]`** | `MED` | ✅ **ĐÃ ĐÓNG 100%** | 1) [preview.rs:250-300, 336-395](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs#L250-L300): `is_truncated_legacy_call_json`, `find_json_field_value` (hỗ trợ cả `"` và `'`, khoảng trắng quanh `{`/`:`, hậu tố `'…'`/`"..."`, cắt `< 68` ký tự & `call_id` `91..=128` ký tự) và `match_call_token(..., prefix = true)` cho cả `media_kind` lẫn `outcome`, dùng `.get(...)` an toàn UTF-8 100%.<br>2) **Test hồi quy**: `orphan_legacy_call_json_heals_short_truncated_long_call_id_quotes_spaces_and_outcome_prefix` ([preview_tests.rs:197-249](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_tests.rs#L197-L249)). |
| **`[LOW-W51A-01]`** | `LOW` | ✅ **ĐÃ ĐÓNG 100%** | [archive.rs:168-169](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs#L168-L169) dùng `BACKUP_PAYLOAD_FORMAT_VERSION.max(CURRENT_SCHEMA_VERSION)`; [messages_sql.rs:62](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/messages_sql.rs#L62) thêm `AND (edited_at_ms IS NULL OR edited_at_ms <= ?2)` kèm test `sql_edit_message_rejects_older_edited_at_ms_timestamp` ([preview_sync.rs:339](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/tests/preview_sync.rs#L339)). |
| **`[LOW-W51A-02]`** | `LOW` | ✅ **ĐÃ ĐÓNG 100%** | Bổ sung `U+061C`, `U+200E`, `U+200F` đồng bộ tại [preview.rs:161-163](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview.rs#L161-L163) & [conversation_preview_formatter.dart:31](file:///D:/Project/Idea/chat_videocall/client/lib/shared/ui/conversation_preview_formatter.dart#L31), kèm kiểm thử tại [preview_tests.rs:276](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/preview_tests.rs#L276) & [conversation_preview_formatter_test.dart:376](file:///D:/Project/Idea/chat_videocall/client/test/shared/conversation_preview_formatter_test.dart#L376). |

---

## 4. Kết Luận Nghiệm Thu Cuối Cùng (`Gate 3 Sign-Off`)

- **Tổng hợp phát hiện tồn đọng trên `main @ cb70b9b`**: **`0 BLK` · `0 HRK` · `0 MED` · `0 LOW`**.
- **Đánh giá sẵn sàng hợp nhất / chuyển pha**: Sub-Wave 5.1A trên `main @ cb70b9b` hoàn toàn sạch lỗi, đạt chuẩn bảo mật, quyền riêng tư, hiệu năng và kiến trúc trên cả 5 OS, sẵn sàng đóng Gate 3 để mở khóa **Sub-Wave 5.1B**.

> ### ✅ KẾT LUẬN CUỐI BÁO CÁO: **`[APPROVED FOR GATE]`**
