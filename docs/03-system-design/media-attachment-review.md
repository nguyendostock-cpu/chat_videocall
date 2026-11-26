# RFC Đánh Giá & Thiết Kế Kiến Trúc Đính Kèm Tệp & Ảnh 5 OS (`media-attachment-review.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Đợt công việc (Wave)**: **Sub-Wave 5.1B** (`M1` hợp nhất cùng Request C `S-Phase 1`, triển khai **SAU** khi merge Sub-Wave 5.1A) → `M2` → `M3`
- **Vai trò chủ trì**: `agile-tech-lead` (tổng hợp & kiểm chứng mã nguồn độc lập cùng `agile-researcher` `#217`, `agile-ui-ux` `#215`, và đã vá triệt để Vòng 1 `critic-preview` `#223`: `BLK-W51-01..04`, `HRK-W51-03/04`, `MED-W51-03/05`, `LOW-W51-03`)
- **Trạng thái**: Revised (Post-Critique Round 1) — Sẵn sàng Gate 2 Re-Review (`critic-preview`)
- **Cập nhật lần cuối**: 2026-11-26
- **Tài liệu liên quan**:
  - [message-preview-architecture.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/message-preview-architecture.md) *(Request A — Sub-Wave 5.1A, đồng bộ `\u{001F}p1|media|...`)*
  - [client-storage-management-review.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/client-storage-management-review.md) *(Request C — Sub-Wave 5.1B, dùng chung `migrations_v3.rs` & 1 lần regen FRB v2)*
  - [wave-5-1-design-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/wave-5-1-design-critique.md)
  - [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md)

---

## 1. Tóm Tắt Điều Hành & Bảng Điểm Hiện Trạng (Executive Summary & Scorecard)

### 1.1. Kết luận tổng quan & Trình tự phân đợt (`BLK-W51-04`)
Lõi truyền tải media hiện tại có nền tảng bảo mật và tiết kiệm RAM rất vững (Image Bomb Guard 2 chiều, disk-streaming `<= 64 KiB`, atomic `100 MiB/ngày` quota, Magic Bytes chống XSS/Exec, LocalFs `Range` streaming). Tuy nhiên, luồng đính kèm thực tế đang bị chặn bởi **5 lỗi P0 (`ATT-01..ATT-05`)**, **4 lỗ hổng P1 (`ATT-06..ATT-09`)** và **4 khoảng trống P2 (`ATT-10..ATT-13`)**.

**Kỷ luật phân đợt thực thi**:
- **`Sub-Wave 5.1A`** (Request A, SQLite `v2`, `0` FRB diff) hoàn tất và merge vào `main` trước.
- **`Sub-Wave 5.1B`** hợp nhất **Request B (`M1`) + Request C (`S-Phase 1`)** với **duy nhất 1 migration SQLite `v3` (`migrations_v3.rs`)** và **duy nhất 1 lần chạy `flutter_rust_bridge_codegen`** cho cả 5 OS.

### 1.2. Điểm mạnh hiện có đạt chuẩn Production (Giữ nguyên & Phát huy)

| Năng lực | Bằng chứng mã nguồn | Đánh giá |
| :--- | :--- | :--- |
| **Image Bomb Guard 2 chiều** | `core-sdk/src/media/image_guard.rs:122-159,261-290`, [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L168-L211) | Kiểm tra kích thước header trước khi giải mã (`<= 8192×8192` main, `<= 1024×1024` & `<= 512 KiB` thumbnail, `<= 25 MiB` msg, `<= 5 MiB` avatar); xóa ngay `.part` nếu vượt trần. |
| **Disk-Streaming `<= 64 KiB` (0 OOM)** | [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L254-L277), [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L229-L246), [stream_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/stream_handlers.rs#L192-L247) | Không nạp 25 MiB vào RAM; LocalFs hỗ trợ `Range` (`206`/`416`), `nosniff`, `Content-Disposition` an toàn và kiểm tra SSD `<= 50%`. |
| **Atomic Daily Quota & Magic Bytes** | `presign_handlers.rs:55-70,246-270`, [complete_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/complete_handlers.rs#L153-L229), [download_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/download_handlers.rs#L68-L99) | Giữ chỗ nguyên tử `100 MiB/ngày`; đọc 8 KiB đầu chặn `ELF/MZ/Mach-O/WASM/#!/HTML/<svg>/<script>`; kiểm tra membership/owner/`READY`/TTL `410`. |
| **Hydration `MediaMetadata` & Path-Only FFI** | `ws_dispatch/media_mapper.rs:51-97`, `watermark/repo/mod.rs:51-56`, [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L21-L25) | Hydrate đủ metadata trên Live WS & Offline Sync; chỉ truyền đường dẫn tệp qua FRB v2. |

### 1.3. Ma trận lỗ hổng & khoảng trống (`ATT-01`..`ATT-13`)

| Mã | Mức độ | Vị trí mã nguồn chính xác | Hiện tượng & Tác động thực tế |
| :--- | :--- | :--- | :--- |
| **ATT-01** | **P0 (Blocker UX)** | [chat_room_dialogs.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/chat_room_dialogs.dart#L12-L64), `edit_profile_dialog.dart:46-51`, `group_details_dialogs.dart:50-55`, `client/macos/Runner/DebugProfile.entitlements:1-18` | Bắt nhập tay đường dẫn tệp; `0/5` OS có native picker; Android `content://` cần stream-copy vào staging; macOS `DebugProfile.entitlements` thiếu quyền `com.apple.security.files.user-selected.read-write` (`BLK-W51-02`). |
| **ATT-02** | **P0 (Blocker Mạng)** | [start-emulator-backend.ps1](file:///D:/Project/Idea/chat_videocall/scripts/packaging/start-emulator-backend.ps1#L75-L77), `config_env.rs:66-67,175-192`, [s3.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/storage/s3.rs#L49-L83) | Gán cứng `S3_ENDPOINT=127.0.0.1:9000` & `PUBLIC_BASE_URL=127.0.0.1:8080` → Emulator/LAN lỗi `Connection refused`; `S3PresignedStorage` chỉ có 1 `Bucket`, chưa tách `public_bucket`. |
| **ATT-03** | **P0 (Blocker Receiver)** | [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L117-L137), [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L69-L84), [migrations.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/migrations.rs#L185-L196), [factory.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/factory.rs#L189) | Người nhận tải tệp lần đầu chưa có dòng `media_cache` → `conv_id = ""` vi phạm `FOREIGN KEY (conversation_id) REFERENCES conversations(id)` (`PRAGMA foreign_keys = ON`); avatar (`usage_scope = 'AVATAR'`) không có `conversation_id` cũng gãy `NOT NULL`/FK. |
| **ATT-04** | **P0 (Blocker LocalFs)** | [stream_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/stream_handlers.rs#L35-L82), [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L272-L278), [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L257-L265) | `upload_stream` / `download_stream` đòi `AuthPrincipal` (JWT Bearer) nhưng `stream_client` không gửi `Authorization` cho URL gateway `LocalFs` → `401 Unauthorized`. |
| **ATT-05** | **P0 (Security E2EE)** | [enqueue.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/enqueue.rs#L84-L94), [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L34-L44), [complete_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/complete_handlers.rs#L153-L218) | Phòng E2EE mới mã hóa `caption`; tệp nhị phân & thumbnail gửi plaintext; xung đột với server `infer::get` Magic Bytes nếu mã hóa mà không cập nhật cờ `is_encrypted`. |
| **ATT-06** | **P1 (Data Loss)** | [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L51-L164), [cache.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/cache.rs#L87-L108) | `upload.rs` ghi thẳng đường dẫn gốc ngoài sandbox vào `media_cache.local_path` → `evict_lru_cache` / `low_disk` có thể xóa mất tệp gốc của user. |
| **ATT-07** | **P1 (Perf & Cache)** | [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L134-L137), [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L26-L84), [conversations_sql.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/conversations_sql.rs#L84-L93) | `download_media_file` gán cứng `is_thumbnail = false`; thiếu cache-hit short-circuit; `SQL_UPSERT_MEDIA_CACHE` thiếu `COALESCE` gây ghi đè `NULL` giữa `local_path` & `thumbnail_path`. |
| **ATT-08** | **P1 (UX & Offline)** | [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L34-L59), [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L254-L298), `chat_room_controller.dart:267-278`, `chat_room_page.dart:317-342` | `send_media_file` upload đồng bộ chặn UI; `stream_put_file` chỉ emit `0%`/`100%`; `state.mediaProgress` & `downloadedMediaPaths` chưa nối xuống Bubble UI. |
| **ATT-09** | **P1 (Privacy EXIF)** | [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L110-L118), `image_guard.rs:36-62,193-201` | Chưa xóa EXIF (GPS/thiết bị); chưa nướng Orientation; chưa có `ImageGuardScope::Avatar` (`5 MiB`); chưa có chế độ ảnh chuẩn vs ảnh gốc `HD`. |
| **ATT-10** | **P2 (Format)** | `Cargo.toml:119`, [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L149-L161), `server/gateway/src/modules/media/domain.rs:295` | Client đẩy `.gif` thành `"FILE"` (thiếu đọc kích thước header GIF); chưa transcode `HEIC`/`HEIF` trên iOS/Android. |
| **ATT-11** | **P2 (Integrity)** | [s3.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/storage/s3.rs#L114-L126), [upload.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/upload.rs#L89-L100), [download_handlers.rs](file:///D:/Project/Idea/chat_videocall/server/gateway/src/modules/media/handlers/download_handlers.rs#L57-L64), [download.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/media/transfer/download.rs#L213-L255) | `s3.rs` gán cứng `UNSIGNED-PAYLOAD`; thiếu `thumbnail_sha256_hex`; `DownloadUrlResponse` thiếu `sha256_hex` & `download.rs` chưa verify SHA-256. |
| **ATT-12** | **P2 (State Drift)** | [media.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L95), [enqueue.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/enqueue.rs#L95-L105), [enqueue.rs](file:///D:/Project/Idea/chat_videocall/core-sdk/src/sync/outbox/enqueue.rs#L310) | `build_media_message_dto` gán cứng `timeline_epoch: 1`; `enqueue_media_message` lưu `metadata_json = "{}"`. |
| **ATT-13** | **P2 (Viewer & Card)** | [chat_room_dialogs.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/chat_room_dialogs.dart#L231-L265), [message_media_attachment_card.dart](file:///D:/Project/Idea/chat_videocall/client/lib/widgets/chat/message_media_attachment_card.dart#L58-L128), `group_inspector_sections.dart:284-341` | `showMediaViewerDialog` chỉ in đường dẫn cache; Bubble chưa render inline thumbnail 0 CLS; `GroupInspectorMediaSection` thiếu `onTap` & icon MIME. |

---

## 2. Các Quyết Định Kiến Trúc Cốt Lõi (Deep Architectural Decisions — ADRs)

### 2.1. ADR-D1 — Chiến lược Native Picker 5 OS (`Option P1` vs `Option P2`)

| Tiêu chí | **Option P1 (Khuyến nghị): Zero-Plugin Native `MethodChannel` 5 OS** | Option P2: `file_picker` + `image_picker` |
| :--- | :--- | :--- |
| **Android (`targetSdk = 35`)** | `ACTION_PICK_IMAGES` (0 quyền storage) + `ACTION_OPEN_DOCUMENT` → Kotlin stream-copy `<= 64 KiB` vào `cacheDir/media_staging/`, **chặn cứng `25 MiB` / `5 MiB` ngay lúc copy** + transcode `HEIC→JPEG` qua `ImageDecoder`. | `file_picker` copy trọn vẹn file `content://` vào cache trước khi trả về Dart → video 2 GB gây cạn đĩa/ANR. |
| **iOS (`>= 15.0`)** | `PHPickerViewController` + `UIDocumentPickerViewController` + transcode `HEIC→JPEG` (`CGImageDestination`) vào `NSTemporaryDirectory()/media_staging/`. | Cần thêm plugin CocoaPods + vẫn phải viết native cho Save/QuickLook. |
| **Linux (Wayland / AppImage)** | `GtkFileChooserNative` (đã link sẵn `gtk+-3.0` + `gio-2.0` trong `client/linux/CMakeLists.txt:37-38`) → tự qua **XDG Desktop Portal**, **0 cần `zenity`/`kdialog`**. | **Rủi ro cao**: gọi subprocess `zenity`/`kdialog` lỗi trên Ubuntu minimal/WSLg/AppImage. |
| **Windows & macOS** | Win32 `IFileOpenDialog`/`IFileSaveDialog` + `WM_DROPFILES` + Clipboard `CF_DIB`/`CF_HDROP`. macOS `NSOpenPanel`/`NSSavePanel` + `NSPasteboard` (bổ sung `com.apple.security.files.user-selected.read-write` vào cả **`DebugProfile.entitlements`** lẫn `Release.entitlements` — **`BLK-W51-02`**!). | Thiếu Drag-and-Drop, Clipboard Paste & Save As chuẩn OS. |
| **Kích thước gói** | `+0.05–0.15 MiB` (an toàn trần Mobile `<= 35 MiB`, Desktop `<= 45 MiB`, AppImage `<= 75 MiB`), `0` phụ thuộc ngoài. | `+0.8–2.5 MiB`, tăng rủi ro xung đột `compileSdk 37`. |

- **Kênh Native chuẩn hóa** tại `client/lib/shared/platform/media_picker_bridge.dart` (FSD Tầng 1):
  - `chat.videocall/media_picker`: `pickVisualMedia`, `pickDocument`, `capturePhoto`, `readClipboardImage`, `cleanupStagingFile(path)`.
  - `chat.videocall/media_actions`: `openWithSystemApp`, `saveAsFile`, `shareFile`.
- **Chính sách vệ sinh `media_staging/` (`MED-W51-03`)**: Xóa file staging ngay lập tức khi người dùng bấm `×` trên `ComposerAttachmentTray`, ngay sau khi `core-sdk` copy xong sang `media_cache/`, và quét dọn các file `media_staging/` cũ hơn `1 giờ` trong `clean_orphans_and_temp` (Request C).

---

### 2.2. ADR-D2 — Reachability (`S3_PUBLIC_ENDPOINT` & LAN Host) & Guard 3 Điều Kiện Cho Bearer JWT (`ATT-02`, `ATT-04`, `HRK-W51-03`)

1. **Tách `public_bucket: Option<Bucket>` trong `S3PresignedStorage` (`ATT-02`)**:
   - `rusty-s3` ký header `Host` theo `Bucket::base_url()`. **Tuyệt đối cấm** replace chuỗi host sau khi ký (`403 SignatureDoesNotMatch`).
   - Bổ sung `S3_PUBLIC_ENDPOINT` vào `S3StorageConfig` và `config_env.rs`. Trong [s3.rs](file:///D:/Project/Idea/chat_videocall/server/common/src/storage/s3.rs#L49-L147): giữ `internal_bucket` (`S3_ENDPOINT`) cho `head_object`/`read_range`/`delete_objects`, và dùng `self.public_bucket.as_ref().unwrap_or(&self.internal_bucket)` cho `presign_put`/`presign_get`.
   - **Ưu tiên IP LAN trong [start-emulator-backend.ps1](file:///D:/Project/Idea/chat_videocall/scripts/packaging/start-emulator-backend.ps1#L75-L102) (`HRK-W51-03`)**: Vì địa chỉ `10.0.2.2` chỉ tồn tại trong NAT máy ảo Android (Windows Desktop không route được tới `10.0.2.2`!), mặc định chọn **`$DefaultPublicHost = if ($LanIps.Count -gt 0) { $LanIps[0] } else { '10.0.2.2' }`** (vẫn cho phép truyền `-PublicHost`), thiết lập `PUBLIC_BASE_URL="http://${PublicHost}:${Port}"` và `S3_PUBLIC_ENDPOINT="http://${PublicHost}:${MinioPort}"` (giữ `S3_ENDPOINT="http://127.0.0.1:${MinioPort}"`), bảo đảm E2E chéo MuMuPlayer ↔ Windows Desktop ↔ điện thoại thật thông suốt 100%.
2. **Khóa 3 điều kiện khi gắn Bearer JWT cho `LocalFsStorage` (`ATT-04`, `HRK-W51-03`)**:
   - Thêm phương thức công khai nội bộ `HttpClient::is_gateway_media_stream_url(&self, target: &Url) -> bool` (đặt helper ở `core-sdk/src/media/transfer/origin_auth.rs`). Chỉ gắn `Authorization: Bearer <token>` khi **CẢ 3 điều kiện** đều đúng:
     1. Khớp tuyệt đối `(scheme, host, port_or_known_default)` với `self.base_url`;
     2. `target.path().starts_with("/api/v1/media/")`;
     3. Query string **KHÔNG** chứa tham số ký AWS SigV4 (`X-Amz-Signature` hoặc `X-Amz-Credential`, so sánh không phân biệt hoa-thường).
   - Loại trừ hoàn toàn cả rò rỉ JWT sang S3/R2 lẫn lỗi `400 InvalidArgument (Only one auth mechanism allowed)` khi S3/MinIO đứng sau cùng domain reverse-proxy với Gateway.

---

### 2.3. ADR-D3 — Offline-First Media Outbox (`SEND_MEDIA`), Thumbnail API, Cache Hit & Vá Lỗi Lõi (`BLK-W51-01`, `ATT-03/07/08/12`)

```mermaid
flowchart LR
    U["User chon / dan / tha tep\n(Native Picker P1)"] --> ST["Staging Tray (UI)\nValidate <= 25 MiB + Caption + Toggle Anh goc"]
    ST -->|"Bam Gui (0 ms)"| CP["core-sdk: Copy vao media_cache/\nImage Bomb Guard -> EXIF Strip -> Thumbnail"]
    CP --> DB[("SQLite v3: messages (SENDING, metadata_json day du)\n+ outbox_queue (payload_type='SEND_MEDIA', local_file_path)\n+ conversations.last_message_preview (\u001Fp1|media|...)")]
    DB -->|"media_upload_worker.rs"| UP["presign -> PUT 64 KiB (emit % + CancelToken) -> /complete"]
    UP -->|"Cap nhat media_id -> WS SendMessageRequest"| ACK["SendMessageAck -> SENT"]
    RCV["Nguoi nhan (MessageDeliver)"] --> TH["Tai Thumbnail (cache hit -> GET /download-url -> thumb)"]
    TH -->|"Cham mo"| FL["Tai Full File (cache hit -> verify SHA-256 -> Image Bomb Guard -> Lightbox/OS Open)"]
```

1. **Vá `ATT-03` & `BLK-W51-01` (Nullable `media_cache.conversation_id` trong `migrations_v3.rs`)**:
   - Trong [media.rs:117-130](file:///D:/Project/Idea/chat_videocall/core-sdk/src/api/media.rs#L117-L130): tra `conversation_id` theo thứ tự: (a) `media_cache` → (b) `SELECT conversation_id FROM messages WHERE media_id = ?1 LIMIT 1` → (c) `None` (hợp lệ cho `AVATAR` hoặc tải trước khi sync xong).
   - `migrations_v3.rs` (dùng chung với Request C trong **Sub-Wave 5.1B**) chạy **12-step table rebuild** tạo lại `media_cache` (`WITHOUT ROWID`) với `conversation_id TEXT` **nullable** (`FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE CASCADE`) + 7 cột mới + tạo lại `idx_media_cache_lru`.
2. **Tái sử dụng `PAYLOAD_TYPE_SEND_MEDIA = "SEND_MEDIA"` (`BLK-W51-01`)**:
   - **Tuyệt đối không** thêm `payload_type = 'UPLOAD_AND_SEND_MEDIA'` (vi phạm cứng `CHECK` constraint ở [migrations.rs:167](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/migrations.rs#L167)).
   - Tận dụng chính hằng số sẵn có `PAYLOAD_TYPE_SEND_MEDIA` (`"SEND_MEDIA"`) và cột `outbox_queue.local_file_path`: khi `media_upload_worker.rs` giải mã `SendMessageRequest` thấy `req.media_id.is_empty() && item.local_file_path.is_some()`, worker thực hiện bước `presign → PUT → /complete` (tái dùng idempotency key từ `client_msg_id`), ghi lại `media_id` thật vào `messages` + `payload_blob`, rồi gửi `SendMessageRequest` qua WS.
3. **Cache-Hit Short-Circuit, SQL `COALESCE`, Thumbnail API & Cancel (`ATT-07`, `ATT-08`, `ATT-12`)**:
   - Sửa `SQL_UPSERT_MEDIA_CACHE` ([conversations_sql.rs:84-93](file:///D:/Project/Idea/chat_videocall/core-sdk/src/storage/writer/conversations_sql.rs#L84-L93)) dùng `COALESCE` cho `local_path`, `thumbnail_path`, `width`, `height`, `expires_at_ms`, `sha256_hex`.
   - Đầu `download_media_file`: kiểm tra `media_cache` + tồn tại đĩa trong `canonical_cache_dir` → trả ngay (`0` gọi mạng).
   - Bổ sung progress throttle (`>= 128 KiB` hoặc `>= 100 ms`) + `CancellationToken` trong `media/transfer/stream_io.rs`; ghi đúng `timeline_epoch` thật từ `sync_state` và `metadata_json` đầy đủ ngay lúc tạo optimistic message (`ATT-12`).
4. **Hợp đồng FRB v2 (Gom 1 lần regen duy nhất ở Sub-Wave 5.1B)**:
   - Bổ sung vào `core-sdk/src/api/media.rs`: `send_media_file_with_options(conv_id, local_file_path, caption, preserve_original_quality)` *(giữ `send_media_file` wrapper tương thích)*, `download_media_thumbnail(media_id)`, `cancel_media_transfer(transfer_id)`. Chạy `flutter_rust_bridge_codegen generate` 1 lần duy nhất cùng API Request C và xác minh `cargo check` 5 OS.

---

### 2.4. ADR-D4 — Bảo Mật, Quyền Riêng Tư & E2EE Media (`BLK-W51-02`, `HRK-W51-04`, `ATT-05/09/10/11`)

1. **Thứ tự chuẩn hóa ảnh, `ImageGuardScope::Avatar` & Bảo toàn `Orientation` ở `HD` (`HRK-W51-04`, `ATT-09`, `ATT-10`)**:
   - Bổ sung biến thể **`ImageGuardScope::Avatar`** (`<= 5 MiB`, `<= 8192×8192`) vào `core-sdk/src/media/image_guard.rs` và luôn chạy Image Bomb Guard **TRƯỚC** mọi giải mã ảnh.
   - **Chế độ mặc định (`Gửi ảnh chuẩn`)**: Đọc EXIF Orientation → nướng xoay ảnh → thu nhỏ cạnh dài `<= 2048px` → mã hóa lại JPEG `q=82` (hoặc PNG/WebP nếu có alpha) **loại sạch toàn bộ EXIF/GPS**.
   - **Chế độ `Gửi ảnh gốc (HD)` (`HRK-W51-04`)**: Bộ lọc segment container xóa sạch GPS, MakerNote, serial, thông tin camera nhưng **bắt buộc bảo toàn (hoặc ghi lại tối giản) duy nhất thẻ TIFF `0x0112` (`Orientation`)** để ảnh chụp dọc không bị xoay ngang `90°` trên máy người nhận!
   - **Hỗ trợ `.gif` với `0` crate mới (`BLK-W51-02`)**: Không bật feature `"gif"` trên `Cargo.toml` (tránh tải crate mới `gif`/`weezl` vào `Cargo.lock`); thêm parser header 10-byte thuần Rust `GIF87a`/`GIF89a` (`width = u16::from_le_bytes(hdr[6..8])`, `height = u16::from_le_bytes(hdr[8..10])`) ngay trong `image_guard.rs` (`media_kind = "IMAGE"`, `has_thumbnail = false` vì server chỉ cho thumbnail `jpeg/png/webp` và Flutter tự render `.gif` động).
2. **Toàn vẹn SHA-256 đầu-cuối (`ATT-11`)**:
   - [s3.rs:114-126](file:///D:/Project/Idea/chat_videocall/server/common/src/storage/s3.rs#L114-L126): ký trực tiếp `x-amz-content-sha256: <req.sha256_hex>` khi hợp lệ (64 hex); xác minh tương tự trên `LocalFs` `upload_stream`.
   - Client gửi kèm `thumbnail_sha256_hex` (`types.rs:108`); `DownloadUrlResponse` trả `sha256_hex` & `thumbnail_sha256_hex`; `download.rs` tính SHA-256 trên luồng `64 KiB` và xóa ngay `.part` nếu sai.
3. **E2EE Streaming Media (`M3` — `BLK-W51-02`, `HRK-W51-04`, `ATT-05`)**:
   - Dùng **100% thư viện mật mã đã có trong `Cargo.toml`/`Cargo.lock`**: **`ring::aead::CHACHA20_POLY1305`** (`UnboundKey`/`LessSafeKey`, đồng nhất `core-sdk/src/e2ee/aead.rs:6-9` và `backup_transfer/local_backup.rs:8-9`) + **`ring::rand::SystemRandom`** (`0` crate mới!).
   - **Xử lý biên độ Overhead AEAD (`HRK-W51-04`)**: Mỗi khối `64 KiB` thêm `16 B` authentication tag + header khung (tối đa `~7 KiB` cho tệp `25 MiB`, `~256 B` cho thumbnail `512 KiB`). Trên Server, khi `is_encrypted == true`, nới trần xác minh bằng `MAX_ATTACHMENT_BYTES + AEAD_MAX_OVERHEAD_BYTES` (`AEAD_MAX_OVERHEAD_BYTES = 16 * 1024`) và `MAX_THUMBNAIL_BYTES + 1024`, giữ nguyên trần `25 MiB` / `512 KiB` cho tệp plaintext đầu vào phía client → không bao giờ bị lỗi `413 PayloadTooLarge` với tệp sát trần.
   - **Lưu khóa media E2EE cục bộ ở cả Người Gửi & Người Nhận (`HRK-W51-04`)**: Lưu `{ file_key_b64, thumb_key_b64, ciphertext_sha256, plaintext_sha256 }` vào `messages.metadata_json` cục bộ (được bảo vệ bởi `chat_chacha20_vfs`) ngay lúc gửi và lúc nhận giải mã `e2ee_ciphertext` → người gửi vẫn giải mã được tệp `< 14 ngày` tải lại từ server sau khi dọn cache ở Request C!
   - **Kiểm soát phía Server & Client Nhận**: Server thêm cột `media_objects.is_encrypted BOOLEAN DEFAULT FALSE`; khi `true` bỏ qua `infer::get` nhưng giữ nguyên giới hạn dung lượng, atomic quota `100 MiB/ngày`, `content_length == declared_size_bytes`, ép `application/octet-stream` + `Content-Disposition: attachment; filename="encrypted.bin"` + `nosniff`. Client nhận kiểm tra `ciphertext_sha256` → giải mã streaming `64 KiB` → verify `plaintext_sha256` → chạy Image Bomb Guard + `infer::get` Magic Bytes + chặn SVG/HTML/exec cục bộ trước khi hiển thị.
   - *Pha E2EE-1 (`M1`)*: Hiện nhãn minh bạch trên Staging Tray khi phòng bật E2EE rằng mã hóa nhị phân tệp sẽ kích hoạt ở `M3`. *Pha E2EE-2 (`M3`)*: Kích hoạt toàn phần luồng trên.

---

## 3. Hợp Đồng Trải Nghiệm Người Dùng Thống Nhất 5 OS (UX Contract)

Tích hợp nguyên vẹn `#215` từ `@ui-ux-preview` (WCAG 2.2 AA, `0` CLS, `0` `BackdropFilter`, `0` gói mới):
1. **Mở & Chọn tệp + Giới hạn Kéo-Thả Desktop (`LOW-W51-03`)**:
   - Mobile `< 720px`: `showModalBottomSheet` (`Ảnh & Video`, `Tệp tài liệu`, `Chụp ảnh`; chú thích `"Tối đa 25 MB/tệp · Hạn mức 100 MB/ngày"`).
   - Desktop `>= 720px`: Popover `showAdaptiveActionMenu` + **Drag-and-Drop Overlay** (tonal `primaryContainer` alpha `0.88`, `0` blur, thả vào Staging Tray) + **Clipboard Paste (`Ctrl/Cmd+V`)**. **Quy định kéo-thả nhiều tệp (`LOW-W51-03`)**: ở `M1` chỉ nhận **1 tệp đầu tiên** (kèm SnackBar thông báo rõ nếu người dùng thả nhiều tệp); ở `M2` hỗ trợ tối đa **`<= 5` tệp/lần** kèm tổng dung lượng hiển thị rõ để tránh tràn hạn mức `100 MiB/ngày` ngoài ý muốn.
   - **Avatar Picker (`EditProfileDialog` & `UpdateGroupDialog`)**: Thay `TextField` đường dẫn bằng `AppAvatar(radius: 36)` + `"Chọn ảnh..."` (`<= 5 MiB`, JPEG/PNG/WebP) + `"Gỡ ảnh"`.
2. **Composer Staging Tray (`composer_attachment_tray.dart`)**: Thumbnail `48×48dp` (`cacheWidth: 144`) / badge MIME, tên tệp sạch, dung lượng + kích thước `tabularFigures`, cảnh báo inline `> 25 MiB` / định dạng cấm, `Switch.adaptive` `"Gửi ảnh gốc (không nén)"` (mặc định Tắt), nút `×` (dọn ngay file staging), nối trực tiếp ô nhập `caption` vào `sendMediaFile(...)`, bật nút Gửi cả khi caption rỗng.
3. **5 Trạng thái UI trong Timeline Bubble (0 CLS)**:
   - **Image Bubble (`media_image_bubble.dart`)**: `AspectRatio((w/h).clamp(0.6, 2.0))`, `cacheWidth` theo `devicePixelRatio`; đủ 5 trạng thái (*Placeholder / Uploading-Downloading scrim `19.32:1` + vòng `%` + nút Hủy `×` / Populated + caption / Failed Retryable / Expired `L10nKeys.errorMediaExpired`*).
   - **File / Video / Audio Card & `GroupInspectorMediaSection`**: 5 icon MIME, nối `state.mediaProgress` & `state.downloadedMediaPaths` từ `ChatRoomPage`, nối `onTap` ở `GroupInspectorMediaSection`.
4. **Image Lightbox (`media_lightbox_page.dart`) & Tương thích test**: Thay `showMediaViewerDialog`, dùng `semantic.callStageSurface` + `InteractiveViewer(1.0..4.0)` + Lưu/Chia sẻ/Mở app ngoài (**0 in đường dẫn hệ thống**); giữ nguyên contract `mediaFilePathPickerProvider` & `L10nKeys.errorMediaExpired` (`chat_conversation_and_room_test.dart:344,358-369`).
5. **Đồng bộ Request A**: `sendMediaFile(caption: ...)` tạo `\u{001F}p1|media|<kind>|<caption_or_clean_file>` ở `0 ms`; hủy upload gọi recompute preview (gán `None` nếu phòng trống theo `HRK-W51-02`).

---

## 4. Lộ Trình Triển Khai Phân Pha (`M1` / `M2` / `M3`)

| Pha | Đợt triển khai | Phạm vi & Lỗ hổng đóng |
| :--- | :--- | :--- |
| **M1 — Unblock End-to-End 5 OS** | **Sub-Wave 5.1B** *(gộp cùng Request C `S-Phase 1`, SQLite `v3`, 1 lần regen FRB)* | Native Picker P1 (`pickVisualMedia`, `pickDocument`, Android streaming copy `<= 64 KiB` chặn `25/5 MiB` + HEIC→JPEG, macOS `DebugProfile.entitlements`); `S3_PUBLIC_ENDPOINT` (`public_bucket`) + `$LanIps[0]` trong `start-emulator-backend.ps1`; vá `ATT-03` (`migrations_v3.rs` nullable `conversation_id`), `ATT-04` (3-condition Bearer JWT guard), `ATT-06` (copy vào `cache_dir`), `ATT-07` (`COALESCE` + cache hit + `download_media_thumbnail`), `ATT-12`; Staging Tray + Caption + Image Bubble 0-CLS + Lightbox + nối `mediaProgress`. (`ATT-01..04, 06, 07, 12, 13`) |
| **M2 — Offline Queue, Privacy EXIF & Integrity** | Wave 5.2 | Offline `'SEND_MEDIA'` outbox (`media_upload_worker.rs`) + chunk progress + `cancel_media_transfer`; `ImageGuardScope::Avatar` + EXIF strip/bake + bảo toàn `Orientation` ở `HD`; 10-byte GIF header parser (`0` crate mới); `x-amz-content-sha256` thật + `thumbnail_sha256_hex` + verify SHA-256 download; Desktop DnD (`<= 5` files) + Clipboard Paste + Avatar Picker + `GroupInspectorMediaSection`. (`ATT-08..11`) |
| **M3 — E2EE Streaming Media** | Wave 5.3 | Streaming `ring::aead::CHACHA20_POLY1305` (`64 KiB` chunk) + `AEAD_MAX_OVERHEAD_BYTES` + lưu khóa cục bộ ở cả sender & receiver + cờ server `is_encrypted: true` + local Magic Bytes/Image Bomb Guard sau giải mã. (`ATT-05`) |

---

## 5. Bản Thiết Kế Phân Chia File (`<= 400` LOC, VSA/FSD) & Ma Trận Kiểm Thử

Mọi tệp sát trần trong `BLK-W51-03` đã được tách module con tường minh với baseline LOC thực tế chính xác:

| Tầng / Slice | Tệp tạo mới / sửa đổi (Baseline LOC thật → Dự kiến) | Ghi chú tách module giữ `<= 400` LOC |
| :--- | :--- | :--- |
| **Server VSA (`server/`)** | `server/gateway/src/modules/media/handlers/stream_io.rs` *(mới, `~170`)*; sửa `stream_handlers.rs` (`370 → ~250`), `s3.rs` (`226 → ~265`), `config_env.rs`, `complete_handlers.rs` (`260 → ~295`), `download_handlers.rs` (`169 → ~195`), `scripts/packaging/start-emulator-backend.ps1` | Tách `stream_io.rs` giữ `stream_handlers.rs` xa trần 400 khi thêm SHA-256 & `is_encrypted`. |
| **`core-sdk` Rust (`core-sdk/src/`)** | `media/transfer/origin_auth.rs` *(mới, `~90`)*, `media/transfer/stream_io.rs` *(mới, `~190`)*, `media/exif_sanitize.rs` *(mới M2, `~220`)*, `media/e2ee_stream.rs` *(mới M3, `~250`)*, `sync/outbox/media_upload_worker.rs` *(mới M2, `~180`)*; sửa `upload.rs` (`362 → ~295`), `download.rs` (`368 → ~310`), `dispatcher.rs` (`346 → ~360`), `image_guard.rs` (thêm `Avatar` + GIF 10-byte), `api/media.rs` (`162 → ~250`), `conversations_sql.rs` | Tách `origin_auth.rs`, `stream_io.rs`, `media_upload_worker.rs` ngăn tuyệt đối vượt `400` LOC trên `upload.rs`, `download.rs`, `dispatcher.rs`; `0` `unsafe`; `0` crate mới. |
| **Native 5 OS** | `MediaPickerChannel.kt` (`~180`), `MediaPickerPlugin.swift` iOS (`~170`), `media_picker_channel.cpp` Win32 (`~180`), `MediaPickerPlugin.swift` macOS (`~160`), `media_picker_channel.cc` GTK3/Portal (`~160`), **`client/macos/Runner/DebugProfile.entitlements`** *(bổ sung quyền `user-selected.read-write`)* | `<= 200` LOC/OS; Android copy `<= 64 KiB` chặn cứng `25/5 MiB`. |
| **Flutter FSD (`client/lib/`)** | `shared/platform/media_picker_bridge.dart` *(FSD 1, `~150`)*, `shared/l10n/l10n_media_messages.dart` *(FSD 1, `~120`)*, `widgets/chat/composer_attachment_tray.dart` *(FSD 4, `~220`)*, `widgets/chat/media_image_bubble.dart` *(FSD 4, `~210`)*, `widgets/chat/media_lightbox_page.dart` *(FSD 4, `~240`)*, **`widgets/chat/group_inspector_media_section.dart`** *(mới FSD 4, `~130`)*, **`widgets/chat/chat_room_attachment_coordinator.dart`** *(mới FSD 4, `~150`)*; sửa `group_inspector_sections.dart` (`366 → ~285`), `chat_room_page.dart` (`353 → ~365`), `message_media_attachment_card.dart` (`146 → ~240`), `chat_room_dialogs.dart` (`265 → ~240`), `edit_profile_dialog.dart`, `group_details_dialogs.dart` | Tách `group_inspector_media_section.dart` và `chat_room_attachment_coordinator.dart` giữ cả `group_inspector_sections.dart` và `chat_room_page.dart` an toàn dưới `370` LOC. |

### 5.2. Ma trận kiểm thử bắt buộc (Verification Matrix)
- **Server**: (1) `S3PresignedStorage` ký `presign_put`/`presign_get` theo `S3_PUBLIC_ENDPOINT` (`Host` khớp) còn `head_object`/`read_range` gọi `S3_ENDPOINT`; (2) `x-amz-content-sha256` khớp digest thật; (3) `is_encrypted: true` (`M3`) chấp nhận biên `MAX_ATTACHMENT_BYTES + AEAD_MAX_OVERHEAD_BYTES`, giữ nguyên quota `100 MiB/ngày`, `nosniff`, `attachment; filename="encrypted.bin"`.
- **`core-sdk` Rust**: (1) Receiver tải lần đầu + tải `AVATAR` (`conversation_id = NULL` ở `v3`) 0 lỗi FK; (2) `is_gateway_media_stream_url` trả `false` khi URL có `X-Amz-Signature` ngay cả khi cùng origin; (3) `upsert_media_cache` `COALESCE` + cache hit `0` HTTP; (4) `outbox_queue` dùng `'SEND_MEDIA'` qua `CHECK` constraint; (5) `ImageGuardScope::Avatar` chặn ảnh `> 5 MiB`; GIF 10-byte parser chặn GIF `9000×9000`; ảnh `HD` strip GPS vẫn giữ nguyên tag TIFF `0x0112` `Orientation`; (6) `M3` `ring::aead::CHACHA20_POLY1305` round-trip `25 MiB` + người gửi tải lại `< 14d` giải mã thành công bằng khóa lưu cục bộ + chặn `<svg>` giả mạo sau giải mã.
- **Flutter & Regression (`MED-W51-05`)**: (1) `ComposerAttachmentTray` chặn `> 25 MiB`/định dạng cấm, dọn staging khi bấm `×`, giới hạn kéo-thả nhiều tệp; (2) `MediaImageBubble` 0 CLS + `mediaProgress` + Cancel + `errorMediaExpired`; (3) `MediaLightboxPage` 0 lộ đường dẫn cục bộ; (4) Giữ xanh 100% `client/test/features/chat/chat_conversation_and_room_test.dart:344,358-369` (`mediaFilePathPickerProvider` override & `errorMediaExpired`).
- **E2E Chéo LAN (MuMuPlayer ↔ Windows Desktop)**: Chạy `start-emulator-backend.ps1` (mặc định `$LanIps[0]`) → gửi ảnh dọc có GPS EXIF + caption từ MuMuPlayer sang Windows Desktop → cả 2 máy hiển thị đúng chiều dọc, thumbnail 0 CLS, 0 thẻ GPS, preview hiển thị `Ảnh: <caption>`.
