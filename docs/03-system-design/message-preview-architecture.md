# RFC Kiến Trúc Xem Trước Tin Nhắn Cuối Danh Sách Hội Thoại (`message-preview-architecture.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Đợt công việc (Wave)**: **Sub-Wave 5.1A** — Sửa lỗi rò rỉ JSON `CALL_EVENT` & Chuẩn hóa Typed Conversation Preview
- **Vai trò chủ trì**: `agile-tech-lead` (đồng thuận cùng `agile-researcher` `#208`/`#212`, `agile-ui-ux` `#209`/`#211`, và đã vá triệt để Vòng 1 `critic-preview` `#223`: `BLK-W51-03/04`, `HRK-W51-01/02`, `MED-W51-01/02/05`)
- **Trạng thái**: Revised (Post-Critique Round 1) — Sẵn sàng Gate 2 Re-Review (`critic-preview`)
- **Cập nhật lần cuối**: 2026-11-26
- **Tài liệu liên quan**:
  - [media-attachment-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/media-attachment-review.md) *(Request B — chạy ở **Sub-Wave 5.1B** sau khi merge 5.1A)*
  - [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md) *(Request C — chạy ở **Sub-Wave 5.1B** sau khi merge 5.1A)*
  - [wave-5-1-design-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/wave-5-1-design-critique.md)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)
  - [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md)

---

## 1. Bối Cảnh Sự Cố, Mục Tiêu & Lộ Trình Phân Đợt (5.1A → 5.1B)

### 1.1. Mô tả sự cố thực tế
Trên môi trường kiểm thử thực tế (Android / MuMuPlayer), tại danh sách hội thoại (`ConversationListPage` và `ConversationMasterPane`), dòng xem trước (`last_message_preview`) dưới tên cuộc trò chuyện hiển thị trực tiếp chuỗi JSON thô bị cắt cụt làm lộ `call_id` và trường nội bộ:

```text
{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration…
```

Kiểm toán toàn trình 3 tầng (`server/gateway` → `core-sdk` → `client/lib`) cho thấy đây là hệ quả của **8 nguyên nhân gốc rễ (`RC-01`..`RC-08`)** dọc theo đường ống tạo, đồng bộ, cập nhật, sao lưu, tìm kiếm và kết xuất `conversations.last_message_preview`.

### 1.2. Mục tiêu thiết kế & Lộ trình Phân Đợt Không Xung Đột (`BLK-W51-04`)
1. **Triệt tiêu 100% rò rỉ JSON / UUID / token nội bộ** trên 5 OS cho tất cả loại sự kiện cuối (`CALL_EVENT`, `MEDIA`, `SYSTEM_GROUP`, `REVOKED`, `E2EE`, `SYSTEM_SYNC_GAP`, `SYSTEM_EPOCH_RESET`, `TEXT`, phòng trống).
2. **Trình tự thực thi 2 đợt bắt buộc (loại bỏ hoàn toàn xung đột file dùng chung & FRB/SQLite giữa 3 RFC)**:
   - **`Sub-Wave 5.1A` (RFC này — Request A, ship ngay)**: Giữ cứng **SQLite `v2` (`CURRENT_SCHEMA_VERSION = 2`)**, **`0` thay đổi chữ ký FRB v2 (`git diff --exit-code client/lib/src/rust/`)**, **`0` đổi Server/Proto**. Dev Rust (`core-sdk/src/**`) và Dev Flutter (`client/lib/**`, `client/test/**`) chạy song song 100% rồi merge sạch vào `main`.
   - **`Sub-Wave 5.1B` (Request B `M1` + Request C `S-Phase 1`, thực hiện SAU khi 5.1A đã merge)**: Nâng hợp nhất **SQLite `v3` (`migrations_v3.rs`)** và chạy **`1` lần `flutter_rust_bridge_codegen` duy nhất** cho cả Request B & Request C.
3. **Bất biến 0% False-Positive & Anti-Spoofing**: Người dùng nhắn `TEXT` chứa JSON `{"call_id":...}`, ký tự điều khiển `\u{001F}`, hay ký tự đảo chiều Unicode Bidi vẫn hiển thị an toàn như văn bản thuần.
4. **Tự chữa lành CSDL SQLite cũ (Self-Heal) an toàn**: Thiết bị đã nhiễm dữ liệu bẩn như MuMuPlayer tự khôi phục preview sạch ngay lần khởi động đầu tiên **không cần xóa app data, không cần mạng, 0 ms nháy JSON**.
5. **Khắc phục lỗ hổng quyền riêng tư (Privacy Leak)** khi chỉnh sửa/thu hồi tin nhắn (`Live Edit/Revoke`, `Outbox Edit/Revoke ACK`, `Tombstones`, `Offline E2EE Edit`, `Backup Import`).
6. **Trải nghiệm thống nhất 5 OS (WCAG 2.2 AA)**: Icon `14dp` (Material Icons có sẵn, `0` gói mới), song ngữ `VI`/`EN` động, lọc tìm kiếm trên văn bản thân thiện đã giải mã, 1 dòng ellipsis sạch ở `390px` / `900px` / `1280px`.

---

## 2. Bản Đồ Nguyên Nhân Gốc Rễ Toàn Trình (End-to-End Root-Cause Map)

### 2.1. Sơ đồ luồng dữ liệu gây lỗi hiện tại

```mermaid
flowchart TD
    S["Server: CallEventRecord (types.rs:154-193)\nGhi JSON vao ca body_text va metadata_json"] --> W["Protobuf MessageItem (msg_type=CALL_EVENT)"]
    W --> D["core-sdk: convert_proto_message (domain.rs:156)\nGiu nguyen body_text = JSON cho CallEventBubble"]
    D --> H["core-sdk: build_message_preview (header.rs:17-37)\nCheck body_text TRUOC match msg_type!"]
    H -->|"RC-01: Cat 120 ky tu JSON + '…'\n(nhanh CALL_EVENT la dead code)"| DB[("SQLite: conversations.last_message_preview\nChua JSON cut ban")]
    E["Live Edit / Revoke & Outbox ACK\n(apply.rs:115-157, dispatcher.rs:300-345)"] -->|"RC-04: Chi sua bang messages\nKHONG refresh conversations"| DB
    U["Group Rename / Avatar\n(api/conversations.rs:128)"] -->|"RC-05: summary_resp_to_row\nDe last_message_preview = None"| DB
    B["Backup / LAN Import\n(backup_transfer/archive.rs:171)"] -->|"RC-06: Merge preview cu + tombstones\nKHONG recompute preview"| DB
    DB -->|"RC-06: list_conversations doc thang\nKHONG self-heal DB cu"| UI["Flutter UI: ConversationMasterTile\n(conversation_master_tiles.dart:43-46)"]
    DB -->|"RC-07: Loc truc tiep raw string\nKhop sai 'call_id', UUID, '{'"| FLT["Search Filter\n(ConversationListPage & MasterPane)"]
```

### 2.2. Ma trận chi tiết 8 nguyên nhân gốc rễ (`RC-01`..`RC-08`)

| Mã | Vị trí mã nguồn chính xác | Cơ chế lỗi & Tác động thực tế |
| :--- | :--- | :--- |
| **RC-01 (Chính)** | [types.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/signaling/types.rs#L140-L193), [header.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/header.rs#L17-L37), [header.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/header.rs#L124-L133) | Server đặt JSON `CallEventRecord` vào **cả** `body_text` lẫn `metadata_json`. Trong `core-sdk`, `build_message_preview()` kiểm tra `body_text` (`L25–30`) **trước** `match msg_type` (`L31–36`), khiến nhánh `"CALL_EVENT"` (`L33`) là **dead code** và JSON bị cắt tại 120 ký tự thêm `…` ghi thẳng vào `conversations.last_message_preview`. `header.rs:125` fallback cứng `"TEXT"` khi `record` là `None`. |
| **RC-02** | [header.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/header.rs#L22-L36), [repo.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/repo.rs#L14-L28), [enqueue.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/enqueue.rs#L95-L105), [enqueue.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/enqueue.rs#L310), [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L47-L58) | Rust hardcode chuỗi tiếng Việt (`"Tin nhắn đã bị thu hồi"`, `"[Tệp đính kèm]"`, `"[Thông báo nhóm]"`). `SQL_GET_LATEST_ROOM_MESSAGE` chỉ SELECT `(msg_type, body_text, revoked_at_ms, created_at_ms)` — thiếu `metadata_json`, `sender_id`, `media_id`, `send_status`. Khi gửi media outbound, `enqueue_media_message` ghi `metadata_json = "{}"` dù `api/media.rs` đã có `UploadedMediaResult`. |
| **RC-03** | [apply.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/apply.rs#L333-L351), [domain.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/domain.rs#L266-L299), [header.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/header.rs#L97-L99), [repo.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/repo.rs#L25) | Khi giải mã E2EE lỗi (`Desync`), `body_text = None` và `metadata_json` ghi `{"e2ee_desync":true}` → `build_message_preview` trả `None` → `header.rs:97` bỏ qua cập nhật, **kẹt preview tin cũ**. `build_message_metadata_json` chưa lưu cờ `"e2ee": true` khi có `e2ee_ciphertext`. Phòng chỉ có marker `SYSTEM_SYNC_GAP`/`SYSTEM_EPOCH_RESET` rơi về phòng trống. |
| **RC-04 (Privacy)** | [apply.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/apply.rs#L115-L157), [apply.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/apply.rs#L229-L330), [dispatcher.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/dispatcher.rs#L300-L345) | `apply_live_edited_event`, `apply_live_revoked_event`, `apply_edit_ack`, `apply_revoke_ack` chỉ sửa bảng `messages`, **không** làm mới `conversations.last_message_preview` và **không** phát `ConversationUpserted` → tin cuối đã thu hồi vẫn lộ nguyên văn ngoài danh sách chat; `apply_offline_edits` (`L267-285`) chưa giải mã `edited.e2ee_ciphertext`; `apply_tombstones`/`apply_offline_edits` bỏ sót phòng ngoài `response.statuses`. |
| **RC-05** | [conversations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/conversations.rs#L126-L134), [conversations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/conversations.rs#L151-L163) | `update_conversation()` dùng `summary_resp_to_row(&resp, now_ms)` và trả `map_conversation_summary_resp(resp)` → **xóa trắng `last_message_preview = None`** mỗi khi đổi tên/avatar nhóm. Đồng thời `add_conversation_members()` (`L151-163`) thiếu `upsert_user_cache` cho thành viên mới, làm preview `SYSTEM_GROUP` không tra được `display_name`. |
| **RC-06** | [conversations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/conversations.rs#L27-L42), [mappers_chat.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/mappers_chat.rs#L171), [delta.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/watermark_sync/delta.rs#L84-L87), [archive.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs#L171-L195) | Không có tự chữa lành cho SQLite cũ đã nhiễm JSON (MuMuPlayer); `advance_sync_after_gap_fill` chặn bằng `if is_none()`; `merge_snapshot_into_db` nhập lại preview cũ & áp dụng tombstones mà không recompute preview. |
| **RC-07** | [conversation_list_page.dart](file:///D:/Project/Idea/chat_videocall/client/lib/pages/chat/conversation_list_page.dart#L96-L103), [conversation_master_pane.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/conversation_master_pane.dart#L76-L86) | Lọc trực tiếp trên `item.lastMessagePreview?.toLowerCase().contains(_filterQuery)` → khớp sai `"call_id"`, `"duration"`, `"{"`, UUID, hoặc token nội bộ. |
| **RC-08** | [conversation_master_tiles.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/conversation_master_tiles.dart#L43-L46), [conversation_master_tiles.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/conversation_master_tiles.dart#L113-L135) | Tile chỉ render 1 `Text` thuần, hardcode fallback VI, thiếu icon `14dp`, thiếu tone màu WCAG AA (`error` missed call, `italic` revoked/desync), thiếu `tabularFigures`. |

### 2.3. Các bất biến đã kiểm chứng AN TOÀN (Không được phá vỡ)
1. **Giữ nguyên `messages.body_text` của `CALL_EVENT`**: `CallEventBubble` ([call_event_bubble.dart:19](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/call/call_event_bubble.dart#L19)) và `CallHistoryEventMeta.parse()` ([call_history_event.dart:27-91](file:///D:/Project/Idea/chat_videocall/client/lib/entities/call/call_history_event.dart#L27-L91)) đọc trực tiếp JSON từ `messages.body_text`. **Không sửa `messages.body_text` hay `server/gateway`**.
2. **FTS5 đã sạch 100%**: 3 trigger tại [migrations.rs:130-161](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/migrations.rs#L130-L161) chỉ index `msg_type IN ('TEXT', 'MEDIA') AND revoked_at_ms IS NULL`.
3. **Server Push đã Zero-PII 100%**: `server/gateway/src/push/domain.rs` không đẩy `body_text`/`last_message_preview` qua APNs/FCM.
4. **Hướng cuộc gọi (`in` vs `out`) 0 đổi Server/Proto**: `CallEventRecord.actor_user_id` luôn là `caller_user_id` (`messages.sender_id`) → `dir = out` khi `sender_id == current_user_id`, `in` khi khác, `unk` khi thiếu `current_user_id`.
5. **Quy tắc Desktop Notifications**: Mọi caller tương lai của `DesktopNotificationBridge.notifyIncomingMessage` bắt buộc truyền kết quả đã giải mã từ `formatConversationPreview(...)`.

---

## 3. So Sánh Các Phương Án Kiến Trúc & Quyết Định Chọn (ADR)

### 3.1. Mô tả 3 phương án đánh giá
- **PA-A — Chuỗi bản địa hóa cố định trong `core-sdk` + Regex đoán loại ở Flutter UI**: Rust hardcode văn bản dịch sẵn; Dart dùng regex đoán icon/màu.
- **PA-B — Mã hóa có cấu trúc gắn Sentinel Control-Char (`\u{001F}p1|...`) trong `last_message_preview: Option<String>` (Đề xuất chọn)**: Giữ nguyên cột SQLite `v2` & chữ ký FRB v2 (`0` diff FFI); `TEXT` lọc sạch control chars + Bidi/Line-Separator; mọi sự kiện có cấu trúc mang sentinel `\u{001F}p1|...`; Dart giải mã sang `ConversationPreviewView` hỗ trợ `VI`/`EN`, icon `14dp`, màu WCAG 2.2 AA và tìm kiếm sạch.
- **PA-C — Nâng Schema SQLite `v3` & Đổi DTO FRB v2 thêm `last_message_type` / `last_message_meta`**: Thêm cột DB + đổi `ConversationSummaryDto` + regen FRB v2 5 OS ngay cho Request A.

### 3.2. Bảng đánh giá Tradeoffs

| Tiêu chí đánh giá | PA-A (Chuỗi dịch cứng + Regex) | **PA-B (Structured Sentinel `\u{001F}p1\|...`, 0 đổi FRB v2)** | PA-C (SQLite `v3` + Đổi DTO FRB v2) |
| :--- | :--- | :--- | :--- |
| **Thay đổi chữ ký FRB v2 (5.1A)** | Không (`0` diff) | **Không (`0` diff — ship 5.1A ngay lập tức)** | Có (breaking FFI ngay ở 5.1A) |
| **Schema SQLite & Backup `v2`** | Không đổi (`v2`) | **Không đổi (`v2`, tương thích 2 chiều `v2 ↔ v3`)** | Đổi schema ngay ở 5.1A |
| **Đa ngôn ngữ `VI` / `EN` động** | **Thất bại** | **Xuất sắc** (đổi ngôn ngữ cập nhật tức thì) | Xuất sắc |
| **0% False-Positive & Anti-Spoofing** | **Thất bại** | **Tuyệt đối (bất biến toán học)** | Tuyệt đối |
| **Độ giàu ngữ nghĩa UI (Icon, màu, `dir`, `MM:SS`)** | Hạn chế, dễ gãy | **Đầy đủ 100%** | Đầy đủ 100% |
| **Chi phí RAM / FFI / Disk** | Thấp | **Tối thiểu** (~20–120 B/phòng, 0 cột thừa) | Trung bình |
| **Rủi ro & Tốc độ bàn giao 5.1A** | Nợ kỹ thuật cao | **Thấp — dứt điểm `RC-01..RC-08` trong 5.1A** | Cao |

### 3.3. Quyết định kiến trúc (ADR Recommendation)
**CHỌN PA-B (`\u{001F}p1|...` Structured Sentinel Encoding)** cho **Sub-Wave 5.1A**:
- Đạt 100% độ giàu ngữ nghĩa và an toàn của PA-C trong khi giữ **0 thay đổi FRB v2** và **0 schema bump** ở 5.1A.
- Chỉ xem xét PA-C trong tương lai nếu preview mở rộng sang nội dung giàu nhiều trường vượt khung 1 dòng (thumbnail nội tuyến, reaction stack); khi đó nhờ tầng Dart đã tách sạch `ConversationPreviewView`, chỉ cần đổi 1 hàm parser.

---

## 4. Thiết Kế Chi Tiết Hệ Thống (PA-B)

### 4.1. Đặc tả định dạng lưu trữ & Ngữ pháp Token (`\u{001F}p1|...`)

1. **Nhánh 1 — `TEXT` (kể cả `EDITED`)**:
   - Không có sentinel đầu chuỗi.
   - Đi qua `sanitize_single_line(raw, MAX_PREVIEW_CHARS = 120)`: thay mọi ký tự bị cấm bằng khoảng trắng `' '`, bao gồm:
     - Toàn bộ `ch.is_control()` (`U+0000..=U+001F`, `U+007F`, `U+0080..=U+009F`);
     - Ký tự ngắt dòng Unicode (`U+2028` Line Separator, `U+2029` Paragraph Separator) (`MED-W51-02`);
     - Nhóm ký tự đảo chiều **Unicode Bidi Override/Isolate** (`U+202A..=U+202E`, `U+2066..=U+2069`) (`MED-W51-02` — chặn kỹ thuật giả mạo đuôi tệp như `fdp.exe` → `exe.pdf`).
   - Sau đó gom whitespace liên tiếp thành 1 khoảng trắng, trim hai đầu, cắt `<= 120` ký tự Unicode (thêm `'…'` nếu bị cắt).
   - **Bất biến**: `TEXT` không bao giờ bắt đầu hay chứa `\u{001F}`.
2. **Nhánh 2 — Structured Preview Envelope `v1`**:
   - Bắt đầu chính xác bằng `\u{001F}p1|`.
   - **Quy tắc Fixed-Arity Header + Single Trailing Remainder**: các trường đầu là token ASCII `[a-z0-9_]`; tối đa 1 trường free-text ở cuối (lấy toàn bộ phần dư sau dấu `|` cuối cùng → ký tự `|` trong caption, tên tệp, tên nhóm được giữ nguyên 100% không cần escape; mọi free-text tail cũng đi qua `sanitize_single_line(..., 96)`).

| Loại sự kiện | Định dạng chuẩn trong `last_message_preview` | Quy tắc sinh (Rust) & Ràng buộc trường |
| :--- | :--- | :--- |
| **`TEXT`** *(kể cả `EDITED`)* | `<sanitized_text>` | `sanitize_single_line(body, 120)`. |
| **`CALL_EVENT`** | `\u{001F}p1\|call\|<media>\|<outcome>\|<dir>\|<duration_secs>` | `<media>` ∈ `{audio, video, unk}`; `<outcome>` ∈ `{completed, missed, canceled, rejected, unk}`; `<dir>` ∈ `{in, out, unk}`; `<duration_secs>` ∈ `u64` (`0` nếu không phải `completed`). Cố định 6 phần. |
| **`MEDIA`** | `\u{001F}p1\|media\|<kind>\|<optional_text>` | `<kind>` ∈ `{image, video, audio, file}` từ `metadata_json.media.mime_type` → `media_cache.mime_type` → đuôi `file_name` → `file`. `<optional_text>` (`<= 96` chars): `image`/`video`/`audio` lấy caption; `file` ưu tiên caption rồi tới `file_name` sạch (`!looks_like_raw_uuid`, không bắt đầu `{`). |
| **`SYSTEM_GROUP`** | `\u{001F}p1\|sys\|<event_kind>\|<optional_arg>` | `<event_kind>` ∈ `{created, updated, member_added, member_removed, role_changed, other}`. `<optional_arg>` (`<= 96` chars): `new_title` sạch cho `updated`, hoặc `display_name` tra từ `users_cache` (không bao giờ truyền raw UUID) cho `member_added`/`member_removed`. |
| **`REVOKED`** | `\u{001F}p1\|revoked` | Ưu tiên **cao nhất** (`revoked_at_ms.is_some()` luôn thắng mọi `msg_type`). |
| **`E2EE`** | `\u{001F}p1\|e2ee\|<state>` | `<state>` ∈ `{desync, encrypted}` (`"e2ee_desync": true` → `desync`; `body_text` rỗng & `"e2ee": true` → `encrypted`). |
| **`SYNC_MARKER`** *(chỉ fallback)* | `\u{001F}p1\|marker\|<kind>` | `<kind>` ∈ `{sync_gap, epoch_reset}` — chỉ dùng khi phòng có 0 tin thật. |
| **Forward-Compat** | `\u{001F}p<N>\|...` *(lạ)* | Dart fallback về `Tin nhắn mới` / `New message` (`tone: muted`, `icon: null`). |

> **Thứ tự ưu tiên tất định trong `encode_message_preview`**:
> `1. revoked` → `2. CALL_EVENT` → `3. MEDIA` → `4. SYSTEM_GROUP` → `5. SYSTEM_SYNC_GAP/EPOCH_RESET` → `6. e2ee_desync` → `7. sanitized TEXT` → `8. e2ee encrypted` → `9. None`.

### 4.2. Chứng minh Bất Biến 0% False-Positive & Anti-Spoofing

| Kịch bản tấn công / biên | Xử lý tại Rust (`core-sdk`) | Xử lý tại Dart (`formatter`) | Kết quả hiển thị |
| :--- | :--- | :--- | :--- |
| User nhắn `TEXT`: `{"call_id":"01a21557-...","outcome":"missed"}` | `msg_type == "TEXT"` → giữ nguyên văn bản, **0 gắn `\u{001F}`** | Không bắt đầu `\u{001F}` → **không chạy JSON parser** | Hiện nguyên văn tin user nhắn (0% false-positive) |
| Kẻ xấu dán `\u{001F}p1\|call\|video\|missed\|in\|0` hoặc Bidi `U+202E` vào `TEXT` | `sanitize_single_line` thay sạch `is_control()`, `U+2028/2029`, và Bidi `U+202A..=U+202E`/`U+2066..=U+2069` bằng `' '` | Không bắt đầu `\u{001F}` → trả `TEXT` thuần | Hiện văn bản thường an toàn (0% UI/Bidi spoofing) |
| Tên tệp `MEDIA` hoặc `target_user_id` là UUID / `{...}` | Rust chặn `looks_like_raw_uuid` & `starts_with('{')` | Dart kiểm tra lặp lại (*Defense-in-Depth*) | Fallback sạch: `Tệp đính kèm` / `Đã thêm thành viên mới` |
| Token tương lai `\u{001F}p2\|poll\|...` | Giữ nguyên hoặc recompute theo `messages` | Version/kind lạ → fallback an toàn | `Tin nhắn mới` / `New message`, 0 lộ token thô |

### 4.3. Quy Trình Tự Chữa Lành SQLite Cũ (Safe SQLite Self-Heal)

1. **Cổng idempotency**: `local_meta['preview_format_version'] = '1'` (`0` tăng `PRAGMA user_version` ở 5.1A).
2. **Thời điểm thực thi (Zero-Flash)**: Chạy đồng bộ trong `runtime_bootstrap.rs::build_and_start_runtime_with_phase4()` ngay sau bước đọc `META_CURRENT_USER_ID` (`L211`) và **trước khi `init_runtime` trả `Ok(())`**, thông qua 1 lệnh trên `SqliteWriterHandle` (`< 5 ms` lần đầu sau nâng cấp, `< 0.1 ms` các lần sau).
3. **Thuật toán chọn tin mới nhất 3 tầng chống che khuất `seq_id IS NULL` (`HRK-W51-01`)**:
   Trong **1 giao dịch `BEGIN IMMEDIATE`**, với từng `conversations.id`, **truy vấn đồng thời** ứng viên Tầng (a) và Tầng (b) (cả 2 đều dùng đúng chỉ mục sẵn có, `O(log N)`, `0` temp B-tree):
   - **Ứng viên Tầng (a) — Pending Outbox (`idx_messages_pending_outbox`)**:
     ```sql
     SELECT msg_type, body_text, metadata_json, sender_id, media_id,
            send_status, revoked_at_ms, created_at_ms
     FROM messages
     WHERE conversation_id = ?1 AND seq_id IS NULL
     ORDER BY created_at_ms DESC, local_rowid DESC
     LIMIT 1
     ```
   - **Ứng viên Tầng (b) — Committed Non-Marker (`idx_messages_timeline_page`)**:
     ```sql
     SELECT msg_type, body_text, metadata_json, sender_id, media_id,
            send_status, revoked_at_ms, created_at_ms
     FROM messages
     WHERE conversation_id = ?1
       AND seq_id IS NOT NULL
       AND msg_type NOT IN ('SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET')
     ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC
     LIMIT 1
     ```
   - **Luật phân xử tất định (`select_latest_preview_candidate`)**:
     - Nếu cả `cand_a` và `cand_b` cùng tồn tại: **loại bỏ `cand_a` nếu `cand_a.send_status IN ('FAILED_NO_PERMISSION', 'FAILED_PAYLOAD_TOO_LARGE')`** (tin lỗi vĩnh viễn theo `dispatcher.rs:153-180` không bao giờ được đè tin mới!); sau đó chỉ chọn `cand_a` khi **`cand_a.created_at_ms >= cand_b.created_at_ms`**, ngược lại chọn `cand_b`.
     - Nếu chỉ 1 trong 2 tồn tại → chọn ứng viên đó.
     - Nếu cả (a) và (b) đều rỗng → truy vấn **Tầng (c)** (`seq_id IS NOT NULL AND msg_type IN ('SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET')`, `idx_messages_timeline_page`, `LIMIT 1`).
   - **Bổ sung ngữ cảnh nhẹ**: `MEDIA` có `metadata_json == "{}"` & `media_id IS NOT NULL` → tra `media_cache`; `SYSTEM_GROUP` có `target_user_id` → tra `users_cache`.
   - **Nhánh Orphan Legacy cho JSON cụt 120 ký tự trên MuMuPlayer (`MED-W51-01`)**:
     - Do `serde_json` tuần tự hóa `CallEventRecord` theo thứ tự bảng chữ cái (`call_id` 50 + `duration_secs` ~20 + `ended_at_ms` 28 + `media_kind` 21 = **119 ký tự**), hàm `truncate_chars(..., 120)` cũ **luôn cắt đứt ngay trước trường `"outcome"`**!
     - Vì vậy, chỉ khi `messages` có `0` dòng cho phòng đó trong đợt di trú `preview_format_version`, hàm `heal_orphan_legacy_preview(raw)`:
       - Nếu `raw` bắt đầu bằng `{"call_id":"` và chứa `"duration_secs":` (hoặc parse JSON hợp lệ có `"call_id"`): trích `media_kind` (`audio`/`video`/`unk`), `duration_secs`, `outcome`. **Nếu `"outcome"` bị cắt mất nhưng `duration_secs > 0` → suy diễn `outcome = completed`** (giữ chính xác hiển thị thời lượng `MM:SS` thay vì rơi về `unk`!).
       - Khớp chính xác 4 chuỗi hardcode cũ (`[Cuộc gọi]`, `[Tệp đính kèm]`, `[Thông báo nhóm]`, `Tin nhắn đã bị thu hồi`) → chuyển sang token `\u{001F}p1|...` tương ứng.
   - Ghi `local_meta['preview_format_version'] = '1'` và `COMMIT`.
4. **Backup / LAN Import & Tách `BACKUP_PAYLOAD_FORMAT_VERSION` (`BLK-W51-04`)**:
   - Trong [archive.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/backup_transfer/archive.rs#L160-L195): tách hằng số **`pub const BACKUP_PAYLOAD_FORMAT_VERSION: u32 = 2;`** khỏi `CURRENT_SCHEMA_VERSION` (vì cấu trúc `conversations`/`messages`/`tombstones` không đổi kể cả khi 5.1B nâng DB lên `v3`), và trong `merge_snapshot_into_db`:
     1. Kiểm tra `if !(1..=CURRENT_SCHEMA_VERSION).contains(&payload.schema_version)` trả `Err(BackupTransferError::InvalidInput(...))` (chặn định dạng tương lai lạ, đồng thời giữ tương thích 2 chiều `v2 ↔ v3`).
     2. Gọi `recompute_all_conversation_previews_in_tx(&tx, current_user_id.as_deref())` sau `apply_tombstones` và `SQL_REBUILD_FTS5`.

### 4.4. Chuỗi điểm móc làm mới Preview toàn trình ở `core-sdk` (Rust)

| Luồng nghiệp vụ | Tệp chịu trách nhiệm | Thay đổi cụ thể |
| :--- | :--- | :--- |
| **Leaf Pure Encoder & Self-Heal** | `storage/preview.rs` *(mới)* & `storage/preview_backfill.rs` *(mới)* | Tầng leaf `storage/`, `0` phụ thuộc vòng; chứa `encode_message_preview`, `sanitize_single_line` (lọc control + `U+2028/2029` + Bidi), `select_latest_preview_candidate`, `heal_orphan_legacy_preview`, `recompute_all_conversation_previews_in_tx`. |
| **Gắn cờ E2EE vào `metadata_json`** | `sync/watermark_sync/domain.rs` | Ghi `"e2ee": true` trong `build_message_metadata_json` khi `!item.e2ee_ciphertext.is_empty()`. |
| **Live Push & Recompute `None` (`HRK-W51-02`)** | `sync/watermark_sync/header.rs` & `repo.rs` | Dùng `encode_message_preview`; sửa `L125` dùng `map_proto_msg_type(item.msg_type)`. Trong `refresh_preview_from_latest_stored`, **bỏ guard `if preview.is_some()`** (`header.rs:175`), gán thẳng `conv.last_message_preview = recomputed;` (kể cả `None` khi phòng trở về rỗng sau khi hủy/xóa tin duy nhất!). |
| **Live/Offline Edit & Revoke + E2EE Edit Decrypt (`RC-04`, `HRK-W51-02`)** | `sync/watermark_sync/apply.rs` & `sync/watermark_sync/edit_decrypt.rs` *(mới)* | Refresh preview + phát `ConversationUpserted` ở `apply_live_edited_event`, `apply_live_revoked_event`, `apply_tombstones`, `apply_offline_edits` (gom `HashSet` phòng bị ảnh hưởng kể cả ngoài `statuses`). Tách helper giải mã `edited.e2ee_ciphertext` sang `edit_decrypt.rs` để `apply_offline_edits` không xóa trắng nội dung tin E2EE và giữ `apply.rs <= 385` LOC. |
| **Gap-Fill Delta (`RC-06`)** | `sync/watermark_sync/delta.rs` | Bỏ guard `if conv.last_message_preview.is_none()` ở `advance_sync_after_gap_fill`. |
| **Outbound Media & Outbox Edit/Revoke ACK** | `api/media.rs`, `sync/outbox/{enqueue,dispatcher,repo}.rs` | Truyền `OutboundMediaMeta` vào `enqueue_media_message` để ghi `metadata_json` & preview media tại `0 ms`; gắn `.with_current_user_id` cho `OutboxDispatcher` và refresh preview + phát `ConversationUpserted` ở `apply_edit_ack` & `apply_revoke_ack`. |
| **Group Update & Add Members (`RC-05`, `HRK-W51-02`)** | `api/conversations.rs` | Sửa `update_conversation()` dùng `merge_remote_summary_row` + `map_conversation_row`; bổ sung `upsert_user_cache` cho từng phần tử `resp.members` trong `add_conversation_members()` (`L151-163`). |
| **Cold-Start Self-Heal & Backup** | `api/runtime_bootstrap.rs`, `storage/writer/maintenance_ops.rs` *(mới)*, `backup_transfer/archive.rs` | Chạy `heal_legacy_conversation_previews` đồng bộ trước khi `init_runtime` trả về; gọi `recompute_all_conversation_previews_in_tx` trong `merge_snapshot_into_db`. |

---

## 5. Hợp Đồng Giao Diện & Trải Nghiệm Người Dùng 5-OS (UI/UX Contract)

Đặc tả thống nhất được xác nhận bởi `@ui-ux-preview` (`#209`, `#211`), tuân thủ [ui-ux-design-system.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/ui-ux-design-system.md) §10, **0 gói thư viện mới**, **0 token màu mới trong `AppSemanticColors`**.

### 5.1. Ma trận Ánh Xạ Icon (`14dp`), Nhãn Song Ngữ (`VI`/`EN`), Tone & Kiểu Chữ

| Loại sự kiện | Biến thể token `\u{001F}p1\|...` | Icon (`14dp` Material) | Nhãn `VI` | Nhãn `EN` | Tone & Typography |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`CALL_EVENT`** | `call\|audio\|completed\|*\|>0` / `0` | `Icons.call` | `Cuộc gọi thoại · MM:SS` / `Cuộc gọi thoại` | `Voice call · MM:SS` / `Voice call` | `normal`, `tabularFigures` |
| | `call\|video\|completed\|*\|>0` / `0` | `Icons.videocam` | `Cuộc gọi video · MM:SS` / `Cuộc gọi video` | `Video call · MM:SS` / `Video call` | `normal`, `tabularFigures` |
| | `call\|audio\|missed\|in\|0` *(hoặc `unk`)* | `Icons.call_missed` | `Cuộc gọi thoại nhỡ` | `Missed voice call` | **`alert`** (`colors.error`) |
| | `call\|video\|missed\|in\|0` *(hoặc `unk`)* | `Icons.missed_video_call` | `Cuộc gọi video nhỡ` | `Missed video call` | **`alert`** (`colors.error`) |
| | `call\|audio\|missed\|out\|0` | `Icons.call_missed_outgoing` | `Cuộc gọi thoại không trả lời` | `Unanswered voice call` | `muted` |
| | `call\|video\|missed\|out\|0` | `Icons.videocam_off_outlined` | `Cuộc gọi video không trả lời` | `Unanswered video call` | `muted` |
| | `call\|audio\|canceled\|*\|0` | `Icons.call_end` | `Cuộc gọi thoại đã hủy` | `Canceled voice call` | `muted` |
| | `call\|video\|canceled\|*\|0` | `Icons.videocam_off_outlined` | `Cuộc gọi video đã hủy` | `Canceled video call` | `muted` |
| | `call\|audio\|rejected\|*\|0` | `Icons.call_missed_outgoing` | `Cuộc gọi thoại bị từ chối` | `Declined voice call` | `alert` (`dir=in`) / `muted` (`out`/`unk`) |
| | `call\|video\|rejected\|*\|0` | `Icons.videocam_off_outlined` | `Cuộc gọi video bị từ chối` | `Declined video call` | `alert` (`dir=in`) / `muted` (`out`/`unk`) |
| | `call\|unk\|<outcome>\|<dir>\|<dur>` *(orphan)* | Bộ icon audio tương ứng | Tái dùng `callEvent*` (`Cuộc gọi` [· `MM:SS`] / `nhỡ` / `đã hủy` / `bị từ chối`) + `Cuộc gọi không trả lời` | `Call` [· `MM:SS`] / `Missed call` / `Canceled call` / `Declined call` / `Unanswered call` | Theo quy tắc `outcome`/`dir` |
| **`MEDIA`** | `media\|image\|<cap?>` | `Icons.image_outlined` | `Ảnh` / `Ảnh: <cap>` | `Photo` / `Photo: <cap>` | `normal` |
| | `media\|video\|<cap?>` | `Icons.videocam_outlined` | `Video` / `Video: <cap>` | `Video` / `Video: <cap>` | `normal` |
| | `media\|audio\|<cap?>` | `Icons.mic_none` | `Tin nhắn thoại` / `Tin nhắn thoại: <cap>` | `Voice message` / `Voice message: <cap>` | `normal` |
| | `media\|file\|<cap/name?>` | `Icons.attach_file` | `Tệp: <cap/name>` *(fallback: `Tệp đính kèm`)* | `File: <cap/name>` *(fallback: `Attachment`)* | `normal` *(chặn UUID/JSON)* |
| **`SYSTEM_GROUP`** | `sys\|created\|` | `Icons.group_outlined` | `Nhóm đã được tạo` | `Group created` | `muted` |
| | `sys\|updated\|<title?>` | `Icons.group_outlined` | `Tên nhóm đổi thành "{title}"` *(fallback: `Thông tin nhóm đã cập nhật`)* | `Group renamed to "{title}"` *(fallback: `Group info updated`)* | `muted` |
| | `sys\|member_added\|<name?>` | `Icons.person_add_alt_1_outlined` | `{name} đã vào nhóm` *(fallback: `Đã thêm thành viên mới`)* | `{name} joined the group` *(fallback: `Member added`)* | `muted` *(chặn UUID)* |
| | `sys\|member_removed\|<name?>` | `Icons.person_remove_outlined` | `{name} đã rời nhóm` *(fallback: `Một thành viên đã rời nhóm`)* | `{name} left the group` *(fallback: `Member left the group`)* | `muted` |
| | `sys\|role_changed\|` | `Icons.admin_panel_settings_outlined` | `Đã cập nhật vai trò thành viên` | `Member role updated` | `muted` |
| | `sys\|other\|` | `Icons.group_outlined` | `Thông báo nhóm` | `Group update` | `muted` |
| **`REVOKED`** | `revoked` | `Icons.block` | `Tin nhắn đã được thu hồi` | `Message unsent` | `muted` + **`italic`**, luôn `w400` |
| **`E2EE`** | `e2ee\|desync` | `Icons.sync_lock` | `L10nKeys.e2eeDesyncPlaceholder` | `Resynchronizing security keys...` | `muted` + **`italic`** |
| | `e2ee\|encrypted` | `Icons.lock_outline` | `Tin nhắn được mã hóa` | `Encrypted message` | **`e2ee`** (icon xanh emerald) + text `normal` |
| **`SYNC_MARKER`** | `marker\|sync_gap` / `epoch_reset` | `Icons.history` / `Icons.sync` | `Đã đồng bộ lịch sử mới nhất` / `Lịch sử đồng bộ đã làm mới` | `Synced to latest history` / `Sync history refreshed` | `muted` + **`italic`** |
| **`TEXT`** *(kể cả `EDITED`)* | Không bắt đầu `\u{001F}` | `null` | Nguyên văn đã collapse | Nguyên văn đã collapse | `normal` (`w600` khi unread) |
| **Phòng trống** | `null` hoặc rỗng | `null` | `Nhóm chat` / `Bắt đầu cuộc trò chuyện` | `Group chat` / `Start a conversation` | `muted` (`w400`) |
| **Unknown `\u{001F}...`** | Token lạ | `null` | `Tin nhắn mới` | `New message` | `muted` (`w400`) |

### 5.2. Màu Sắc Ngữ Nghĩa, WCAG 2.2 AA, Layout 1 Dòng & Tìm Kiếm Thống Nhất
- **Tương phản WCAG 2.2 AA**: `normal` đã đọc (`7.20:1` Light / `8.05:1` Dark), `normal` chưa đọc (`16.82:1` / `14.69:1`, `w600`), `alert` (`colors.error` trên cả unselected/selected: `6.19:1`/`5.14:1` Light, `10.27:1`/`7.27:1` Dark), `e2ee` icon (`5.91:1`/`14.10:1`). Icon bọc `ExcludeSemantics` tránh đọc lặp trên Screen Reader.
- **Layout 1 dòng ellipsis (`390px` / `900px` / `1280px`)**: `Row` gồm `[ExcludeSemantics(Icon(14dp)) + SizedBox(4)]` + `Expanded(Text(maxLines: 1, overflow: TextOverflow.ellipsis, softWrap: false))` + `[_UnreadCountPill]`; còn `232dp` (Mobile `390px`) và `162dp` (Desktop `320dp`) — hiển thị trọn vẹn `"Cuộc gọi video · 02:05"`, `0 CLS`, `0 RenderFlex overflow`.
- **Tìm kiếm & Locale**: Dùng chung `resolveAppLocale(context)` + `matchesConversationFilter(item, query, locale: locale)` ở cả `ConversationListPage` và `ConversationMasterPane` (phòng trống có `searchableText = ''`, không bao giờ lọc trên `item.lastMessagePreview` thô).

---

## 6. Ranh Giới Kiến Trúc & Kế Hoạch Phân Chia File (`<= 400` LOC — Sub-Wave 5.1A)

Mọi số liệu LOC gốc dưới đây đã đối chiếu chính xác với mã nguồn hiện tại (`BLK-W51-03`).

### 6.1. Kế hoạch tệp Rust (`core-sdk/` — Slice độc lập của Dev Rust trong 5.1A)

| Tệp | Trạng thái | LOC thật → Dự kiến 5.1A | Trách nhiệm & Kiểm soát trần `<= 400` |
| :--- | :--- | :---: | :--- |
| `core-sdk/src/storage/preview.rs` | **Tạo mới** | `0 → ~270` | Pure Functional Core (`0%` SQL/IO): `encode_message_preview`, `sanitize_single_line` (control + `U+2028/2029` + Bidi), `heal_orphan_legacy_preview` (suy diễn `completed` khi `dur > 0`), `looks_like_raw_uuid`. |
| `core-sdk/src/storage/preview_backfill.rs` | **Tạo mới** | `0 → ~230` | Imperative Shell SQLite: truy vấn đồng thời Tầng (a)+(b) + phân xử `created_at_ms`/permanent-failed + Tầng (c) marker + `recompute_conversation_preview_in_tx`, `recompute_all_conversation_previews_in_tx`, `heal_legacy_previews_if_needed`. |
| `core-sdk/src/storage/preview_tests.rs` | **Tạo mới (Test)** | `0 → ~340` | Tệp test tách rời (`#[cfg(test)] #[path = "preview_tests.rs"] mod tests;`). |
| `core-sdk/src/storage/writer/maintenance_ops.rs` | **Tạo mới** | `0 → ~90` | **Tách mới chống vượt trần (`BLK-W51-03`)**: gom `exec_wal_checkpoint`, `exec_idle_maintenance` và lệnh `heal_legacy_conversation_previews` / `refresh_conversation_preview` ra khỏi `writer/worker.rs` (`355`d) & `writer/mod.rs` (`363`d). |
| `core-sdk/src/storage/writer/{mod,commands,worker}.rs` | Sửa nhỏ | `363 / 118 / 355 → ~375 / ~135 / ~335` | ỦY quyền sang `maintenance_ops.rs` → cả 3 tệp đều giữ an toàn dưới `380` LOC (còn dư địa cho 5.1B). |
| `core-sdk/src/storage/mod.rs` | Sửa nhỏ | `303 → ~312` | Export `pub mod preview; pub mod preview_backfill;`. |
| `core-sdk/src/sync/watermark_sync/edit_decrypt.rs` | **Tạo mới** | `0 → ~85` | **Tách mới (`BLK-W51-03`, `HRK-W51-02`)**: giải mã `edited.e2ee_ciphertext` cho `apply_offline_edits` và helper thu thập `affected_conv_ids` → giữ `apply.rs` dưới `385` LOC. |
| `core-sdk/src/sync/watermark_sync/{domain,header,repo,apply,delta}.rs` | Sửa | `299 / 180 / 282 / 351 / 368 → ~308 / ~220 / ~295 / ~380 / ~366` | Cờ `"e2ee": true`; `encode_message_preview`; gán thẳng `None` khi phòng trống; ủy quyền `edit_decrypt.rs`; bỏ `if is_none()` ở `delta.rs`. |
| `core-sdk/src/sync/outbox/{enqueue,dispatcher,repo}.rs` | Sửa | `316 / 346 / 192 → ~340 / ~368 / ~225` | `OutboundMediaMeta` ở `enqueue.rs`; `.with_current_user_id` + refresh preview ở `apply_edit_ack`/`apply_revoke_ack`. *(5.1B sẽ tách tiếp `media_upload_worker.rs` khỏi `dispatcher.rs`.)* |
| `core-sdk/src/api/{media,conversations,runtime_bootstrap}.rs` | Sửa nhỏ | `162 / 231 / 333 → ~182 / ~255 / ~346` | Truyền `OutboundMediaMeta`; sửa `update_conversation` (`RC-05`) & `add_conversation_members` `upsert_user_cache` (`HRK-W51-02`); gọi `heal_legacy_conversation_previews` trong `runtime_bootstrap.rs`. |
| `core-sdk/src/backup_transfer/archive.rs` | Sửa nhỏ | `388 → ~396` | Tách `BACKUP_PAYLOAD_FORMAT_VERSION = 2`, kiểm tra `1..=CURRENT_SCHEMA_VERSION`, gọi 2 dòng `recompute_all_conversation_previews_in_tx` (`BLK-W51-04`). |

### 6.2. Kế hoạch tệp Flutter (`client/` — Slice độc lập của Dev Flutter trong 5.1A)

| Tệp | Tầng FSD | LOC thật → Dự kiến 5.1A | Trách nhiệm cốt lõi |
| :--- | :--- | :---: | :--- |
| `client/lib/shared/l10n/l10n_preview_messages.dart` | Tầng 1 (`shared`) | `0 → ~115` | Khóa song ngữ `VI`/`EN` cho toàn bộ biến thể preview. |
| `client/lib/shared/l10n/l10n_keys.dart` | Tầng 1 (`shared`) | `320 → ~365` | Đăng ký key `preview*` & tra cứu `L10nPreviewMessages`. |
| `client/lib/shared/ui/conversation_preview_formatter.dart` | Tầng 1 (`shared`) | `0 → ~240` | `ConversationPreviewView`, `formatConversationPreview`, `matchesConversationFilter`, `resolveAppLocale`. |
| `client/lib/widgets/chat/conversation_master_tiles.dart` | Tầng 4 (`widgets`) | `305 → ~345` | Icon `14dp` + `ExcludeSemantics`, màu WCAG AA, `italic`, `tabularFigures`, `resolveAppLocale`. |
| `client/lib/widgets/chat/conversation_master_pane.dart` | Tầng 4 (`widgets`) | `291 → ~295` | Gọi `matchesConversationFilter(..., locale: resolveAppLocale(context))`. |
| `client/lib/pages/chat/conversation_list_page.dart` | Tầng 5 (`pages`) | `337 → ~340` | Gọi `matchesConversationFilter(..., locale: resolveAppLocale(context))`. |
| `client/test/shared/conversation_preview_formatter_test.dart` & `client/test/widgets/conversation_master_tile_preview_test.dart` | Test | `0 → ~260 / ~200` | Full unit & widget test matrix VI/EN, anti-spoofing, 390px/320dp no-overflow. |

---

## 7. Ma Trận Kiểm Thử, Đồng Bộ Test Cũ & Tiêu Chí Nghiệm Thu (`5.1A`)

### 7.1. Rust Unit & Integration Tests (`core-sdk`)
- **CALL_EVENT & Orphan Inference (`MED-W51-01`)**: Đủ 12+ tổ hợp `audio`/`video`/`unk` × `completed`/`missed`/`canceled`/`rejected` × `in`/`out`/`unk`; test riêng chuỗi JSON cụt 120 ký tự trên MuMuPlayer bị cắt trước `"outcome"` có `duration_secs: 45` → tự hồi phục `\u{001F}p1|call|audio|completed|unk|45`.
- **Anti-Spoofing & Bidi (`MED-W51-02`)**: `TEXT` chứa `{"call_id":"..."}`, `\u{001F}p1|revoked`, `U+2028`, `U+202E` (`fdp.exe`) đều bị strip control/Bidi, không bao giờ bắt đầu bằng `\u{001F}`.
- **3-Tier Precedence (`HRK-W51-01`)**: Phòng có tin `FAILED_NO_PERMISSION` (`seq_id IS NULL`) cũ hơn hoặc mới hơn tin committed `seq_id = 10` → chọn tin committed `seq_id = 10`; phòng có tin `SENDING` mới hơn tin committed → chọn `SENDING`; phòng có tin `FAILED_RETRYABLE` cũ hơn tin committed → chọn tin committed.
- **Recompute `None`, E2EE Offline Edit & User Cache (`HRK-W51-02`)**: Hủy/xóa tin duy nhất trong phòng → `last_message_preview == None`; `apply_offline_edits` với `e2ee_ciphertext` giải mã chính xác và cập nhật preview; `add_conversation_members` nạp `users_cache` để `SYSTEM_GROUP` hiện `display_name`.
- **Live/Outbox Edit & Revoke (`RC-04`), `update_conversation` (`RC-05`), Self-Heal & Backup (`RC-06`, `BLK-W51-04`)**: Kiểm chứng đầy đủ `apply_live_edited_event`, `apply_live_revoked_event`, `apply_edit_ack`, `apply_revoke_ack`, `update_conversation`, cold-start self-heal idempotent, `BACKUP_PAYLOAD_FORMAT_VERSION = 2` và từ chối `schema_version = 99`.
- **Cập nhật hồi quy test cũ (`MED-W51-05`)**: Cập nhật các unit test hiện hữu trong `core-sdk/src/sync/` đang assert chuỗi hardcode VI cũ (`"[Tệp đính kèm]"`, `"[Cuộc gọi]"`, `"Tin nhắn đã bị thu hồi"`) sang assert token `\u{001F}p1|...` tương ứng.

### 7.2. Flutter Unit & Widget Tests + Lệnh kiểm định chuẩn 5.1A
- Kiểm chứng đầy đủ bảng §5.1 (VI & EN), forward-compat `\u{001F}p2|...`, `matchesConversationFilter` (0 match `"call_id"`/`"{"`/UUID/`"\u001Fp1"`), và `ConversationMasterTile` ở `390px` & `320dp` (`0` overflow, `colors.error`, `italic`, `ExcludeSemantics`, đổi locale động).
- Lệnh nghiệm thu bắt buộc cho **Sub-Wave 5.1A**:
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1
  cargo fmt --all -- --check
  cargo clippy -p core-sdk --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
  cargo test -p core-sdk --lib
  cd client
  dart format --line-length=100 --output=none --set-exit-if-changed lib test
  flutter analyze --fatal-infos --fatal-warnings
  flutter test --reporter expanded
  git diff --exit-code lib/src/rust/
  ```
- **MuMuPlayer Upgrade-in-Place E2E**: Cài đè bản 5.1A (0 `pm clear`) → mở app (kể cả tắt mạng) → dòng xem trước dưới `dove02` lập tức hiển thị icon + nhãn cuộc gọi sạch, `0 ms` nháy JSON; gõ `call_id` vào ô tìm kiếm trả `0` kết quả; thu hồi tin cuối chuyển tức thì sang *`Tin nhắn đã được thu hồi`*.
