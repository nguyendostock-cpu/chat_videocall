# Báo Cáo Lỗi & Quan Sát Kỹ Thuật — Giai Đoạn 1 (`bug-reports.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` — Kiểm định Độc lập Toàn diện Giai đoạn 1 (`qa-wp11`)
- **Baseline kiểm định**: Commit `e2ecf54`
- **Ngày cập nhật**: 2026-11-23

---

## 1. Tổng Hợp Thống Kê Lỗi (Defect Summary)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | 0 | 0 lỗi sập tiến trình, mất tin đã ACK (`60/60 = 0%`), lộ PII (`0%`) hay vượt quyền Auth/RBAC/Quota. |
| **Major (`Sev-2` / High)** | **2** (`BUG-P1-001`, `BUG-P1-002`) | 0 | (1) `restore-with-epoch-bump.sh` lỗi khi restore tại chỗ trên PG18 có phân vùng `messages_*`; (2) Truy vấn FTS5 100k tin đạt `P95 = 98.16 ms` (`--release`), vượt SLO `≤ 30 ms` Desktop (`US-015` AC#1). |
| **Minor (`Sev-3` / Medium)** | **1** (`BUG-P1-003`) | 0 | Thiếu gửi cảnh báo Ops (`ALERT_WEBHOOK_URL` Sev-1/Sev-2) khi script backup/restore thất bại theo `US-042` AC#3. |
| **Cosmetic / Observation (`Sev-4` / Info)** | **0** *(4 quan sát theo dõi)* | 0 | Phụ thuộc bắc cầu không gọi tới (`rsa 0.9.10`), phân loại `PoolTimedOut`, số vòng lặp SQL trên `SendMessage` & 2 mục từ Wave 2.5. |
| **TỔNG LỖI MỞ (`OPEN DEFECTS`)** | **3** | **0** | **Phán quyết bắt buộc: `[FAIL - CẦN SỬA LỖI]` — cần sửa 3 lỗi trước khi đóng cổng GĐ1.** |

---

## 2. Chi Tiết Các Lỗi Đang Mở (`OPEN`)

### `BUG-P1-001` — `[Sev-2 / Major]` `restore-with-epoch-bump.sh` thất bại với lỗi `cannot drop inherited constraint` khi khôi phục tại chỗ (in-place) trên PostgreSQL 18 đã có phân vùng `messages_*`

- **Trạng thái**: `OPEN`
- **Mức độ**: `Major` (`Sev-2` — Chặn luồng khôi phục tại chỗ mặc định của `US-042` AC#2 trên PostgreSQL 18.7)
- **Thành phần bị ảnh hưởng**: [restore-with-epoch-bump.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/restore-with-epoch-bump.sh#L110-L125)
- **Truy vết Yêu cầu**: `US-042` AC#2 ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md#L465)), [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md#L642-L655)
- **Môi trường phát hiện**: PostgreSQL `18.7-alpine` (`chat-videocall-postgres-1`) + `openssl` + `bash` (WSL2 Ubuntu / Linux).

#### Các bước tái lập (Steps to Reproduce)
1. Có CSDL PostgreSQL 18 đã chạy migrations và có ít nhất 1 phân vùng ngày của bảng `messages` (ví dụ `messages_2026_11_29` do `TtlGcRunner` tự tạo khi `chat-gateway` khởi động).
2. Chạy tạo bản sao lưu mã hóa chuẩn bằng [backup-persistent.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/backup-persistent.sh):
   ```bash
   BACKUP_ENCRYPTION_PASSPHRASE='QaDrillStrongPassphrase!2026' \
   POSTGRES_CONTAINER=chat-videocall-postgres-1 \
   POSTGRES_DB=chat_qa_drill \
   bash deploy/backup/backup-persistent.sh
   ```
3. Chạy khôi phục trực tiếp đè lên chính CSDL đang tồn tại (`POSTGRES_DB=chat_qa_drill` — hành vi mặc định khi gọi script với `POSTGRES_DB=chat_videocall`):
   ```bash
   BACKUP_ENCRYPTION_PASSPHRASE='QaDrillStrongPassphrase!2026' \
   POSTGRES_CONTAINER=chat-videocall-postgres-1 \
   POSTGRES_DB=chat_qa_drill \
   bash deploy/backup/restore-with-epoch-bump.sh <archive.dump.enc>
   ```

#### Kết quả mong đợi vs Kết quả thực tế
- **Mong đợi**: Dọn sạch trạng thái cũ, khôi phục toàn vẹn Tier 1 & Tier 2, sau đó thực thi khối SQL bắt buộc tăng `global_timeline_epoch = global_timeline_epoch + 1` và `conversations.timeline_epoch = timeline_epoch + 1, min_retained_seq_id = head_seq_id + 1`, thoát mã `0`.
- **Thực tế**:
  - Khôi phục vào **CSDL trống mới tạo** (`CREATE DATABASE chat_qa_empty;`): **PASS 100%** (`global_timeline_epoch=2`, `conv_epoch=2, min_ret=43, head=42`).
  - Khôi phục tại chỗ đè lên CSDL đã có phân vùng con (`chat_qa_drill` / `chat_videocall`): `pg_restore --clean --if-exists --single-transaction` **FAIL với mã thoát `1`**:
    ```text
    pg_restore: error: could not execute query: ERROR:  cannot drop inherited constraint "messages_2026_11_29_server_msg_id_created_at_key" of relation "messages_2026_11_29"
    Command was: ALTER TABLE IF EXISTS ONLY public.messages_2026_11_29 DROP CONSTRAINT IF EXISTS messages_2026_11_29_server_msg_id_created_at_key;
    ```
  - Do `--single-transaction` + `set -euo pipefail`, toàn bộ giao dịch bị rollback và **không bao giờ chạy tới bước tăng `timeline_epoch + 1`**.

#### Nguyên nhân gốc & Đề xuất hướng sửa (`WP-05`)
- `pg_dump --exclude-table-data="messages*"` vẫn lưu DDL các phân vùng con `messages_*` kèm ràng buộc kế thừa `uq_messages_server_msg_id_created`. Khi `pg_restore --clean` chạy trên DB đã tồn tại phân vùng đó, nó phát lệnh `ALTER TABLE ONLY public.messages_<date> DROP CONSTRAINT ...` trước khi xóa bảng, bị PostgreSQL 18 từ chối.
- **Hướng sửa**: Sau khi đã xác minh SHA-256, giải mã AES-256-CBC và `pg_restore --list` thành công (khi `DRY_RUN=false`), thực thi `DROP SCHEMA IF EXISTS public CASCADE; CREATE SCHEMA public;` rồi gọi `pg_restore --no-owner --no-privileges --single-transaction` (bỏ `--clean --if-exists`) trước khi chạy `EPOCH_BUMP_SQL`.

---

### `BUG-P1-002` — `[Sev-2 / Major]` Tìm kiếm FTS5 `vi_norm` trên 100.000 tin nhắn tiếng Việt đạt `P95 = 98.164 ms` (`--release`), vượt trần SLO `≤ 30 ms` Desktop (`US-015` AC#1)

- **Trạng thái**: `OPEN`
- **Mức độ**: `Major` (`Sev-2` — Vi phạm trực tiếp chỉ tiêu Exit Criteria GĐ1 `P95 ≤ 30 ms Desktop / ≤ 60 ms Mobile`)
- **Thành phần bị ảnh hưởng**:
  - [search.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/reader/search.rs#L9-L44)
  - [migrations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/migrations.rs) (cấu trúc bảng ảo `fts_messages`)
- **Truy vết Yêu cầu**: `US-015` AC#1 & AC#2 ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md#L192-L193)), Exit Criteria GĐ1 ([project-charter.md](file:///D:/Project/Idea/chat_videocall/docs/01-discovery/project-charter.md#L74))
- **Bài test tái lập tự động (Red Test đã gắn sẵn)**: [fts_100k_benchmark_test.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/tests/fts_100k_benchmark_test.rs)
  ```powershell
  $env:CARGO_NET_OFFLINE = 'true'
  cargo test --release -p core-sdk --test fts_100k_benchmark_test -- --nocapture --test-threads=1
  ```

#### Kết quả đo thực nghiệm trên 100.000 tin nhắn tiếng Việt (20 phòng)
- **Cold-start (`US-008` AC#1)**: `22.16 ms` (`--release`) / `44.74 ms` (`debug`) — **ĐẠT VƯỢT TRỘI** so với ngưỡng `≤ 800 ms` Desktop.
- **Độ chính xác `vi_norm` (`đ/Đ ↔ d`), thoát cú pháp FTS5 & `"*** --- ???"` trả `Ok(vec![])` (`< 0.1 ms`)**: **ĐẠT 100%**.
- **Độ trễ FTS5 100k tin (120 truy vấn hỗn hợp toàn cục & theo phòng, `LIMIT 50`)**:
  - Chế độ `--release` (`[optimized]`): `P50 = 42.885 ms`, **`P95 = 98.164 ms`**, `P99 = 110.442 ms`, `Max = 113.696 ms` → **VƯỢT QUÁ `30.0 ms` Desktop SLO (gấp `3.27×`) và vượt cả ngưỡng Mobile `60.0 ms`**.
  - Chế độ `debug` (`[unoptimized]`): `P50 = 63.470 ms`, `P95 = 270.103 ms`, `P99 = 288.366 ms`.

#### Phân tích nguyên nhân gốc (Root Cause)
Trong [search.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/reader/search.rs#L9-L44):
```sql
SELECT m.local_rowid, ...,
       snippet(fts_messages, 0, '<b>', '</b>', '…', 12) AS snippet_html,
       bm25(fts_messages) AS rank,
       m.created_at_ms
FROM fts_messages
JOIN messages m ON m.local_rowid = fts_messages.rowid
WHERE fts_messages MATCH ?1
  AND m.revoked_at_ms IS NULL
ORDER BY rank ASC, m.created_at_ms DESC
LIMIT ?2 OFFSET ?3
```
1. `sanitize_fts5_query` sinh mọi từ khóa dưới dạng prefix wildcard `"term"*` (ví dụ `"dong"*`), khớp từ `5.000` đến `26.000` dòng trên tập 100.000 tin.
2. Vì câu SQL gộp phẳng `JOIN messages m`, `ORDER BY rank ASC, m.created_at_ms DESC` và hàm `snippet(fts_messages, ...)` ở cùng một tầng trước `LIMIT 50`, bộ lập kế hoạch SQLite phải:
   - Quét toàn bộ hàng chục nghìn `rowid` khớp từ `fts_messages`,
   - Tra ngược B-tree `messages` hàng chục nghìn lần để lọc `m.conversation_id = ?2` + lấy `m.created_at_ms`,
   - Gọi hàm đắt đỏ `snippet(fts_messages, ...)` (đọc lại `body_text` và gọi ngược callback C-FFI `vi_norm_x_tokenize` chạy `UnicodeNormalization::nfd()`) trên toàn bộ hàng nghìn dòng **trước khi cắt `LIMIT 50`**!

#### Đề xuất hướng sửa cho Tác giả (`WP-04`)
1. Tách truy vấn thành **2 pha (Subquery / CTE)**:
   - Pha trong chỉ lấy danh sách `rowid, rank` tối ưu trực tiếp từ `fts_messages` (lưu ý: trigger `trg_messages_au` đã xóa ngay mọi tin bị thu hồi khỏi `fts_messages` khi `revoked_at_ms IS NOT NULL`), sắp xếp `ORDER BY rank` và cắt sớm `LIMIT` trước khi gọi hàm `snippet()`.
   - Với tìm kiếm theo phòng (`conversation_id = Some(...)`), thêm cột `conversation_id UNINDEXED` vào bảng `fts_messages` (hoặc dùng prefix/column filter ngay trong `fts_messages`) để lọc phòng bên trong chỉ mục FTS5 mà không phải join 26.000 dòng ra bảng `messages`.
   - Pha ngoài chỉ `JOIN messages m` và tính `snippet()` cho đúng **`50` dòng kết quả của trang hiện tại** → giảm số lần gọi C-FFI `snippet()` từ ~20.000 lần xuống đúng 50 lần (ước tính kéo P95 về `< 5 ms`).

---

### `BUG-P1-003` — `[Sev-3 / Minor]` Thiếu cơ chế bắn cảnh báo Ops (`Sev-1`/`Sev-2` Webhook) khi script backup hoặc restore thất bại

- **Trạng thái**: `OPEN`
- **Mức độ**: `Minor` (`Sev-3` — Thiếu 1 vế xử lý lỗi vận hành trong `US-042` AC#3)
- **Thành phần bị ảnh hưởng**:
  - [backup-persistent.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/backup-persistent.sh#L16-L96)
  - [restore-with-epoch-bump.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/restore-with-epoch-bump.sh#L18-L137)
- **Truy vết Yêu cầu**: `US-042` AC#3 ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md#L466))
- **Mô tả**: `backup-persistent.sh` đã bảo toàn tốt bản backup hợp lệ gần nhất khi lỗi giữa chừng, nhưng khác với [synthetic-probe.sh](file:///D:/Project/Idea/chat_videocall/scripts/synthetic-probe.sh#L38-L51), cả 2 script backup/restore đều chưa gắn `trap ... ERR` bắn JSON cảnh báo Zero-PII tới `ALERT_WEBHOOK_URL` khi sai checksum, lỗi giải mã, đầy đĩa hoặc `pg_dump`/`pg_restore` thất bại.

---

## 3. Các Quan Sát Kỹ Thuật Không Chặn Cổng (`OBSERVATIONS / NON-BLOCKING`)

| Mã Quan Sát | Phân Loại | Nội Dung & Đánh Giá Rủi Ro Thực Tế |
| :--- | :--- | :--- |
| **`OBS-P1-001`** | Chuỗi cung ứng (`Cargo.lock`) | `jsonwebtoken v11.1.0` kéo phụ thuộc bắc cầu `rsa v0.9.10` (`RUSTSEC-2023-0071`). **Không thể khai thác (`0%` reachable)** vì `Ed25519JwtCodec` ([security.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/security.rs)) khóa cứng duy nhất `Algorithm::EdDSA` và `clippy.toml` cấm `Validation::default()`. |
| **`OBS-P1-002`** | Kiến trúc (Từ Wave 2.5) | Hai ghi chú theo dõi từ `wave-2.5-refactor-critique.md` (`MED-W25-02`, `LOW-W25-01`) đã xác minh đạt `0` vi phạm qua `check-dependency-policy.{ps1,sh}`. |
| **`OBS-P1-003`** | Xử lý lỗi DB Pool (`sqlx`) | Các repository bọc chung `sqlx::Error` vào `AppError::Storage` (`500 INTERNAL`). Phân loại riêng `sqlx::Error::PoolTimedOut` sang `503 SERVICE_UNAVAILABLE` sẽ khớp sát hơn với [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md#L880) §5 #16. |
| **`OBS-P1-004`** | Vòng lặp SQL `SendMessage` | `handle_send_message` ([handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L21-L64)) chạy tuần tự `get_detail` + `block_checker` + `allocate_message` + `fanout_message` trước khi trả `SendMessageAck`. Khuyến nghị ở GĐ2+ gộp kiểm tra thành viên + block và tách fanout sau khi xếp hàng ACK để tối ưu độ trễ khi DB ở xa hoặc đĩa ảo hóa chậm. |
