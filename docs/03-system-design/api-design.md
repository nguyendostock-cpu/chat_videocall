# Đặc Tả Hợp Đồng Giao Tiếp & Mã Lỗi Thống Nhất (`api-design.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2 — Tech Stack, Kiến trúc, Contracts & Kế hoạch Sprint
- **Vai trò sở hữu**: `agile-architect` (Principal Solution Architect)
- **Cập nhật lần cuối**: 2026-11-21
- **Căn cứ bắt buộc**: `US-001`..`US-045` ([product-backlog.md](file:///D:/Project/Idea/chat_videocall/docs/02-product-planning/product-backlog.md)), `G1-D1`..`G1-D4`, `ADR-003`..`ADR-008`, [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) §2 & §4, [database-design.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/database-design.md).

---

## 1. Ma Trận Truy Vết Hợp Đồng (`US-001`..`US-045`)

Mọi User Story trong Backlog đều được khóa chặt tới Hợp đồng tương ứng (Protobuf WSS, HTTP/2 REST, FRB v2, Admin CLI / Native Bridge):

| Nhóm / User Stories | Hợp Đồng Chính |
| :--- | :--- |
| **`US-001`**, **`US-034`** (Auth, Rotation, Argon2id Semaphore) | REST `POST /api/v1/auth/{register,login,refresh,logout}` + FRB `auth_login`, `auth_register` |
| **`US-002`** (Devices & `revoked_sessions` trên WS + HTTP) | REST `GET /api/v1/devices`, `DELETE /api/v1/devices/{id}` + Middleware `revoked_sessions` + WSS `ForceLogout` + FRB `revoke_device` |
| **`US-003`** (Đổi & Đặt lại mật khẩu) | REST `POST /api/v1/auth/password/{change,forgot,reset}` + Admin CLI `reset-password-token` + WSS `ForceLogout` |
| **`US-004`** (Hội thoại 1-1 / Nhóm & RBAC) | REST `/api/v1/conversations*` + WSS `ConversationEvent` + FRB `create_conversation`, `update_member_role` |
| **`US-005`** (Hồ sơ, Tìm Username, OS Keychain) | REST `GET/PATCH /api/v1/users/me`, `GET /api/v1/users/search`, `POST /api/v1/invites*` + FRB `SecretStore` bridge |
| **`US-006`** (Block/Unblock `G1-D3`, Report, Account Deletion) | REST `/api/v1/users/blocks*`, `POST /api/v1/reports`, `DELETE /api/v1/users/me` + WSS `UserBlockSyncEvent` |
| **`US-007`**, **`US-008`**, **`US-015`**, **`US-016`** (Core SDK, SQLite WAL, FTS5 `vi_norm`, Outbox) | WSS `ClientHello`/`ServerHello` (`protocol_version`) + FRB `init_core_sdk`, `list_conversations`, `search_messages_fts`, `on_network_changed`, `run_idle_maintenance` |
| **`US-009`**, **`US-010`** (1-1 & Group Messaging, Idempotency) | WSS `SendMessageRequest`, `SendMessageAck`, `MessageDeliver` + FRB `send_text_message` |
| **`US-011`** (Edit/Revoke + Revocation Tombstone 90–180d) | WSS `EditMessageRequest`, `RevokeMessageRequest`, `MessageEditedEvent`, `MessageRevokedEvent`, `RevocationTombstone` + FRB `edit_message`, `revoke_message` |
| **`US-012`**, **`US-035`** (S3/R2 Presigned Media ≤ 25 MB, Image Bomb, Quota 100 MB/d, Rate Limits) | REST `POST /api/v1/media/presign-upload`, `POST /api/v1/media/{id}/complete`, `GET /api/v1/media/{id}/download-url` (+ `LocalFsStorage` stream) + FRB `send_media_file`, `download_media_file` |
| **`US-013`**, **`US-014`** (Batched Watermark Sync, Gap-Fill, `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET`) | WSS `SyncWatermarksRequest`, `SyncWatermarksResponse`, `FetchDeltaRangeRequest`, `DeltaBatch`, `BatchReadAck` + FRB `mark_conversation_read` |
| **`US-017`..`US-020`**, **`US-037`** (1-1 P2P Call, Glare, Audio-First Fallback, ICE Restart, TURN HMAC L4 SNI) | REST `GET /api/v1/calls/ice-servers` + WSS `CallInvite`..`CallIceRestart` + `CallMediaStateUpdate` + FRB `call_*` |
| **`US-021`..`US-024`** (5 OS Call Lifecycle, PushKit/FCM, Wayland, Adaptive Heartbeat) | REST `PUT /api/v1/devices/current/push-token` + WSS `Ping`/`Pong` + FRB `on_app_lifecycle_changed`, `handle_incoming_call_push` |
| **`US-025`..`US-029`** (GĐ3 SFU 3–16, Make-Before-Break, VP9 SVC Viewport, Screen Share 5 OS) | REST `POST /api/v1/calls/{id}/sfu-token` + WSS `CallUpgradeToSfu`, `Sfu*`, `ReconnectMedia` + FRB `call_upgrade_to_sfu`, `sfu_update_viewport` |
| **`US-030`..`US-033`** (GĐ4 Packaging, SQLCipher, LAN History Transfer, E2EE/SFrame) | FRB `export_encrypted_backup`, `import_encrypted_backup`, `enable_conversation_e2ee` + `SendMessageRequest.e2ee_payload` |
| **`US-036`**, **`US-038`..`US-042`** (Zero-PII Logs, TTL GC, Slow-Consumer, Drain, Probes, Admin CLI) | REST `GET /healthz`, `GET /readyz`, `GET /metrics` (loopback) + WSS `ServerDraining` + Unix Socket `/admin/v1/*` + `SIGHUP` |
| **`US-043`..`US-045`** (GĐ4 Scale 100k+, Telemetry Collector, QUIC/WebTransport) | REST `POST /api/v1/telemetry/client-events` (tách cụm) + `ClientHello.capabilities` (`QUIC_WEBTRANSPORT`, `SMART_HEARTBEAT`) |

---

## 2. Hợp Đồng 1 — Protobuf v3 Binary Wire Contract (WSS `/v1/ws`)

### 2.1. Quy Tắc Đóng Khung & Bảo Vệ Tài Nguyên Kênh WebSocket
- **Endpoint**: `wss://chat.<domain>/v1/ws` (TLS 1.3 bắt buộc, chỉ chấp nhận Binary Frames; Text Frames bị đóng kết nối ngay `1003 Unsupported Data`).
- **Xác thực**: Client gửi `ClientHello` là **khung đầu tiên trong vòng 5 giây** sau khi mở WS (không đưa JWT lên URL query string để tránh lộ token vào Nginx access log!).
- **Nén `zstd` & Chống Zip-Bomb**:
  - Khung nhỏ `< 1.024 bytes`: đặt trực tiếp vào `WireEnvelope.payload`.
  - Khung lớn `≥ 1.024 bytes` (như `SyncWatermarksRequest` 200 phòng hoặc `DeltaBatch`): nén bằng `zstd` mức `3` và đặt vào `WireEnvelope.zstd_payload`.
  - **Giới hạn cứng chống tấn công cạn RAM**: Khung nén nhận vào tối đa **`256 KiB`**; kích thước sau giải nén tối đa **`1 MiB`** (vượt ngưỡng → đóng WS ngay với `PAYLOAD_TOO_LARGE`).
- **Kiểm soát Hàng đợi Slow-Consumer**: Trần gửi per-connection **`64–128 KiB`** & toàn cục **`≤ 128 MiB`** (VPS 2 GB) / **`≤ 256 MiB`** (VPS 4 GB). Khung `TypingIndicator` được ưu tiên bỏ qua (drop) trước khi ngắt kết nối.

### 2.2. Đặc Tả Schema `.proto` Đầy Đủ (`proto/v1/`)

#### `proto/v1/common.proto`
```protobuf
syntax = "proto3";

package chat.v1;

// Khớp 100% với enum Rust `ErrorCode` trong coding-standards.md §4.1
enum ErrorCode {
  ERROR_CODE_UNSPECIFIED = 0;
  ERROR_CODE_INVALID_INPUT = 1;
  ERROR_CODE_UNAUTHENTICATED = 2;
  ERROR_CODE_SESSION_REVOKED = 3;
  ERROR_CODE_SESSION_COMPROMISED = 4;
  ERROR_CODE_FORBIDDEN = 5;
  ERROR_CODE_NOT_FOUND = 6;
  ERROR_CODE_CONFLICT = 7;
  ERROR_CODE_RATE_LIMITED = 8;
  ERROR_CODE_PAYLOAD_TOO_LARGE = 9;
  ERROR_CODE_QUOTA_EXCEEDED = 10;
  ERROR_CODE_MEDIA_EXPIRED = 11;
  ERROR_CODE_SYNC_GAP_EXPIRED = 12;
  ERROR_CODE_TIMELINE_EPOCH_RESET = 13;
  ERROR_CODE_UPGRADE_REQUIRED = 14;
  ERROR_CODE_ROOM_CAPACITY_REACHED = 15;
  ERROR_CODE_SERVICE_UNAVAILABLE = 16;
  ERROR_CODE_INTERNAL = 17;
}

enum Platform {
  PLATFORM_UNSPECIFIED = 0;
  PLATFORM_WINDOWS = 1;
  PLATFORM_MACOS = 2;
  PLATFORM_LINUX = 3;
  PLATFORM_ANDROID = 4;
  PLATFORM_IOS = 5;
}

enum ConversationType {
  CONVERSATION_TYPE_UNSPECIFIED = 0;
  CONVERSATION_TYPE_DIRECT = 1;
  CONVERSATION_TYPE_GROUP = 2;
}

enum MemberRole {
  MEMBER_ROLE_UNSPECIFIED = 0;
  MEMBER_ROLE_OWNER = 1;
  MEMBER_ROLE_ADMIN = 2;
  MEMBER_ROLE_MEMBER = 3;
}

enum MessageType {
  MESSAGE_TYPE_UNSPECIFIED = 0;
  MESSAGE_TYPE_TEXT = 1;
  MESSAGE_TYPE_MEDIA = 2;
  MESSAGE_TYPE_CALL_EVENT = 3;
  MESSAGE_TYPE_SYSTEM_GROUP = 4;
}

message MediaMetadata {
  string media_id = 1;
  string file_name = 2;
  string mime_type = 3;
  uint64 size_bytes = 4;
  uint32 width = 5;           // 0 nếu không phải ảnh/video; tối đa 8192
  uint32 height = 6;          // 0 nếu không phải ảnh/video; tối đa 8192
  bool has_thumbnail = 7;
}
```

#### `proto/v1/wire.proto`
```protobuf
syntax = "proto3";

package chat.v1;

import "v1/common.proto";
import "v1/messaging.proto";
import "v1/signaling.proto";

// Khung bao cấp cao nhất cho mọi Binary WebSocket Frame
message WireEnvelope {
  uint64 correlation_id = 1;  // 0 đối với server-push không cần ghép cặp request
  int64 sent_at_ms = 2;
  oneof transport {
    WirePayload payload = 3;  // Không nén (< 1 KiB)
    bytes zstd_payload = 4;   // WirePayload nén Zstd mức 3 (>= 1 KiB, max giải nén 1 MiB)
  }
}

message WirePayload {
  oneof body {
    // Lifecycle & Control (1..19)
    ClientHello client_hello = 1;
    ServerHello server_hello = 2;
    Ping ping = 3;
    Pong pong = 4;
    ErrorFrame error_frame = 5;
    ServerDraining server_draining = 6;
    ForceLogout force_logout = 7;

    // Messaging & Sync (20..49)
    SyncWatermarksRequest sync_watermarks_request = 20;
    SyncWatermarksResponse sync_watermarks_response = 21;
    FetchDeltaRangeRequest fetch_delta_range_request = 22;
    DeltaBatch delta_batch = 23;
    SendMessageRequest send_message_request = 24;
    SendMessageAck send_message_ack = 25;
    MessageDeliver message_deliver = 26;
    EditMessageRequest edit_message_request = 27;
    EditMessageAck edit_message_ack = 28;
    MessageEditedEvent message_edited_event = 29;
    RevokeMessageRequest revoke_message_request = 30;
    RevokeMessageAck revoke_message_ack = 31;
    MessageRevokedEvent message_revoked_event = 32;
    BatchReadAck batch_read_ack = 33;
    ReadReceiptBroadcast read_receipt_broadcast = 34;
    ConversationEvent conversation_event = 35;
    UserBlockSyncEvent user_block_sync_event = 36;
    TypingIndicator typing_indicator = 37;

    // Call Signaling P2P & SFU (50..79)
    CallInvite call_invite = 50;
    CallRinging call_ringing = 51;
    CallAnswer call_answer = 52;
    CallReject call_reject = 53;
    CallCancel call_cancel = 54;
    CallHangup call_hangup = 55;
    CallAnsweredElsewhere call_answered_elsewhere = 56;
    CallBusy call_busy = 57;
    CallTimeout call_timeout = 58;
    CallIceCandidate call_ice_candidate = 59;
    CallIceRestart call_ice_restart = 60;
    CallMediaStateUpdate call_media_state_update = 61;
    CallInviteThirdParty call_invite_third_party = 62;
    CallUpgradeToSfu call_upgrade_to_sfu = 63;
    SfuControlRequest sfu_control_request = 64;
    SfuControlResponse sfu_control_response = 65;
    SfuEvent sfu_event = 66;
    ReconnectMedia reconnect_media = 67;
  }
}

message ClientHello {
  uint32 protocol_version = 1;  // Hiện tại = 1 (US-007 AC#3)
  string access_token = 2;      // Ed25519 JWT ngắn hạn 15 phút
  string device_id = 3;         // UUID thiết bị
  Platform platform = 4;
  string app_version = 5;
  bool supports_zstd = 6;
  repeated string capabilities = 7; // Dự phòng GĐ4: "E2EE_V1", "SMART_HEARTBEAT"
}

message ServerHello {
  uint32 negotiated_version = 1;
  int64 server_time_ms = 2;
  uint32 heartbeat_interval_secs = 3;  // Mặc định 45s Foreground
  uint32 max_text_bytes = 4;           // 16384
  uint32 max_ws_frame_bytes = 5;       // 262144
  uint32 server_ttl_days = 6;          // 14 (7..30)
}

message Ping {
  uint64 seq = 1;
}

message Pong {
  uint64 seq = 1;
  int64 server_time_ms = 2;
}

message ErrorFrame {
  ErrorCode code = 1;
  string message = 2;
  uint64 retry_after_ms = 3;    // > 0 khi RATE_LIMITED hoặc SERVICE_UNAVAILABLE
  bool is_retryable = 4;
}

message ServerDraining {
  uint32 reconnect_jitter_min_ms = 1;  // Mặc định 1000 ms
  uint32 reconnect_jitter_max_ms = 2;  // Mặc định 15000 ms
  uint32 shutdown_deadline_ms = 3;     // Mặc định 25000 ms
  string reason = 4;
}

message ForceLogout {
  ErrorCode code = 1;                  // SESSION_REVOKED hoặc SESSION_COMPROMISED
  uint32 revoked_session_ver = 2;
  string reason = 3;
}
```

#### `proto/v1/messaging.proto`
```protobuf
syntax = "proto3";

package chat.v1;

import "v1/common.proto";

// GUARDRAIL #1: Gộp trạng thái watermark tối đa 500 phòng vào DUY NHẤT 1 khung nén zstd!
message RoomWatermark {
  string conversation_id = 1;
  uint32 client_epoch = 2;
  uint64 local_last_seq = 3;
}

message SyncWatermarksRequest {
  repeated RoomWatermark rooms = 1;
  uint64 last_tombstone_id = 2;         // Khóa tăng dần BIGINT IDENTITY `message_tombstones.id` (chống sót MVCC)
  uint32 inline_delta_threshold = 3;    // Mặc định 20; Server chỉ inline tối đa 10 phòng hoạt động gần nhất bằng 1 câu JOIN LATERAL (MED-G2-03)
  int64 last_edit_cursor_ms = 4;        // Mốc đồng bộ tin sửa (Server áp cửa sổ lùi an toàn >= 5s chống lệch commit, BLK-G2-03)
}

enum SyncDirective {
  SYNC_DIRECTIVE_UNSPECIFIED = 0;
  SYNC_DIRECTIVE_UP_TO_DATE = 1;           // local_last_seq == head_seq_id (0 báo động giả!)
  SYNC_DIRECTIVE_DELTA_AVAILABLE = 2;      // Có tin mới & không mất tin trong TTL
  SYNC_DIRECTIVE_SYNC_GAP_EXPIRED = 3;     // local_last_seq < head && local_last_seq + 1 < min_retained
  SYNC_DIRECTIVE_TIMELINE_EPOCH_RESET = 4; // server_epoch > client_epoch || local_last_seq > head
}

message RoomSyncStatus {
  string conversation_id = 1;
  SyncDirective directive = 2;
  uint32 server_epoch = 3;
  uint64 server_head_seq = 4;
  uint64 min_retained_seq = 5;
  uint64 last_read_seq_id = 6;
  uint32 unread_count = 7;
  repeated MessageItem inline_messages = 8; // Tối đa inline_delta_threshold tin, chỉ cho <= 10 phòng nóng nhất (1 JOIN LATERAL)
  bool has_more_delta = 9;
}

message RevocationTombstone {
  string conversation_id = 1;
  string server_msg_id = 2;
  uint32 timeline_epoch = 3;
  uint64 seq_id = 4;
  string revoked_by = 5;
  int64 revoked_at_ms = 6;
  uint64 tombstone_id = 7;              // Khớp `message_tombstones.id` (BIGINT IDENTITY)
}

message SyncWatermarksResponse {
  repeated RoomSyncStatus statuses = 1;
  repeated RevocationTombstone tombstones = 2;
  uint64 server_tombstone_id = 3;       // Con trỏ tombstone lớn nhất trả về (Client lưu vào local_meta)
  // Danh sách phòng mới user vừa được thêm vào mà chưa có trong yêu cầu của Client
  repeated string discovered_conversation_ids = 4;
  // Danh sách phòng có trong request của Client nhưng user đã rời/bị xóa khỏi nhóm (HRK-G2-02)
  repeated string removed_conversation_ids = 5;
  // Toàn bộ tin nhắn đã được sửa từ (last_edit_cursor_ms - 5000ms) trở lại đây (BLK-G2-03)
  repeated MessageItem edited_messages = 6;
  int64 server_edit_cursor_ms = 7;
}

message FetchDeltaRangeRequest {
  string conversation_id = 1;
  uint32 timeline_epoch = 2;
  uint64 from_seq_inclusive = 3;
  uint64 to_seq_inclusive = 4;  // 0 = đến server_head_seq
  uint32 limit = 5;             // Tối đa 200 tin/lô
}

message DeltaBatch {
  string conversation_id = 1;
  uint32 timeline_epoch = 2;
  repeated MessageItem messages = 3;
  uint64 next_from_seq = 4;
  bool has_more = 5;
}

message MessageItem {
  string server_msg_id = 1;
  string client_msg_id = 2;
  string conversation_id = 3;
  uint32 timeline_epoch = 4;
  uint64 seq_id = 5;
  string sender_id = 6;
  MessageType msg_type = 7;
  string body_text = 8;          // Rỗng nếu đã thu hồi hoặc thuần media
  MediaMetadata media = 9;
  string reply_to_msg_id = 10;
  int64 created_at_ms = 11;
  int64 edited_at_ms = 12;       // 0 nếu chưa sửa
  int64 revoked_at_ms = 13;      // > 0 nếu đã thu hồi
  bytes e2ee_ciphertext = 14;    // Dự phòng GĐ4 (US-033)
  ConversationEvent system_event = 15; // Có giá trị khi msg_type == MESSAGE_TYPE_SYSTEM_GROUP (HRK-G2-02)
}

message SendMessageRequest {
  string conversation_id = 1;
  string client_msg_id = 2;      // UUIDv7 bắt buộc cho Idempotency
  MessageType msg_type = 3;
  string body_text = 4;          // <= 16.384 bytes UTF-8
  string media_id = 5;           // Đã hoàn tất bước /media/{id}/complete
  string reply_to_msg_id = 6;
  bytes e2ee_ciphertext = 7;     // Dự phòng GĐ4
}

message SendMessageAck {
  string conversation_id = 1;
  string client_msg_id = 2;
  string server_msg_id = 3;
  uint32 timeline_epoch = 4;
  uint64 seq_id = 5;
  int64 created_at_ms = 6;
  bool is_duplicate = 7;
}

message MessageDeliver {
  MessageItem message = 1;
}

// Cho phép tác giả sửa tin nhắn văn bản trong cửa sổ edit_window_secs (mặc định 86400s = 24h; quá hạn -> FORBIDDEN)
// Client điền đủ (timeline_epoch, seq_id, original_created_at_ms) từ SQLite để đánh thẳng PK phân vùng (BLK-G2-03)
message EditMessageRequest {
  string conversation_id = 1;
  string server_msg_id = 2;
  int64 original_created_at_ms = 3; // Partition Pruning biên ngày [ts - 1d .. ts + 2d)
  string new_body_text = 4;         // <= 16.384 bytes
  uint32 timeline_epoch = 5;
  uint64 seq_id = 6;
}

message EditMessageAck {
  string conversation_id = 1;
  string server_msg_id = 2;
  int64 edited_at_ms = 3;
}

message MessageEditedEvent {
  string conversation_id = 1;
  string server_msg_id = 2;
  string new_body_text = 3;
  int64 edited_at_ms = 4;
}

// Client điền đủ (timeline_epoch, seq_id, original_created_at_ms) để đánh thẳng PK phân vùng < 0.1 ms (BLK-G2-03)
message RevokeMessageRequest {
  string conversation_id = 1;
  string server_msg_id = 2;
  int64 original_created_at_ms = 3;
  uint32 timeline_epoch = 4;
  uint64 seq_id = 5;
}

message RevokeMessageAck {
  string conversation_id = 1;
  string server_msg_id = 2;
  int64 revoked_at_ms = 3;
}

message MessageRevokedEvent {
  RevocationTombstone tombstone = 1;
}

// Gom nhiều ACK đã đọc theo cửa sổ 50-150 ms phía Client (US-013 AC#2)
message ReadCursor {
  string conversation_id = 1;
  uint32 timeline_epoch = 2;
  uint64 last_read_seq_id = 3;
}

message BatchReadAck {
  repeated ReadCursor cursors = 1;
}

message ReadReceiptBroadcast {
  string conversation_id = 1;
  string user_id = 2;
  uint32 timeline_epoch = 3;
  uint64 last_read_seq_id = 4;
}

message ConversationEvent {
  string conversation_id = 1;
  string event_kind = 2;         // CREATED, UPDATED, MEMBER_ADDED, MEMBER_REMOVED, ROLE_CHANGED
  string actor_user_id = 3;
  string target_user_id = 4;
  MemberRole new_role = 5;
  string new_title = 6;
  uint32 timeline_epoch = 7;
  uint64 seq_id = 8;
}

message UserBlockSyncEvent {
  string blocked_user_id = 1;
  bool is_blocked = 2;
  int64 updated_at_ms = 3;
}

message TypingIndicator {
  string conversation_id = 1;
  string user_id = 2;
  bool is_typing = 3;
}
```

#### `proto/v1/signaling.proto`
```protobuf
syntax = "proto3";

package chat.v1;

enum CallMediaKind {
  CALL_MEDIA_KIND_UNSPECIFIED = 0;
  CALL_MEDIA_KIND_AUDIO = 1;
  CALL_MEDIA_KIND_VIDEO = 2;
}

message CallInvite {
  string call_id = 1;
  string conversation_id = 2;
  string caller_user_id = 3;
  string caller_device_id = 4;
  CallMediaKind media_kind = 5;
  string sdp_offer = 6;           // Không log nội dung SDP (Zero-PII!)
  int64 created_at_ms = 7;
}

message CallRinging {
  string call_id = 1;
  string callee_device_id = 2;
}

message CallAnswer {
  string call_id = 1;
  string callee_device_id = 2;
  string sdp_answer = 3;
}

message CallReject {
  string call_id = 1;
  string reason = 2;              // DECLINED, DND
}

message CallCancel {
  string call_id = 1;
  string reason = 2;
}

message CallHangup {
  string call_id = 1;
  string reason = 2;              // NORMAL, NETWORK_LOST, MEDIA_ERROR
}

message CallAnsweredElsewhere {
  string call_id = 1;
  string winning_device_id = 2;
}

message CallBusy {
  string call_id = 1;
}

message CallTimeout {
  string call_id = 1;
}

message CallIceCandidate {
  string call_id = 1;
  string candidate = 2;
  string sdp_mid = 3;
  uint32 sdp_mline_index = 4;
}

message CallIceRestart {
  string call_id = 1;
  string sdp_offer = 2;
  bool is_answer = 3;
}

message CallMediaStateUpdate {
  string call_id = 1;
  bool mic_muted = 2;
  bool camera_enabled = 3;
  bool screen_share_active = 4;
  bool audio_first_fallback_active = 5;
}

// Client mời thêm người thứ 3 khi đang gọi 1-1 P2P (kích hoạt Make-Before-Break sang SFU ở GĐ3, US-026)
message CallInviteThirdParty {
  string call_id = 1;
  repeated string invite_user_ids = 2;
}

// Server chỉ thị nâng cấp Make-Before-Break P2P -> mediasoup-rs SFU (GĐ3, US-026)
message CallUpgradeToSfu {
  string call_id = 1;
  string room_id = 2;
  string sfu_signaling_endpoint = 3;
  string call_join_token = 4;     // Ed25519 JWT hạn <= 5 phút
  repeated string participant_user_ids = 5;
}

message SfuControlRequest {
  string room_id = 1;
  string action = 2;              // JOIN, CREATE_TRANSPORT, CONNECT_TRANSPORT, PRODUCE, CONSUME, PAUSE_CONSUMER, RESUME_CONSUMER, SET_LAYERS, LEAVE
  string call_join_token = 3;     // Bắt buộc trên JOIN
  bytes json_params = 4;          // Tham số RTP/DTLS chuẩn mediasoup (SDP/RTP capabilities gọn)
}

message SfuControlResponse {
  string room_id = 1;
  string action = 2;
  bytes json_result = 3;
}

message SfuEvent {
  string room_id = 1;
  string event_type = 2;          // MEDIA_READY, PEER_JOINED, PEER_LEFT, NEW_PRODUCER, PRODUCER_CLOSED, ACTIVE_SPEAKERS, PEER_KICKED
  string peer_user_id = 3;
  bytes json_payload = 4;
}

message ReconnectMedia {
  string room_id = 1;
  uint32 jitter_ms = 2;
  string reason = 3;              // SFU_WORKER_RESTART, SERVER_DRAINING
}
```

---

## 3. Hợp Đồng 2 — HTTP/2 REST API (`/api/v1/*`) & Giao Diện Vận Hành

### 3.1. Quy Ước Chung, Bảo Mật & Middleware Bắt Buộc
- **Base URL**: `https://chat.<domain>/api/v1` (TLS 1.3 + HTTP/2 bắt buộc).
- **Serialization**: JSON `snake_case`, UTF-8, `Content-Type: application/json`.
- **Chuỗi Middleware bắt buộc trên MỌI endpoint có Auth**:
  1. `RealIpLayer` (trích xuất IP thật qua PROXY protocol từ Nginx `127.0.0.1`).
  2. `GovernorRateLimitLayer` (Token Bucket / GCRA theo IP hoặc `user_id`, giới hạn bộ nhớ).
  3. `Ed25519JwtAuthLayer` (khóa cứng `Algorithm::EdDSA`, từ chối mọi thuật toán khác).
  4. **`RevokedSessionGuardLayer` (`moka` RAM, TTL 15 phút)**: kiểm tra `(claims.did, claims.sver)` trên **100% HTTP REST API** (bao gồm tải tệp, đổi mật khẩu, lấy danh sách phòng, cấp TURN/SFU token) — đóng kín cửa sổ mù 15 phút của JWT (`US-002`, `ADR-004`).
- **Headers Chuẩn**:
  - Request: `Authorization: Bearer <jwt>`, `X-Request-Id: <uuid>` (tùy chọn), `Idempotency-Key: <uuidv7>` (bắt buộc với các `POST` tạo tài nguyên).
  - Response: `X-Request-Id`, `Retry-After` (khi `429`/`503`).
- **Cấu trúc Phản hồi Lỗi JSON Thống nhất** (`coding-standards.md` §4.2):
  ```json
  {
    "error_code": "SESSION_REVOKED",
    "message": "Device session has been revoked",
    "request_id": "019a0c8b-4f10-7b2a-8c3d-5f6a7b8c9d0e",
    "retry_after_secs": null
  }
  ```

### 3.2. Danh Mục Endpoints REST Chi Tiết

#### A. Xác Thực, Đăng Ký (`ALLOW_PUBLIC_SIGNUP`) & Mật Khẩu (`US-001`, `US-003`, `US-034`, `G1-D3`)

| Method & Path | Auth & Rate Limit | Request Schema (Tóm tắt) | Response & Validation Rules |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/auth/config` | Public; `≤ 30/phút/IP` | *(None)* | `200 OK`: `{ allow_public_signup: bool, max_attachment_bytes: 26214400, max_text_bytes: 16384 }` (cho phép UI hiển thị đúng chế độ đăng ký mở hay chỉ qua mã mời theo `G1-D3`). |
| `POST /api/v1/auth/register` | Public; `≤ 5/phút/IP`; Argon2id Semaphore | `{ username, email, password, display_name, device_name, platform, app_version, invite_code? }` | `201 Created`: `{ user, device_id, access_token, access_expires_in_secs: 900, refresh_token }`. Nếu `ALLOW_PUBLIC_SIGNUP=false` và không có `invite_code` hợp lệ → `403 FORBIDDEN`. Password ≥ 10 ký tự. |
| `POST /api/v1/auth/login` | Public; `≤ 5/phút/IP` + khóa tăng dần sau 5 lần sai; Argon2id Semaphore | `{ identifier (username hoặc email), password, device_id?, device_name, platform, app_version }` | `200 OK`: `{ user, device_id, access_token, access_expires_in_secs: 900, refresh_token }`. Thời gian phản hồi đồng nhất chống timing attack (`US-034` AC#3). |
| `POST /api/v1/auth/refresh` | Public (Refresh Token); `≤ 20/phút/IP` | `{ refresh_token, device_id }` | `200 OK`: `{ access_token, access_expires_in_secs: 900, refresh_token (mới — xoay vòng) }`. Phát hiện reuse token cũ → thu hồi sạch `device_id` (`revoked_sessions`), trả `401 SESSION_COMPROMISED` + Audit Log. |
| `POST /api/v1/auth/logout` | JWT + `revoked_sessions` | `{}` | `204 No Content`. Ghi `revoked_device_events` + `moka`, hủy Refresh Token thiết bị hiện tại. |
| `POST /api/v1/auth/password/change` | JWT + `revoked_sessions`; `≤ 5/phút/user`; Argon2id Semaphore | `{ current_password, new_password }` | `204 No Content`. Đổi hash Argon2id, thu hồi **toàn bộ thiết bị khác** (`revoked_sessions` + `FORCE_LOGOUT`), giữ thiết bị hiện tại + Audit Log (`US-003` AC#1). |
| `POST /api/v1/auth/password/forgot` | Public; `≤ 5/phút/IP` | `{ email }` | Luôn trả `202 Accepted` với thông điệp trung lập (anti-enumeration, `US-003` AC#3); nếu tồn tại gửi Email token 1 lần hạn 15 phút. |
| `POST /api/v1/auth/password/reset` | Public; `≤ 5/phút/IP`; Argon2id Semaphore | `{ reset_token, new_password }` | `204 No Content`. Chấp nhận token từ Email hoặc Admin CLI; thu hồi **100% thiết bị** + Audit Log. |

#### B. Thiết Bị & Push Tokens (`US-002`, `US-021`, `US-022`)

| Method & Path | Auth & Rate Limit | Request / Response |
| :--- | :--- | :--- |
| `GET /api/v1/devices` | JWT + `revoked_sessions` | `200 OK`: `{ devices: [{ device_id, device_name, platform, app_version, last_seen_at, is_current }] }`. |
| `PUT /api/v1/devices/current/push-token` | JWT + `revoked_sessions` | Req: `{ push_token?, voip_push_token? }` → `204 No Content`. Dùng cập nhật APNs Alert, PushKit VoIP (iOS), FCM (Android). |
| `DELETE /api/v1/devices/{device_id}` | JWT + `revoked_sessions` | `204 No Content`. Xóa Refresh Token, ghi `revoked_device_events` + `moka` `revoked_sessions`, bắn WSS `ForceLogout` ngắt kết nối ≤ 3s + Audit Log. |

#### C. Hồ Sơ, Liên Hệ, Chặn Người Dùng (`G1-D3`), Báo Cáo & Xóa Tài Khoản (`US-005`, `US-006`)

| Method & Path | Auth & Rate Limit | Request / Response & Quy Tắc |
| :--- | :--- | :--- |
| `GET /api/v1/users/me` | JWT + `revoked_sessions` | `200 OK`: `{ id, username, email, display_name, avatar_media_id, created_at }`. |
| `PATCH /api/v1/users/me` | JWT + `revoked_sessions` | Req: `{ display_name?, avatar_media_id? }` → `200 OK`: đối tượng `user` đã cập nhật. |
| `GET /api/v1/users/search?username=<q>&limit=20` | JWT + `revoked_sessions`; `≤ 30/phút/user` | `200 OK`: `{ users: [{ id, username, display_name, avatar_media_id }] }` (tự ẩn người đã chặn mình). |
| `DELETE /api/v1/users/me` | JWT + `revoked_sessions`; Argon2id Semaphore | Req: `{ current_password }` (`US-006` AC#3 — Apple 5.1.1(v) / Play Policy) → `204 No Content`. Thu hồi mọi thiết bị qua `revoked_sessions`, rời nhóm, ẩn danh hóa tài khoản, ghi Audit Log. |
| `GET /api/v1/users/blocks` | JWT + `revoked_sessions` | `200 OK`: `{ blocked_users: [{ user_id, username, display_name, blocked_at }] }`. *(Nền tảng `GĐ1b` theo `G1-D3`)*. |
| `POST /api/v1/users/blocks` | JWT + `revoked_sessions` | Req: `{ blocked_user_id }` → `201 Created`. Chặn 1-1 chat + từ chối PushKit/FCM cuộc gọi đến; phát `UserBlockSyncEvent` sang mọi thiết bị của người chặn + Audit Log. |
| `DELETE /api/v1/users/blocks/{blocked_user_id}` | JWT + `revoked_sessions` | `204 No Content`. Bỏ chặn & phát `UserBlockSyncEvent(is_blocked=false)` + Audit Log. |
| `POST /api/v1/reports` | JWT + `revoked_sessions`; `≤ 10/giờ/user` | Req: `{ target_user_id?, conversation_id?, message_id?, reason_code, details? }` → `201 Created`: `{ report_id, status: "OPEN" }` + Audit Log (`US-006` AC#2). |
| `POST /api/v1/invites` | JWT + `revoked_sessions` | Req: `{ invite_type: "DIRECT_CONTACT"|"GROUP_JOIN", conversation_id?, max_uses?, expires_in_hours }` → `201 Created`: `{ code, expires_at }`. |
| `POST /api/v1/invites/{code}/redeem` | JWT + `revoked_sessions` | `200 OK`: `{ conversation_id, conv_type }` (kiểm tra hết hạn, `used_count < max_uses`, và `user_blocks`). |

#### D. Hội Thoại & Phân Quyền Nhóm RBAC (`US-004`)

| Method & Path | Auth & Quyền RBAC | Request / Response & Quy Tắc |
| :--- | :--- | :--- |
| `GET /api/v1/conversations?cursor=<ts>&limit=50` | JWT + `revoked_sessions` | `200 OK`: `{ conversations: [...], next_cursor }`. Chỉ trả phòng user là thành viên. |
| `POST /api/v1/conversations` | JWT + `revoked_sessions` + `Idempotency-Key` | Req: `{ conv_type: "DIRECT"|"GROUP", title?, member_user_ids[] }` → `201 Created` (hoặc `200 OK` nếu phòng 1-1 đã tồn tại theo `direct_pair_key`). Từ chối `403 FORBIDDEN` nếu bị chặn ở 1-1. |
| `GET /api/v1/conversations/{conversation_id}` | JWT + `revoked_sessions` + Thành viên phòng | `200 OK`: Chi tiết phòng + danh sách thành viên & vai trò (`OWNER`/`ADMIN`/`MEMBER`). Người ngoài phòng → `403 FORBIDDEN` (chống IDOR). |
| `PATCH /api/v1/conversations/{conversation_id}` | JWT + `revoked_sessions` + `OWNER`/`ADMIN` | Req: `{ title?, avatar_media_id? }` → `200 OK` + sinh `ConversationEvent` có `seq_id`. |
| `POST /api/v1/conversations/{conversation_id}/members` | JWT + `revoked_sessions` + `OWNER`/`ADMIN` | Req: `{ user_ids[] }` → `200 OK` + sinh `ConversationEvent`. |
| `PATCH /api/v1/conversations/{conversation_id}/members/{user_id}` | JWT + `revoked_sessions` + `OWNER` | Req: `{ role: "OWNER"|"ADMIN"|"MEMBER" }` → `200 OK` + Audit Log. Chuyển `OWNER` hạ nguyên tử người cũ xuống `ADMIN`. |
| `DELETE /api/v1/conversations/{conversation_id}/members/{user_id}?successor_user_id=<uuid>` | JWT + `revoked_sessions` + (`OWNER`/`ADMIN` hoặc tự rời) | `204 No Content`. Nếu `OWNER` tự rời khi còn thành viên khác mà chưa truyền query `?successor_user_id` → `409 CONFLICT` (`US-004` AC#3). Ở GĐ3 tự động ngắt SFU transport trong ≤ 3s (`US-025` AC#3). |

#### E. Tải Lên & Tải Xuống Ảnh/Tệp qua S3/R2 Presigned URL (`US-012`, `G1-D2`, `ADR-003`)

| Method & Path | Auth & Kiểm Soát | Request / Response & Ràng Buộc Bảo Mật |
| :--- | :--- | :--- |
| `POST /api/v1/media/presign-upload` | JWT + `revoked_sessions` + RBAC phòng *(nếu `MESSAGE`/Group Avatar)* + `Idempotency-Key` | **Req**: `{ usage_scope: "MESSAGE"|"AVATAR", conversation_id?, file_name, declared_size_bytes (1..26214400; AVATAR <= 5242880), media_kind, sha256_hex, width? (1..8192), height? (1..8192), has_thumbnail, thumbnail_size_bytes? (≤ 524288) }`.<br>**Checks & Atomic Quota Reservation (`HRK-G2-01`)**: ≤ 25 MiB/tệp (`413 PAYLOAD_TOO_LARGE`); ảnh ≤ 8192×8192 (`400 INVALID_INPUT`); **giữ chỗ quota nguyên tử ngay tại đây** (`INSERT INTO user_media_quotas ... ON CONFLICT DO UPDATE SET used_bytes = used_bytes + (main + thumb) WHERE used_bytes + (main + thumb) <= 104857600`) — trả `0 rows` → `429 QUOTA_EXCEEDED` (chặn 100% race condition bắn 50 presign song song).<br>**Res `201 Created`**: `{ media_id, storage_backend: "S3_R2"|"LOCAL_FS", upload_method: "PUT", upload_url, required_headers: { "Content-Length": "...", "x-amz-content-sha256": "..." }, thumbnail_upload_url?, expires_at }`. *(Presigned URL hạn cứng 5 phút; prefix `msg/YYYY-MM-DD/` áp S3 Lifecycle 14d, prefix `avatar/` không áp TTL 14d)*. |
| `PUT /api/v1/media/{media_id}/upload-stream` | *(Chỉ bật khi `LocalFsStorage`)* JWT + `revoked_sessions` + Uploader | HTTP/2 Streaming body trực tiếp ra đĩa theo khối **≤ 64 KiB/stream**, kiểm tra `Content-Length ≤ 25 MiB` và trần đĩa **≤ 40–50% SSD** trước khi ghi. |
| `POST /api/v1/media/{media_id}/complete` | JWT + `revoked_sessions` + Uploader | **Idempotent**: Nếu `status == 'READY'` trả ngay `200 OK`. Ngược lại Server gọi S3/R2 `HEAD` (xác nhận tồn tại & `actual_size == declared_size ≤ 25 MiB`) + `GET Range: bytes=0-8191` → kiểm tra Magic Bytes thật qua `infer` (chặn `text/html`, `image/svg+xml`, `application/x-executable`... giả mạo). **Nếu `has_thumbnail = true`**: bắt buộc chạy `HEAD` (`≤ 512 KiB`) + `Range 0-8191` Magic Bytes cho **cả `thumbnail_object_key`** (chỉ chấp nhận `image/jpeg`, `image/png`, `image/webp` — `HRK-G2-01`). Nếu 1 trong 2 lỗi → `DeleteObject` **cả 2 object** + `400 INVALID_INPUT`. Hợp lệ → `200 OK`: `{ media_id, status: "READY", detected_mime, actual_size_bytes, expires_at }`. |
| `GET /api/v1/media/{media_id}/download-url` | JWT + `revoked_sessions` + RBAC phòng *(hoặc mọi user đã đăng nhập nếu `AVATAR`)* | Kiểm tra quyền thành viên & `status == 'READY'` (nếu hết TTL/Early Eviction/Revoked → **`410 GONE` với `error_code: "MEDIA_EXPIRED"`**).<br>**Res `200 OK`**: `{ download_url (Presigned GET TTL 5m), thumbnail_download_url?, detected_mime, file_name, actual_size_bytes, expires_at }`. **Chuẩn AWS S3 SigV4 (`HRK-G2-01`)**: Presigned GET **chỉ** ký `response-content-disposition=attachment; filename="..."` (hoặc `inline` chỉ cho whitelist `image/jpeg`, `image/png`, `image/webp`) và `response-content-type` (không nhét `X-Content-Type-Options` vào chuỗi ký SigV4 tránh `403 SignatureDoesNotMatch`; header `X-Content-Type-Options: nosniff` cấu hình tại Bucket/Domain Response Header Rule của R2/MinIO và trên `LocalFsStorage`). **Client bắt buộc kiểm tra `image::image_dimensions()` (`≤ 8192×8192` ảnh, `≤ 1024×1024` thumbnail) trước khi decode mọi ảnh tải về!** |
| `GET /api/v1/media/{media_id}/stream` | *(Chỉ bật khi `LocalFsStorage`)* JWT + `revoked_sessions` + RBAC phòng | HTTP/2 Streaming đọc từ đĩa theo khối ≤ 64 KiB + `X-Content-Type-Options: nosniff` + `Content-Disposition: attachment` (trừ whitelist ảnh an toàn) + hỗ trợ `Range`. |

#### F. Cuộc Gọi: TURN Ephemeral HMAC & SFU Join Token (`US-018`, `US-025`, `US-037`)

| Method & Path | Auth & Quyền | Request / Response |
| :--- | :--- | :--- |
| `GET /api/v1/calls/ice-servers` | JWT + `revoked_sessions`; `≤ 10/phút/user` | `200 OK`: `{ ttl_secs: 43200, ice_servers: [{ urls: ["stun:turn.<domain>:3478"] }, { urls: ["turn:turn.<domain>:3478?transport=udp", "turn:turn.<domain>:3478?transport=tcp", "turns:turn.<domain>:443?transport=tcp"], username: "<unix_exp>:<user_id>", credential: "<base64_hmac_sha1>" }] }`. |
| `POST /api/v1/calls/{call_id}/sfu-token` | *(GĐ3)* JWT + `revoked_sessions` + RBAC phòng | Kiểm tra sức chứa ≤ 16 người (`409 ROOM_CAPACITY_REACHED`).<br>**Res `200 OK`**: `{ room_id, sfu_endpoint, call_join_token (Ed25519 JWT, exp <= 300s, claims: { room_id, user_id, device_id, can_publish, can_screen_share }), expires_in_secs: 300 }`. |

#### G. Probes, Observability & Admin CLI Unix Socket (`US-041`, `US-042`, `US-043`)

| Giao Diện / Endpoint | Mạng Tiếp Cận | Hành Vi & Phản Hồi |
| :--- | :--- | :--- |
| `GET /healthz` | Public / LB (không cần JWT) | `200 OK` `< 50 ms`: `{ "status": "ok" }` (Liveness event loop). |
| `GET /readyz` | LB / Ops (không cần JWT) | Kiểm tra `sqlx` DB pool ping + SFU worker (GĐ3+) + `!is_draining`. Trả `200 OK` hoặc **`503 Service Unavailable`** ngay khi nhận `SIGTERM` (`SERVER_DRAINING`). |
| `GET /metrics` | **CHỈ `127.0.0.1:9091`** (Nginx chặn cứng `403`/`404` từ Internet) | Chuẩn OpenMetrics text (`global_ws_send_buffer_bytes`, `active_ws_connections`, `slow_consumer_drops_total`, `sync_gap_expired_total`, `timeline_epoch_reset_total`, `ttl_partition_drop_duration_ms`, `media_disk_usage_pct`, `early_eviction_total`, `turn_relay_ratio`...). |
| `POST /api/v1/telemetry/client-events` | *(GĐ4 — tách cụm Telemetry, `US-043`)* JWT + Opt-in | Nhận batch metrics ẩn danh Zero-PII (`crash_free`, `cold_start_ms`, `sqlite_busy_count`, `wal_size_bytes`). |
| **Admin Unix Socket** `/run/chat-server/admin.sock` (`chmod 0660`, không mở TCP!) | **Chỉ tiến trình cục bộ qua `chat-admin-cli`** | • `GET /admin/v1/stats`: Trả JSON thống kê sống (WS, Global buffer, hot rooms, DB pool, media disk/quota, SFU rooms).<br>• `POST /admin/v1/users/{user_id}/kick`: Khóa/ngắt toàn bộ thiết bị user → `revoked_sessions` + `FORCE_LOGOUT` ≤ 3s + Audit Log.<br>• `POST /admin/v1/devices/{device_id}/revoke`: Thu hồi 1 thiết bị + Audit Log.<br>• `POST /admin/v1/users/{user_id}/reset-password-token`: Sinh mã đặt lại mật khẩu 1 lần (15p) cho self-host (`US-003` AC#2).<br>• `POST /admin/v1/config/reload`: Tương đương tín hiệu `SIGHUP` — nạp lại `ArcSwap<RuntimeConfig>` (TTL 7–30 ngày, rate limits, `ALLOW_PUBLIC_SIGNUP`, bật/tắt Drain). |

---

## 4. Hợp Đồng 3 — `flutter_rust_bridge` v2 Rust ↔ Dart API (`core-sdk/src/api/`)

### 4.1. Nguyên Tắc Ranh Giới FFI Bắt Buộc
- Mọi hàm bất đồng bộ chạy trên runtime Tokio nội bộ của `core-sdk`, **tuyệt đối không chặn Main UI Thread Flutter**.
- **Cấm truyền dữ liệu Media nặng qua FFI**: Mọi hàm tải lên/tải xuống chỉ truyền **`file_path: String`**; `core-sdk` đọc/ghi trực tiếp đĩa bằng `reqwest` HTTP/2 streaming (≤ 64 KiB buffer).
- **Reactive UI qua `StreamSink`**: Flutter đăng ký 1 luồng sự kiện toàn cục (`CoreEvent`) và/hoặc luồng theo phòng dùng `StreamProvider.autoDispose` + `ref.select()`.

### 4.2. Đặc Tả Signature Rust Public API (`#[frb]`)

```rust
// core-sdk/src/api/mod.rs — Ranh giới FRB v2 duy nhất giữa Rust & Dart

pub struct CoreInitConfig {
    pub db_dir_path: String,          // Private sandbox của Main App (Cấm App Group iOS!)
    pub media_cache_dir_path: String,
    pub server_base_url: String,      // vd: "https://chat.example.com"
    pub ws_url: String,               // vd: "wss://chat.example.com/v1/ws"
    pub platform: ClientPlatform,
    pub app_version: String,
    pub device_name: String,
    pub mobile_db_key_hex: Option<String>, // GĐ4 SQLCipher từ Android Keystore / iOS Keychain
}

pub struct CoreError {
    pub code: CoreErrorCode,          // Ánh xạ 1:1 với 17 ErrorCode chuẩn (Mục 5)
    pub is_retryable: bool,
    pub retry_after_ms: Option<u64>,
    pub user_hint_key: String,        // Khóa i18n, vd: "error.auth.session_revoked"
}

// 1. Khởi tạo, Vòng đời OS & Bảo trì SQLite (US-007, US-008, US-016, US-024)
pub async fn init_core_sdk(
    config: CoreInitConfig,
    event_sink: StreamSink<CoreEvent>,
) -> Result<(), CoreError>;
pub async fn set_mobile_secret_tokens(refresh_token: Option<String>) -> Result<(), CoreError>;
pub async fn on_app_lifecycle_changed(state: AppLifecycleState) -> Result<(), CoreError>;
pub async fn on_network_changed(status: NetworkStatus) -> Result<(), CoreError>;
pub async fn run_idle_maintenance() -> Result<MaintenanceReport, CoreError>;
pub async fn export_diagnostic_logs(dest_path: String) -> Result<String, CoreError>;

// 2. Xác thực, Cấu hình Đăng ký, Thiết bị, Hồ sơ, Mã mời & An toàn Tài khoản (US-001..US-003, US-005, US-006, HRK-G2-03)
pub async fn get_auth_config() -> Result<AuthConfigDto, CoreError>;
pub async fn auth_register(req: RegisterInput) -> Result<AuthSessionDto, CoreError>;
pub async fn auth_login(req: LoginInput) -> Result<AuthSessionDto, CoreError>;
pub async fn auth_logout() -> Result<(), CoreError>;
pub async fn auth_change_password(current_pw: String, new_pw: String) -> Result<(), CoreError>;
pub async fn auth_forgot_password(email: String) -> Result<(), CoreError>;
pub async fn auth_reset_password(reset_token: String, new_pw: String) -> Result<(), CoreError>;
pub async fn list_devices() -> Result<Vec<DeviceDto>, CoreError>;
pub async fn revoke_device(device_id: String) -> Result<(), CoreError>;
pub async fn update_push_tokens(
    push_token: Option<String>,
    voip_push_token: Option<String>,
) -> Result<(), CoreError>;
pub async fn get_my_profile() -> Result<UserProfileDto, CoreError>;
pub async fn update_my_profile(
    display_name: Option<String>,
    avatar_file_path: Option<String>, // Đường dẫn tệp cục bộ -> core-sdk tự upload usage_scope="AVATAR" (<= 5 MiB)
) -> Result<UserProfileDto, CoreError>;
pub async fn search_users(username_query: String) -> Result<Vec<UserProfileDto>, CoreError>;
pub async fn list_blocked_users() -> Result<Vec<BlockedUserDto>, CoreError>;
pub async fn block_user(user_id: String) -> Result<(), CoreError>;
pub async fn unblock_user(user_id: String) -> Result<(), CoreError>;
pub async fn create_invite(req: CreateInviteInput) -> Result<InviteDto, CoreError>;
pub async fn redeem_invite(code: String) -> Result<ConversationSummaryDto, CoreError>;
pub async fn report_abuse(req: AbuseReportInput) -> Result<String, CoreError>;
pub async fn delete_account(current_password: String) -> Result<(), CoreError>;

// 3. Hội thoại, Quản trị Nhóm RBAC, Tin nhắn, Outbox & Tìm kiếm FTS5 Tiếng Việt (US-004, US-008..US-016, HRK-G2-03)
pub async fn list_conversations(limit: u32, before_ms: Option<i64>) -> Result<Vec<ConversationSummaryDto>, CoreError>;
pub async fn create_conversation(req: CreateConversationInput) -> Result<ConversationSummaryDto, CoreError>;
pub async fn get_conversation_details(conv_id: String) -> Result<ConversationDetailDto, CoreError>;
pub async fn update_conversation(
    conv_id: String,
    title: Option<String>,
    avatar_file_path: Option<String>,
) -> Result<ConversationSummaryDto, CoreError>;
pub async fn add_conversation_members(
    conv_id: String,
    user_ids: Vec<String>,
) -> Result<ConversationDetailDto, CoreError>;
pub async fn update_member_role(conv_id: String, user_id: String, role: MemberRoleDto) -> Result<(), CoreError>;
pub async fn remove_member(conv_id: String, user_id: String, successor_id: Option<String>) -> Result<(), CoreError>;
pub async fn get_messages_page(
    conv_id: String,
    anchor_rowid: Option<i64>,
    direction: PageDirection,
    limit: u32,
) -> Result<Vec<MessageDto>, CoreError>;
pub async fn send_text_message(
    conv_id: String,
    body_text: String,
    reply_to_msg_id: Option<String>,
) -> Result<MessageDto, CoreError>;
pub async fn retry_outbox_message(client_msg_id: String) -> Result<(), CoreError>;
// `core-sdk` tự đọc (timeline_epoch, seq_id, created_at_ms) từ SQLite theo `server_msg_id` trước khi gửi WSS
pub async fn edit_message(conv_id: String, server_msg_id: String, new_body: String) -> Result<(), CoreError>;
pub async fn revoke_message(conv_id: String, server_msg_id: String) -> Result<(), CoreError>;
pub async fn mark_conversation_read(conv_id: String, seq_id: u64) -> Result<(), CoreError>;
pub async fn search_messages_fts(
    query: String,
    conv_id: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<Vec<FtsSearchHitDto>, CoreError>;

// 4. Media Streaming qua Đường dẫn Tệp (US-012 — Không copy 25 MB qua FFI; kiểm tra image_dimensions cả 2 đầu!)
pub async fn send_media_file(
    conv_id: String,
    local_file_path: String,
    caption: Option<String>,
) -> Result<MessageDto, CoreError>;
pub async fn download_media_file(media_id: String) -> Result<String, CoreError>;
pub async fn evict_media_cache_lru(target_free_bytes: u64) -> Result<u64, CoreError>;

// 5. Call Signaling FSM & SFU Control (GĐ2-GĐ3: US-017..US-029)
pub async fn get_ice_servers() -> Result<IceServersConfigDto, CoreError>;
pub async fn call_start_1to1(conv_id: String, media_kind: CallMediaKindDto, sdp_offer: String) -> Result<String, CoreError>;
pub async fn call_answer(call_id: String, sdp_answer: String) -> Result<(), CoreError>;
pub async fn call_reject(call_id: String, reason: String) -> Result<(), CoreError>;
pub async fn call_hangup(call_id: String, reason: String) -> Result<(), CoreError>;
pub async fn call_send_ice_candidate(call_id: String, candidate: IceCandidateDto) -> Result<(), CoreError>;
pub async fn call_send_ice_restart(call_id: String, sdp: String, is_answer: bool) -> Result<(), CoreError>;
pub async fn call_update_media_state(call_id: String, state: CallMediaStateDto) -> Result<(), CoreError>;
pub async fn call_upgrade_to_sfu(call_id: String, invite_user_ids: Vec<String>) -> Result<SfuJoinInfoDto, CoreError>;
pub async fn sfu_send_control(room_id: String, action: String, json_params: String) -> Result<String, CoreError>;
pub async fn sfu_update_viewport(room_id: String, visible_producer_ids: Vec<String>, is_app_minimized: bool) -> Result<(), CoreError>;

// DTO bổ sung cho nhóm Auth Config, Blocks, Invites & Group Details (HRK-G2-03)
pub struct AuthConfigDto {
    pub allow_public_signup: bool,
    pub max_attachment_bytes: u64,
    pub max_text_bytes: u32,
}

pub struct BlockedUserDto {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub blocked_at_ms: i64,
}

pub struct CreateInviteInput {
    pub invite_type: InviteTypeDto,   // DirectContact | GroupJoin
    pub conversation_id: Option<String>,
    pub max_uses: Option<u32>,
    pub expires_in_hours: u32,
}

pub struct InviteDto {
    pub code: String,
    pub invite_type: InviteTypeDto,
    pub conversation_id: Option<String>,
    pub expires_at_ms: i64,
}

pub struct ConversationDetailDto {
    pub summary: ConversationSummaryDto,
    pub members: Vec<ConversationMemberDto>,
}

// Luồng sự kiện đẩy bất đồng bộ từ `core-sdk` -> Flutter Riverpod qua StreamSink
pub enum CoreEvent {
    ConnectionStateChanged { state: ConnectionStateDto }, // CONNECTING | CONNECTED | OFFLINE | DRAINING
    ForceLoggedOut { code: CoreErrorCode, user_hint_key: String },
    ConversationUpserted { conversation: ConversationSummaryDto },
    ConversationRemoved { conversation_id: String },      // Khi bị xóa/rời nhóm lúc offline (HRK-G2-02)
    ConversationMembersChanged { conversation_id: String },
    MessageUpserted { message: MessageDto },              // Dùng cho cả tin mới lẫn tin đã chỉnh sửa (BLK-G2-03)
    MessageRevoked { conversation_id: String, server_msg_id: String },
    TimelineMarkerInserted { conversation_id: String, kind: TimelineMarkerKind }, // SYNC_GAP_EXPIRED | EPOCH_RESET
    ReadReceiptUpdated { conversation_id: String, user_id: String, last_read_seq_id: u64 },
    MediaTransferProgress { media_id: String, transferred_bytes: u64, total_bytes: u64, state: MediaTransferStateDto, local_path: Option<String> },
    CallSignalReceived { event: CallSignalEventDto },
    SfuEventReceived { room_id: String, event_type: String, json_payload: String },
    SecretStoreSaveRequested { refresh_token: Option<String> }, // Dành cho Mobile Keychain/Keystore
}
```

---

## 5. Bảng Mã Lỗi Thống Nhất Xuyên Tầng (`ErrorCode`)

Khớp chính xác **100% (17/17 mã)** với `enum ErrorCode` trong [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) §4.1:

| # | Rust `ErrorCode` | Protobuf Enum (`chat.v1.ErrorCode`) | HTTP Status & JSON `error_code` | Retryable? | `user_hint_key` & Hành Vi Bắt Buộc Ở Client |
| :---: | :--- | :--- | :--- | :---: | :--- |
| 1 | `InvalidInput` | `ERROR_CODE_INVALID_INPUT` (`1`) | `400` `"INVALID_INPUT"` | Không | `error.common.invalid_input` (hoặc `error.media.image_dimensions_exceeded` khi ảnh > 8192×8192 px). Không retry Outbox. |
| 2 | `Unauthenticated` | `ERROR_CODE_UNAUTHENTICATED` (`2`) | `401` `"UNAUTHENTICATED"` | Có *(sau refresh)* | `error.auth.unauthenticated`. `core-sdk` tự chạy 1 lần `POST /auth/refresh` trước khi báo UI. |
| 3 | `SessionRevoked` | `ERROR_CODE_SESSION_REVOKED` (`3`) | `401` `"SESSION_REVOKED"` | Không | `error.auth.session_revoked`. Ngắt WS, xóa sạch khóa phiên cục bộ, chuyển màn hình đăng nhập. |
| 4 | `SessionCompromised` | `ERROR_CODE_SESSION_COMPROMISED` (`4`) | `401` `"SESSION_COMPROMISED"` | Không | `error.auth.session_compromised`. Phát hiện reuse Refresh Token → cưỡng bức đăng xuất + cảnh báo bảo mật. |
| 5 | `Forbidden` | `ERROR_CODE_FORBIDDEN` (`5`) | `403` `"FORBIDDEN"` | Không | `error.auth.forbidden` (hoặc `error.auth.signup_disabled`). Dừng retry Outbox cho riêng tin đó (`FAILED_NO_PERMISSION`), không chặn phòng khác. |
| 6 | `NotFound` | `ERROR_CODE_NOT_FOUND` (`6`) | `404` `"NOT_FOUND"` | Không | `error.common.not_found`. |
| 7 | `Conflict` | `ERROR_CODE_CONFLICT` (`7`) | `409` `"CONFLICT"` | Không | `error.common.conflict` (vd: trùng Username/Email, `OWNER` rời phòng chưa chọn người kế nhiệm). |
| 8 | `RateLimited` | `ERROR_CODE_RATE_LIMITED` (`8`) | `429` `"RATE_LIMITED"` | **Có** | `error.common.rate_limited`. Tôn trọng `retry_after_secs` / `retry_after_ms`; giữ tin trên UI + nút "Thử lại", không ngắt WS lần đầu. |
| 9 | `PayloadTooLarge` | `ERROR_CODE_PAYLOAD_TOO_LARGE` (`9`) | `413` `"PAYLOAD_TOO_LARGE"` | Không | `error.media.payload_too_large` (tin > 16 KB hoặc tệp > 25 MB). Đánh dấu `FAILED_PAYLOAD_TOO_LARGE`. |
| 10 | `QuotaExceeded` | `ERROR_CODE_QUOTA_EXCEEDED` (`10`) | `429` `"QUOTA_EXCEEDED"` | Không *(trong ngày)* | `error.media.daily_quota_exceeded` (vượt 100 MB/ngày/user). Hiện thông báo hạn mức ngày. |
| 11 | `MediaExpired` | `ERROR_CODE_MEDIA_EXPIRED` (`11`) | `410` `"MEDIA_EXPIRED"` | Không | `error.media.expired`. Đánh dấu `media_cache.download_status='EXPIRED'`, hiện *"Tệp đã hết hạn trên máy chủ"*, không retry vô hạn. |
| 12 | `SyncGapExpired` | `ERROR_CODE_SYNC_GAP_EXPIRED` (`12`) | *(WSS Directive)* `"SYNC_GAP_EXPIRED"` | Tự động | `info.sync.gap_expired`. Giữ lịch sử cũ, chèn dấu mốc UI idempotent, kéo Snapshot cửa sổ TTL còn lại. |
| 13 | `TimelineEpochReset` | `ERROR_CODE_TIMELINE_EPOCH_RESET` (`13`) | *(WSS Directive)* `"TIMELINE_EPOCH_RESET"` | Tự động | `info.sync.epoch_reset`. Đóng nhánh `old_epoch` an toàn, chèn dấu mốc khôi phục, đặt lại `sync_state` về `(new_epoch, server_head_seq)`. |
| 14 | `UpgradeRequired` | `ERROR_CODE_UPGRADE_REQUIRED` (`14`) | `426` `"UPGRADE_REQUIRED"` | Không | `error.app.upgrade_required`. Dừng kết nối lại tự động và hiện hộp thoại cập nhật ứng dụng. |
| 15 | `RoomCapacityReached` | `ERROR_CODE_ROOM_CAPACITY_REACHED` (`15`) | `409` `"ROOM_CAPACITY_REACHED"` | Không | `error.call.room_capacity_reached` (đủ 16 người gọi nhóm SFU). |
| 16 | `ServiceUnavailable` | `ERROR_CODE_SERVICE_UNAVAILABLE` (`16`) | `503` `"SERVICE_UNAVAILABLE"` | **Có** | `error.common.service_unavailable` (server draining, Argon2id quá tải, DB/S3 tạm lỗi). Retry theo Exponential Backoff + Full Jitter. |
| 17 | `Internal` | `ERROR_CODE_INTERNAL` (`17`) | `500` `"INTERNAL"` | **Có** *(giới hạn)* | `error.common.internal`. Không bao giờ lộ chi tiết SQL/stack trace; đính kèm `request_id` để tra cứu log JSON. |
