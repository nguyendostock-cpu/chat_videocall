# Báo Cáo Lỗi & Quan Sát Kỹ Thuật — Giai Đoạn 1 (`bug-reports.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng
- **Gói công việc**: `WP-11` — Kiểm định Độc lập Toàn diện Giai đoạn 1 (`qa-wp11`, Vòng 1 → Tái kiểm định Vòng 2)
- **Baseline Vòng 1**: Commit `e2ecf54` | **Baseline Nghiệm thu Vòng 2**: Commit `7c61d9a`
- **Ngày cập nhật**: 2026-11-23

---

## 1. Tổng Hợp Thống Kê Lỗi Sau Tái Kiểm Định Vòng 2 (Defect Summary)

| Mức Độ Nghiêm Trọng (Severity) | Mở (`OPEN`) | Đã Đóng (`VERIFIED / CLOSED`) | Ghi Chú |
| :--- | :---: | :---: | :--- |
| **Critical (`Sev-1` / Blocker)** | **0** | **0** | 0 lỗi sập tiến trình, mất tin đã ACK (`60/60 = 0%`), lộ PII (`0%`) hay vượt quyền Auth/RBAC/Quota. |
| **Major (`Sev-2` / High)** | **0** | **2** (`BUG-P1-001`, `BUG-P1-002`) | Đã sửa triệt để trên `main` (`7c61d9a`) và tái kiểm định độc lập PASS 100% ở Vòng 2. |
| **Minor (`Sev-3` / Medium)** | **0** | **1** (`BUG-P1-003`) | Đã bổ sung `ALERT_WEBHOOK_URL` Zero-PII (`5/5` kịch bản lỗi PASS) và bảo toàn bản backup hợp lệ cũ. |
| **Cosmetic / Observation (`Sev-4` / Info)** | **0** *(4 quan sát theo dõi)* | **0** | Phụ thuộc bắc cầu không gọi tới (`rsa 0.9.10`), phân loại `PoolTimedOut`, số vòng lặp SQL trên `SendMessage` & 2 mục từ Wave 2.5. |
| **TỔNG LỖI MỞ (`OPEN DEFECTS`)** | **0** | **3** | **Phán quyết Vòng 2: `[PASS - ĐẠT DoD]` — 0 lỗi mở, đủ điều kiện mở cổng `WP-12` (`Gate 3`).** |

---

## 2. Hồ Sơ Các Lỗi Đã Khắc Phục & Nghiệm Thu Độc Lập (`VERIFIED / CLOSED`)

### `BUG-P1-001` — `[Sev-2 / Major]` `restore-with-epoch-bump.sh` thất bại với lỗi `cannot drop inherited constraint` khi khôi phục tại chỗ (in-place) trên PostgreSQL 18 đã có phân vùng `messages_*`

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `e2ecf54` → Khắc phục & Nghiệm thu độc lập tại `7c61d9a`)*
- **Thành phần**: [restore-with-epoch-bump.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/restore-with-epoch-bump.sh#L179-L216)
- **Truy vết Yêu cầu**: `US-042` AC#2 ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md#L465))
- **Tóm tắt lỗi Vòng 1**: Khi chạy in-place trên DB PostgreSQL 18.7 đã có phân vùng con `messages_*`, `pg_restore --clean --if-exists --single-transaction` phát lệnh `ALTER TABLE IF EXISTS ONLY public.messages_<date> DROP CONSTRAINT ...` trước khi xóa bảng, gây lỗi `ERROR: cannot drop inherited constraint` và rollback trước khi tăng `timeline_epoch + 1`.
- **Giải pháp đã áp dụng (`7c61d9a`)**: Sau khi xác minh SHA-256, giải mã AES-256-CBC và kiểm tra `pg_restore --list` thành công (khi `DRY_RUN=false`), thực thi giao dịch nguyên tử `DROP SCHEMA IF EXISTS public CASCADE; CREATE SCHEMA public;` rồi chạy `pg_restore --no-owner --no-privileges --single-transaction` (bỏ `--clean --if-exists`), tiếp nối bằng khối `EPOCH_BUMP_SQL`.
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-wp11`)**:
  - Kiểm tra `CR = 0` (`100% LF`) và `bash -n`: **PASS** (`Exit 0`).
  - **Scenario A (DB rỗng `chat_qa_r2_empty`)**: `--dry-run` & restore `Exit 0`; `global_timeline_epoch = 2`, `conversations`: `timeline_epoch = 2, min_retained_seq_id = 43, head_seq_id = 42`, `Tier 3 messages = 0, idempotency = 0`.
  - **Scenario B (In-place trên DB `chat_qa_r2_drill` có sẵn dữ liệu + phân vùng `messages_2026_11_22`, `messages_2026_12_25`)**: `--dry-run` & restore `Exit 0`, **`0` lỗi `cannot drop inherited constraint`**, dọn sạch 17 đối tượng cũ (gồm phân vùng dư `messages_2026_12_25`), `global_timeline_epoch = 2`, `conversations`: `timeline_epoch = 2, min_retained_seq_id = 43, head_seq_id = 42`, `Tier 3 = 0`. Đã `DROP DATABASE` sạch cả 2 DB tạm.

---

### `BUG-P1-002` — `[Sev-2 / Major]` Tìm kiếm FTS5 `vi_norm` trên 100.000 tin nhắn tiếng Việt vượt trần SLO `≤ 30 ms` Desktop (`US-015` AC#1)

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `e2ecf54` → Khắc phục & Nghiệm thu độc lập tại `7c61d9a`)*
- **Thành phần**: [search.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/reader/search.rs#L15-L96), [reader/tests.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/reader/tests.rs)
- **Truy vết Yêu cầu**: `US-015` AC#1 & AC#2 ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md#L192-L193))
- **Tóm tắt lỗi Vòng 1**: Câu SQL cũ dùng `ORDER BY bm25(fts_messages) ASC, m.created_at_ms DESC` tạo `USE TEMP B-TREE FOR ORDER BY`, buộc SQLite gọi `snippet(fts_messages, ...)` + `vi_norm` NFD C-FFI trên hàng chục nghìn dòng khớp prefix `"term"*` trước `LIMIT 50` (`P95 = 98.164 ms` ở `--release`).
- **Giải pháp đã áp dụng (`7c61d9a`)**: Chuyển cả `SQL_SEARCH_FTS_GLOBAL` và `SQL_SEARCH_FTS_IN_CONVERSATION` sang `ORDER BY fts_messages.rowid DESC` (khớp tự nhiên chiều quét ngược doclist FTS5 `INDEX 192:M1`, `0` `TEMP B-TREE`), giúp SQLite chỉ tính `snippet()` cho đúng `<= LIMIT` dòng kết quả rồi dừng quét sớm; thêm guard `limit == 0` trả `Ok(vec![])` và unit test khóa cứng `EXPLAIN QUERY PLAN`.
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-wp11`)**:
  - `cargo test -p core-sdk --lib`: **`56/56` passed** (gồm `search_messages_fts_query_plans_avoid_temp_btree_sort` & `search_messages_fts_paginates_newest_first_without_duplicates_and_handles_zero_limit`).
  - `cargo test --release -p core-sdk --test fts_100k_benchmark_test -- --nocapture --test-threads=1`: **PASS 100%**
    - Cold-start: **`28.91 ms`** (`≤ 800 ms` Desktop SLO)
    - FTS5 100k tin (120 truy vấn hỗn hợp): **`P50 = 4.265 ms`**, **`P95 = 20.520 ms`** (`≤ 30.0 ms` Desktop SLO — **nhanh hơn 4,78×** so với Vòng 1), **`P99 = 24.759 ms`**, **`Max = 24.786 ms`**.

---

### `BUG-P1-003` — `[Sev-3 / Minor]` Thiếu cơ chế bắn cảnh báo Ops (`Sev-1`/`Sev-2` Webhook) khi script backup hoặc restore thất bại

- **Trạng thái**: **`VERIFIED / CLOSED`** *(Phát hiện ở Vòng 1 `e2ecf54` → Khắc phục & Nghiệm thu độc lập tại `7c61d9a`)*
- **Thành phần**: [backup-persistent.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/backup-persistent.sh#L37-L95), [restore-with-epoch-bump.sh](file:///D:/Project/Idea/chat_videocall/deploy/backup/restore-with-epoch-bump.sh#L46-L115)
- **Truy vết Yêu cầu**: `US-042` AC#3 ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md#L466))
- **Giải pháp đã áp dụng (`7c61d9a`)**: Bổ sung `ALERT_WEBHOOK_URL`, hàm `send_alert` JSON Zero-PII (`service: "chat-gateway"`, `Sev-2` cho backup / `Sev-1` cho restore), `trap 'on_err $LINENO' ERR`, `unset CHAT_BACKUP_PASS` trên mọi nhánh thoát và ghi staging `.tmp.$$` trước khi `mv`.
- **Bằng chứng tái kiểm định độc lập Vòng 2 (`qa-wp11`)**:
  - **Scenario C (5 tình huống lỗi thực tế với HTTP listener cục bộ)**: Thiếu file archive (`Sev-1`), sai passphrase giải mã (`Sev-1`), sửa lệch checksum SHA-256 (`Sev-1`), thiếu passphrase khi backup (`Sev-2`), `pg_dump` DB không tồn tại (`Sev-2`) → nhận đủ **`5/5` gói JSON hợp lệ**, kiểm toán tự động xác nhận **`0%` rò rỉ passphrase/PII** (`ZERO_PII_WEBHOOK_AUDIT=PASS`), và bản backup hợp lệ liền trước vẫn vượt qua `sha256sum -c` (`OK`).

---

## 3. Các Quan Sát Kỹ Thuật Không Chặn Cổng (`OBSERVATIONS / NON-BLOCKING`)

| Mã Quan Sát | Phân Loại | Nội Dung & Đánh Giá Rủi Ro Thực Tế |
| :--- | :--- | :--- |
| **`OBS-P1-001`** | Chuỗi cung ứng (`Cargo.lock`) | `jsonwebtoken v11.1.0` kéo phụ thuộc bắc cầu `rsa v0.9.10` (`RUSTSEC-2023-0071`). **Không thể khai thác (`0%` reachable)** vì `Ed25519JwtCodec` ([security.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/security.rs)) khóa cứng duy nhất `Algorithm::EdDSA` và `clippy.toml` cấm `Validation::default()`. |
| **`OBS-P1-002`** | Kiến trúc (Từ Wave 2.5) | Hai ghi chú theo dõi từ `wave-2.5-refactor-critique.md` (`MED-W25-02`, `LOW-W25-01`) đã xác minh đạt `0` vi phạm qua `check-dependency-policy.{ps1,sh}`. |
| **`OBS-P1-003`** | Xử lý lỗi DB Pool (`sqlx`) | Các repository bọc chung `sqlx::Error` vào `AppError::Storage` (`500 INTERNAL`). Phân loại riêng `sqlx::Error::PoolTimedOut` sang `503 SERVICE_UNAVAILABLE` ở GĐ2+ sẽ khớp sát hơn với [api-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/api-design.md#L880) §5 #16. |
| **`OBS-P1-004`** | Vòng lặp SQL `SendMessage` | `handle_send_message` ([handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/ws_dispatch/handlers.rs#L21-L64)) chạy tuần tự `get_detail` + `block_checker` + `allocate_message` + `fanout_message` trước khi trả `SendMessageAck`. Khuyến nghị ở GĐ2+ gộp kiểm tra thành viên + block và tách fanout sau khi xếp hàng ACK để tối ưu thêm độ trễ khi DB ở xa. |
