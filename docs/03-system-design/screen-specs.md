# Đặc Tả Màn Hình, Luồng Tương Tác & 5 Trạng Thái UI Giai Đoạn 3 (`screen-specs.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)
- **Giai đoạn**: Giai đoạn 3 (`GĐ3` — Wave 0A: **`UI-D1` Platform-Adaptive UI**, **Group Call 3–16 SFU**, **Screen Share 5 OS**)
- **Vai trò sở hữu**: `agile-ui-ux` (`ui-ux-p3`)
- **Cập nhật lần cuối**: `2026-11-23`
- **Tài liệu Liên kết**:
  - [ui-ux-design-system.md](./ui-ux-design-system.md) (Semantic Tokens, Breakpoints `<720` / `720..1099` / `>=1100`, `.adaptive`, Desktop Affordances, WCAG 2.2 AA)
  - [architecture-decision-record.md](./architecture-decision-record.md) (`ADR-009`: `chat-sfu-node` `SfuRouterBackend` / `SfuMediaBackend`, `chat.videocall/screen_share` & `screen_share_events`, `UI-D1`)
  - [api-design.md](./api-design.md) (`WirePayload`, `signaling.proto`, REST `/api/v1/calls/{id}/sfu-token`, FRB v2 `call_upgrade_to_sfu`, `sfu_send_control`, `sfu_update_viewport`, `ErrorCode`)
  - [product-backlog.md](../02-product-planning/product-backlog.md) (`US-025`..`US-029`)
  - [security-audit-report.md](../05-quality-assurance/security-audit-report.md) (`SEC-G2-M01`, `SEC-G2-M02`)
  - [app_routes.dart](../../client/lib/shared/routing/app_routes.dart) & [router.dart](../../client/lib/app/router.dart)

---

## 1. Ma Trận Truy Vết Màn Hình ↔ Backlog ↔ Hợp Đồng Kỹ Thuật

| Cụm Màn Hình | Stories / Quyết định | Tuyến Đường (`AppRoutes`) | Hợp Đồng Backend / FRB / Native | Mã Lỗi & Sự Kiện Phản Hồi Chính |
| :--- | :--- | :--- | :--- | :--- |
| **1. `AdaptiveWorkspaceShell`**<br>*(1/2/3 cột + Hover/Context + `Ctrl/Cmd+K` + `Escape` + nút "Họp nhóm SFU")* | `UI-D1`, `US-025`, `SEC-G2-M01`, `SEC-G2-M02` | `/`, `/conversations/:conversationId`, `/conversations/:conversationId/details`, `/search`, `/contacts`, `/settings` | `list_conversations`, `get_messages_page`, `get_conversation_details`, `edit_message`, `revoke_message`, `search_messages_fts`, `report_abuse`, `send_media_file` | `ConnectionStateChangedEvent`, `ConversationRemovedEvent`, `PAYLOAD_TOO_LARGE`, `QUOTA_EXCEEDED`, `FORBIDDEN`, `MEDIA_EXPIRED`, `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET` |
| **2. `GroupCallPage` & `InviteThirdPartySheet`**<br>*(SFU 3–16, `SfuVideoGrid` 4/9 ô, Active Speaker, Viewport Pause, Audio-First per-stream, Make-Before-Break)* | `US-025`, `US-026`, `US-027` | `/calls/:callId` *(hỗ trợ chuyển tiếp tại chỗ từ 1-1 P2P → SFU `room_id` hoặc vào thẳng SFU Group)* | `POST /api/v1/calls/{id}/sfu-token`, `call_upgrade_to_sfu`, `sfu_send_control` (`JOIN`, `CREATE_TRANSPORT`, `CONNECT_TRANSPORT`, `PRODUCE`, `CONSUME`, `PAUSE_CONSUMER`, `RESUME_CONSUMER`, `SET_LAYERS`, `LEAVE`), `sfu_update_viewport`, `WebRtcMediaBridge` | `CallUpgradeToSfu`, `SfuEvent` (`MEDIA_READY`, `PEER_JOINED`, `PEER_LEFT`, `NEW_PRODUCER`, `PRODUCER_CLOSED`, `ACTIVE_SPEAKERS`), `ReconnectMedia` (`SFU_WORKER_RESTART` / `SERVER_DRAINING`), `AudioFirstFallback` |
| **3. `ScreenShareStage` & `ScreenShareSourceDialog`**<br>*(Windows WGC DPI %, macOS TCC Preflight, Linux PipeWire/Portal + Cancel, Android `mediaProjection` FGS, iOS ReplayKit)* | `US-028`, `US-029` | Lớp phủ/Chế độ trình chiếu bên trong `/calls/:callId` + Hộp thoại nguồn/quyền | `ScreenShareBridge` (`chat.videocall/screen_share` & `chat.videocall/screen_share_events`: `listSources`, `checkMacosScreenCaptureAccess`, `openMacosScreenCaptureSettings`, `restartApp`, `startScreenShare`, `stopScreenShare`), `WebRtcMediaBridge` (`Texture`), `CallMediaStateUpdate(screen_share_active)` | `MACOS_TCC_DENIED`, `LINUX_PORTAL_UNAVAILABLE`, `LINUX_PORTAL_CANCELED`, `ANDROID_MEDIA_PROJECTION_DENIED`, `PRODUCER_CLOSED` (`contentHint="detail"`, `5–15 fps`, `200–800 kbps`) |
| **4. Luồng Lỗi & Cưỡng bức Thoát**<br>*(`ROOM_CAPACITY_REACHED`, `PEER_KICKED < 3s`, Cửa sổ chia sẻ đóng đột ngột)* | `US-025` AC#2–3, `US-026` AC#4, `US-028` AC#4 | Modal / SnackBar / Điều hướng thu hồi về `/conversations/:id` hoặc `/` | `ERROR_CODE_ROOM_CAPACITY_REACHED` (`409`), `SfuEvent("PEER_KICKED")`, `ConversationRemovedEvent`, Native source-ended callback | `ROOM_CAPACITY_REACHED`, `PEER_KICKED`, `SCREEN_SHARE_SOURCE_CLOSED` |

---

## 2. Kiến Trúc Thông Tin & Luồng Người Dùng (Mermaid)

### 2.1. Sơ Đồ Điều Hướng Thích Ứng `AdaptiveWorkspaceShell` (`UI-D1`)

```mermaid
flowchart TB
    Start(["Đã xác thực (authSessionProvider != null)"]) --> CheckWidth{"Rộng khung nhìn?"}

    CheckWidth -->|"< 720px (Compact)"| StackList["ConversationListPage\n(1 cột gốc /)"]
    StackList -->|"Chạm hội thoại"| StackRoom["ChatRoomPage\n(/conversations/:id)"]
    StackRoom -->|"Bấm info_outline"| StackInspector["GroupDetailsPage\n(/conversations/:id/details)"]
    StackList -->|"Bấm Search / Ctrl+K"| StackSearch["FtsSearchPage (/search)"]

    CheckWidth -->|"720..1099px (Medium)"| Split2["AdaptiveWorkspaceShell (2 Pane)\n[72dp NavRail] | [320dp List] | [ChatRoom]"]
    Split2 -->|"Bấm info_outline"| ModalInspector["Overlay Side Sheet (300dp)\nNhấn Esc để đóng"]
    Split2 -->|"Ctrl/Cmd+K"| QuickSearch["FtsSearch / Quick Switcher\nNhấn Esc để đóng"]

    CheckWidth -->|"1100px+ (Expanded)"| Split3["AdaptiveWorkspaceShell (3 Pane)\n[72dp NavRail] | [320dp List] | [ChatRoom] | [300dp Inspector]"]
    Split3 -->|"Esc / nút info_outline"| ToggleInspector["Ẩn/Hiện ngăn phải GroupInspector\n(Thông tin, Thành viên RBAC, Media, Call)"]

    StackRoom -->|"Nhấn 'Họp nhóm SFU' (isGroup)"| CallRoute["GroupCallPage (/calls/:callId)"]
    Split2 -->|"Nhấn 'Họp nhóm SFU' (isGroup)"| CallRoute
    Split3 -->|"Nhấn 'Họp nhóm SFU' (isGroup)"| CallRoute
    StackRoom -->|"Nhấn Gọi 1-1 (!isGroup)"| Call11["CallPage 1-1 P2P (/calls/:callId)"]
```

### 2.2. Luồng Make-Before-Break P2P → SFU, Gọi Nhóm 3–16 & Cưỡng Bức Thoát

```mermaid
stateDiagram-v2
    [*] --> P2PActive : Đang gọi 1-1 P2P (CallPage)
    [*] --> GroupJoining : Nhấn "Họp nhóm SFU" từ phòng Group

    state "Make-Before-Break (US-026)" as MBB {
        P2PActive --> InviteSheet : Bấm "Mời thêm người"
        InviteSheet --> Upgrading : C chấp nhận -> CallUpgradeToSfu\n(Kênh P2P A<->B VẪN MỞ)
        InviteSheet --> P2PActive : C từ chối / timeout 45s\n(Toast: Tiếp tục 1-1 P2P)
        Upgrading --> P2PActive : Lỗi SFU / Đủ 16 người\n(Giữ nguyên P2P + báo lỗi)
    }

    GroupJoining --> GroupActive : sfu-token OK + JOIN -> MEDIA_READY (P95 <= 2.0s)
    GroupJoining --> CapacityError : HTTP 409 ROOM_CAPACITY_REACHED (người 17)
    Upgrading --> GroupActive : SFU MEDIA_READY -> đóng P2P (gián đoạn <= 1.5s)

    state "GroupCallPage (3-16 SFU)" as GroupActive {
        [*] --> GridMode : SfuVideoGrid (4 ô Mobile / 9 ô Desktop)
        GridMode --> StageMode : Có người bật Screen Share (NEW_PRODUCER)
        StageMode --> GridMode : Dừng share / Cửa sổ bị đóng đột ngột (PRODUCER_CLOSED)
        GridMode --> ReconnectingMedia : Nhận ReconnectMedia (SFU restart <= 5s)
        ReconnectingMedia --> GridMode : Khôi phục transport thành công
    }

    GroupActive --> KickedExit : Nhận SfuEvent PEER_KICKED (< 3s)
    KickedExit --> [*] : Đóng texture/FGS/CallKit -> Về ChatRoom + SnackBar
    CapacityError --> [*] : Giữ ở ChatRoomPage + Dialog/Banner
    GroupActive --> [*] : Người dùng bấm Hangup / Phòng <= 1 người quá 60s
```

### 2.3. Luồng Preflight & Chia Sẻ Màn Hình 5 Hệ Điều Hành (`US-028`, `US-029`)

```mermaid
flowchart TD
    ClickShare(["Bấm nút 'Chia sẻ màn hình' (hoặc phím S)"]) --> CheckOS{"Hệ điều hành?"}

    CheckOS -->|"macOS"| MacTCC{"CGPreflightScreenCaptureAccess()?"}
    MacTCC -->|"false (Chưa cấp quyền)"| MacDialog["Hiện MacosTccPreflightDialog\n• Nút 'Mở Cài đặt Hệ thống'\n• Nút 'Khởi động lại ứng dụng để áp dụng'"]
    MacTCC -->|"true"| SourcePicker["Hiện ScreenShareSourceDialog\n(Tab Màn hình / Cửa sổ)"]

    CheckOS -->|"Windows"| WinPicker["Hiện ScreenShareSourceDialog (WGC + DPI v2)\nGắn nhãn % DPI từng màn hình (150% DPI, 100% DPI)"]
    WinPicker --> StartShare

    CheckOS -->|"Linux"| LinuxSess{"Phiên Wayland hay X11?"}
    LinuxSess -->|"X11"| SourcePicker
    LinuxSess -->|"Wayland"| WaylandCheck{"Có xdg-desktop-portal\n& PipeWire?"}
    WaylandCheck -->|"Thiếu / Tắt"| LinuxMissing["Hiện LinuxPortalMissingDialog\nHướng dẫn cài pipewire + xdg-desktop-portal"]
    WaylandCheck -->|"Có"| PortalPrompt["Gọi bất đồng bộ Portal (KHÔNG treo UI)\nHiện chip chờ 'Đang chờ hộp thoại Wayland...'"]
    PortalPrompt -->|"Người dùng chọn nguồn"| StartShare
    PortalPrompt -->|"Người dùng bấm Cancel"| CleanReturn["Quay lại GroupCallPage bình thường (0 lỗi)"]

    CheckOS -->|"Android 14+"| AndroidProj["Hộp thoại OS mediaProjection\n-> startForeground(MEDIA_PROJECTION) -> getMediaProjection"]
    AndroidProj -->|"Đồng ý"| StartShare
    AndroidProj -->|"Từ chối"| CleanReturn

    CheckOS -->|"iOS"| ReplayKit["Khởi chạy ReplayKit Broadcast Picker"]
    ReplayKit --> StartShare

    SourcePicker --> StartShare["Phát luồng contentHint='detail', 5-15 fps, 200-800 kbps\nMở ScreenShareStage (InteractiveViewer + Texture)"]
    StartShare -->|"Cửa sổ nguồn bị đóng đột ngột"| AutoRevoke["Thu hồi ScreenShareStage -> về SfuVideoGrid\nBáo cả phòng, KHÔNG làm rớt cuộc gọi"]
```

---

## 3. Đặc Tả Chi Tiết 4 Cụm Màn Hình Trọng Tâm (Đủ 5 Trạng Thái UI)

---

### Cụm 1: `AdaptiveWorkspaceShell` (`ConversationList` + `ChatRoom` + `GroupInspector` + Nút "Họp nhóm SFU")

#### 3.1.1. Wireframes ASCII Theo 3 Breakpoints (`UI-D1`)

**A. Breakpoint `Compact (< 720px)` — Điều hướng Stack 1 cột:**
```text
+----------------------------------+    +----------------------------------+
| Chat & Video Call   [🔍][👥][⚙]  |    | <- [👥] Nhóm Backend GĐ3    [📹] |
| ● Trực tuyến                     |    |    12 thành viên         [🔍][ℹ] |
+----------------------------------+    +----------------------------------+
| (A) Nhóm Backend GĐ3        10:22|    |  [Họp nhóm SFU đang mở • Tham gia]|
|     Minh: Đã push PR SFU    (3)  |    +----------------------------------+
|----------------------------------|    |  [Chip: Cuộc họp 6 người • 12m]  |
| (B) Lan PM                  09:58|    |  ┌────────────────────────────┐  |
|     Ok chốt kịch bản test nhé    |    |  │ Minh: Chạy thử trên 4G ổn  │  |
|----------------------------------|    |  └────────────────────────────┘  |
| (C) Hùng Vận hành           Hôm  |    |              ┌──────────────────┐|
|     📄 report_dpi.png       qua  |    |              │ Đã nhận nhé (10h)│|
+----------------------------------+    |              └──────────────────┘|
|                              (+) |    +----------------------------------+
+----------------------------------+    | [📎] [ Nhập tin nhắn...    ] [➤] |
                                        +----------------------------------+
  Ghi chú: Nhấn [📹] ("Họp nhóm SFU") trên phòng Group; nút Gọi 1-1 giữ cho phòng !isGroup.
```

**B. Breakpoint `Expanded (>= 1100px)` — Desktop 3-Pane Master-Detail-Context (và `Medium 720..1099px` thu gọn Inspector thành Overlay):**
```text
+------+-------------------------+----------------------------------------+------------------------+
| Nav  | Hội thoại  [Ctrl+K] [+] | Nhóm Backend GĐ3  (12 thành viên)      | Thông tin nhóm    [X]  |
| 72dp |-------------------------|              [Họp nhóm SFU 📹] [🔍][ℹ] |------------------------|
|      | [🔍 Tìm nhanh (Ctrl+K)] |----------------------------------------| (Ảnh/Tên nhóm)  [Sửa]  |
| [💬] |-------------------------| [Banner: Kết nối ổn định / Offline]    | Nhóm Backend GĐ3       |
| Chat | ● Nhóm Backend GĐ3  10h |                                        | 12 thành viên • RBAC   |
|      |   Minh: Đã push PR  (3) |   ┌───────────────────────────┐        |------------------------|
| [👥] |-------------------------|   │ Minh: Kiểm tra giúp mình  │ [✎][↩] | [+ Thêm] [🔗 Mã mời]   |
| Danh |   Lan PM            09h |   │ màn hình Wayland mới nhé! │ [📋][⚑] |------------------------|
| bạ   |   Ok chốt kịch bản      |   └───────────────────────────┘        | THÀNH VIÊN (12)        |
|      |-------------------------|      ^ Hover Toolbar (>=32dp/nút)      | • Lan PM     [OWNER]   |
| [🔍] |   Hùng Vận hành     Hôm |                                        | • Minh       [ADMIN]   |
| Tìm  |   📄 report_dpi.png     |              ┌───────────────────────┐ | • Hùng       [MEMBER]⋮ |
| FTS5 |                         |              │ Đã test 150% DPI OK!  │ |------------------------|
|      |                         |              │          (đã sửa) 10h │ | MEDIA & TỆP GẦN ĐÂY    |
| [⚙]  |                         |              └───────────────────────┘ | 📄 report_dpi.png 2MB  |
| Cài  |                         |                (Chuột phải -> Menu)    | 📄 spec_sfu.pdf  4.1MB |
| đặt  |                         |----------------------------------------|------------------------|
|      | [● Trực tuyến]          | [📎] [ Nhập tin nhắn... (Enter gửi) ➤] | [🚪 Rời nhóm]          |
+------+-------------------------+----------------------------------------+------------------------+
  ^ 72dp         ^ 320dp                      ^ Expanded (>= 408dp)               ^ 300dp (Esc ẩn)
```

**C. Chi tiết Context Menu Chuột phải trên Tin nhắn (Desktop):**
```text
+------------------------------+
| ✎  Chỉnh sửa      (nếu <=24h)|  <- Chỉ hiện cho isMine && text && !revoked
| ↩  Thu hồi cho mọi người     |  <- Hiện cho isMine || ADMIN || OWNER
| 📋 Sao chép nội dung          |  <- Luôn hiện cho tin text
|------------------------------|
| ⚑  Báo cáo vi phạm           |  <- Hiện cho !isMine (mở ReportAbuseDialog)
+------------------------------+
```

#### 3.1.2. Đặc Tả Tương Tác & Kết Nối Hợp Đồng
- **Nút `"Họp nhóm SFU"` trên phòng Group (`isGroup == true`)**:
  - Giữ nguyên cặp nút Gọi thoại 1-1 (`Icons.call`) / Gọi video 1-1 (`Icons.videocam`) cho phòng `!isGroup` ([chat_room_page.dart:162-173](../../client/lib/pages/chat/chat_room_page.dart#L162-L173)).
  - Khi `widget.isGroup == true`, AppBar hiển thị nút **`Họp nhóm SFU`** (`FilledButton.tonalIcon` trên Desktop/Tablet hoặc `IconButton(Icons.video_call)` kèm label semantic trên Mobile). Nếu phòng đã có cuộc gọi SFU đang mở, nhãn đổi sang **`Tham gia họp (N)`** với nền `primaryContainer`.
  - Bấm nút gọi `groupCallController.joinOrStartGroupCall(conversationId)` → gọi `POST /api/v1/calls/{id}/sfu-token` → mở `GroupCallPage` (`/calls/:callId`). Bị vô hiệu hóa khi `conversationRemoved == true` hoặc đang offline (`ConnectionStateDto.offline`).
- **Ngăn Phải `GroupInspector` (`300dp`)**:
  - Tái sử dụng dữ liệu từ `groupDetailsProvider(conversationId)` ([group_details_controller.dart](../../client/lib/features/chat/group_details_controller.dart)) kết hợp danh sách media đã đồng bộ trong phòng và quyền `OWNER`/`ADMIN`/`MEMBER`.
  - Trên `>= 1100px` nằm inline ở cột 3; trên `720..1099px` mở bằng modal drawer từ cạnh phải; trên `< 720px` điều hướng route `/conversations/:id/details`. Phím `Escape` đóng ngay ngăn phải và trả focus về `ChatRoomPage`.
- **Tìm nhanh `Ctrl/Cmd+K`**: Focus ngay ô tìm kiếm FTS5 (`searchMessagesFts`), trả kết quả tiếng Việt `đ/Đ ↔ d` trong `<= 30ms` (Desktop) / `<= 60ms` (Mobile), bấm kết quả nhảy thẳng tới `anchorRowId` và highlight nền `tertiaryContainer`.
- **Tương thích AppSec (`SEC-G2-M01`, `SEC-G2-M02`)**:
  - `ReportAbuseDialog` gắn `conversationId` chỉ kích hoạt khi người dùng hiện tại còn là thành viên phòng; nếu Server trả `403 FORBIDDEN` (`SEC-G2-M02`), hiển thị thông báo `L10nKeys.errorForbidden` gọn nhẹ không crash.
  - Đính kèm tệp qua `sendMediaFile` kiểm tra trước `<= 25 MiB` và hiển thị lỗi rõ ràng cho `PAYLOAD_TOO_LARGE` (`SEC-G2-M01`), `QUOTA_EXCEEDED` (`100 MB/ngày`), `errorImageDimensionsExceeded` (`> 8192×8192 px`).

#### 3.1.3. Đủ 5 Trạng Thái Giao Diện Bắt Buộc (`AdaptiveWorkspaceShell`)

| Trạng thái UI | Master Pane (`ConversationList`) | Detail Pane (`ChatRoomPage`) | Context Pane (`GroupInspector`) |
| :--- | :--- | :--- | :--- |
| **1. `Loading`** | Hiển thị 6 khung skeleton cố định chiều cao `72dp` (0 giật CLS) + `CircularProgressIndicator.adaptive` ở tiêu đề đồng bộ. | Hiển thị khung chờ `CircularProgressIndicator.adaptive` ở trung tâm vùng timeline; giữ nguyên AppBar và `MessageComposerBar` ở trạng thái disabled tránh nhảy khung. | Skeleton thông tin nhóm + vòng quay tải danh sách thành viên (`groupDetailsProvider` `AsyncLoading`). |
| **2. `Empty`** | `"Chưa có cuộc trò chuyện nào."` kèm 2 CTA lớn: `"Tạo hội thoại"` (`Icons.add_comment`) và `"Nhập mã mời"`. | (a) Chưa chọn phòng trên Desktop `>=720px`: Empty state hướng dẫn chọn phòng + gợi ý phím tắt `Ctrl/Cmd+K`.<br>(b) Phòng mới chưa có tin: `"Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên."` | Khi phòng chưa có media/tệp đính kèm: hiển thị trạng thái trống cho tab Media (`"Chưa có ảnh hoặc tệp nào trong nhóm"`). |
| **3. `Populated`** | Danh sách sắp xếp theo `lastMessageAtMs`, avatar, tên phòng cắt `1` dòng, `unreadCount` dạng `tabularFigures`, chấm trạng thái trực tuyến, hỗ trợ hover/chuột phải/mũi tên bàn phím. | Timeline cuộn mượt gồm tin văn bản, media, `CallEventBubble`, `TimelineMarker` (`SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET`), hover toolbar & context menu, nút `"Họp nhóm SFU"` hoạt động. | Hiện đầy đủ thông tin phòng, nút RBAC (`Thêm thành viên`, `Tạo mã mời`, `Đổi vai trò`), danh sách thành viên, tệp đính kèm gần đây, nút `Rời nhóm` (nhắc chọn `OWNER` kế nhiệm nếu là Chủ phòng). |
| **4. `Partial / Degraded`** | Thanh trạng thái `Đang kết nối` / `Ngoại tuyến` / `Đang bảo trì (SERVER_DRAINING)` màu `secondaryContainer`/`warningContainer` — vẫn cho đọc & tìm kiếm SQLite FTS5 bình thường. | (a) Ngoại tuyến: tin mới gửi gắn nhãn `Đang gửi...` (`Outbox PENDING`), nút `"Họp nhóm SFU"` tạm mờ kèm tooltip `"Cần mạng để họp nhóm"`.<br>(b) `FAILED` retryable hiện nút `"Thử lại"`; `FAILED_NO_PERMISSION` khóa retry.<br>(c) Tệp hết TTL hiện `MEDIA_EXPIRED`.<br>(d) `conversationRemoved`: `MaterialBanner` khóa composer & khóa nút gọi nhóm. | Vẫn hiển thị danh sách thành viên cache cục bộ nếu mất mạng; các nút thay đổi quyền (`ADMIN`/`OWNER`) bị vô hiệu hóa kèm giải thích `"Cần kết nối mạng"`. |
| **5. `Error`** | `AsyncError` hiển thị thông điệp chuẩn `resolveCoreErrorMessage(error)` kèm nút `"Thử lại"`. Nếu `SESSION_REVOKED`/`SESSION_COMPROMISED` → điều hướng ngay `/login` xóa token cục bộ. | Lỗi tải trang lịch sử (`errorMessage` trên `ChatRoomState`) hiển thị banner lỗi màu `error` với nút `"Thử lại"`; lỗi gửi báo cáo/sửa/thu hồi hiển thị SnackBar không xóa nội dung đang soạn. | `AsyncError` (`403 FORBIDDEN` khi bị xóa hoặc lỗi mạng) hiển thị card lỗi kèm nút `"Thử lại"` / `"Đóng ngăn"`. |

---

### Cụm 2: `GroupCallPage` (SFU 3–16 Người, `SfuVideoGrid`, Active Speaker, Viewport Pause, `RECONNECT_MEDIA`, `Audio-First` & `InviteThirdPartySheet`)

#### 3.2.1. Wireframes ASCII (`GroupCallPage` + `InviteThirdPartySheet`)

**A. `GroupCallPage` — Mobile Portrait (`< 720px`: 4 ô/trang `2×2`):**
```text
+--------------------------------------+
| <- Họp nhóm Backend   [12/16]  05:18 |
|    [● Đang kết nối ổn định]          |
+--------------------------------------+
| ┌────────────────┐┌────────────────┐ |
| │█ ACTIVE SPKR  █││                │ |
| │█  [Video Tex] █││  (Avatar Lan)  │ |
| │█  🔊 Minh     █││  🔇 Lan [4G↓]  │ | <- Chỉ ô Lan hiện chip Audio-First!
| └────────────────┘└────────────────┘ |
| ┌────────────────┐┌────────────────┐ |
| │                ││                │ |
| │  [Video Tex]   ││  [Video Tex]   │ |
| │  🎤 Hùng       ││  🎤 Thảo (Bạn) │ |
| └────────────────┘└────────────────┘ |
|            ●  ○  ○  ○  (Trang 1 / 3) |
+--------------------------------------+
|  [🎤 Mic] [📷 Cam] [🔄] [🔊] [👥+]   |
|             [📞 Kết thúc]            |
+--------------------------------------+
```

**B. `GroupCallPage` — Desktop (`>= 720px`: 9 ô/trang `3×3`, có Sidebar Thành viên khi `>= 1100px`):**
```text
+-------------------------------------------------------------------------+----------------------+
| Họp nhóm Backend GĐ3  •  SFU 14/16  •  05:18       [Đang ghi: 0] [👥14] | Thành viên (14)  [X] |
+-------------------------------------------------------------------------+----------------------|
| [⚡ Mạng ổn định • 180p Grid / 720p Active Speaker]                      | 🔊 Minh (Đang nói)   |
+-------------------------------------------------------------------------+ 🎤 Hùng (Bạn)        |
|     ┌─────────────────┐  ┌─────────────────┐  ┌─────────────────┐       | 🔇 Lan  [Chỉ tiếng]  |
|  <  │█ 🔊 Minh       █│  │  🎤 Thảo        │  │  🎤 An          │   >   | ⏸  Nam  [Ngoài trang]|
|     │█ [Texture]     █│  │  [Texture]      │  │  [Texture]      │       | ⏸  Vy   [Ngoài trang]|
|     └─────────────────┘  └─────────────────┘  └─────────────────┘       | ...                  |
|     ┌─────────────────┐  ┌─────────────────┐  ┌─────────────────┐       |----------------------|
|     │  🔇 Lan [4G↓]   │  │  🎤 Tuấn        │  │  🎤 Bình        │       | [+ Mời thêm người]   |
|     │  (Audio-First)  │  │  [Avatar]       │  │  [Texture]      │       | *(Tổng <= 16 người)* |
|     └─────────────────┘  └─────────────────┘  └─────────────────┘       +----------------------+
|     ┌─────────────────┐  ┌─────────────────┐  ┌─────────────────┐       |
|     │  🎤 Chi         │  │  🎤 Dũng        │  │  ⏸ Trang 2..   │       |
|     │  [Texture]      │  │  [Texture]      │  │  (Đang ẩn vid)  │       |
|     └─────────────────┘  └─────────────────┘  └─────────────────┘       |
|                         Trang 1 / 2  (9 ô/trang)                        |
+-------------------------------------------------------------------------+
|   [🎤 Mic (M)]   [📷 Cam (V)]   [🖥 Chia sẻ (S)]   [🔊 Loa]   [➕ Mời]  [📞 Rời phòng]          |
+-------------------------------------------------------------------------+
```

**C. `InviteThirdPartySheet` — Make-Before-Break Nâng cấp 1-1 P2P → SFU (`US-026`):**
```text
+---------------------------------------------+
| Mời thêm vào cuộc gọi (Chuyển sang SFU) [X] |
| [ℹ Cuộc gọi 1-1 hiện tại vẫn được giữ nguyên]|
+---------------------------------------------+
| [🔍 Tìm thành viên / liên hệ...           ] |
+---------------------------------------------+
| [✓] Minh Kỹ sư (@minh)          [Trực tuyến]|
| [ ] Hùng Vận hành (@hung)       [Trực tuyến]|
| [ ] Thảo (@thao)                [Ngoại tuyến]|
+---------------------------------------------+
| Đã chọn: 1 / 14 người  (Tổng dự kiến: 3/16) |
| [ Hủy ]         [ Gửi lời mời & Nâng cấp ]  |
+---------------------------------------------+
  (Khi đang chờ C bấm nhận: hiện thanh tiến độ "Đang giữ 1-1 P2P với Lan • Đang gọi Minh (42s)...")
```

#### 3.2.2. Đặc Tả Tương Tác `SfuVideoGrid` & Tối Ưu Tài Nguyên (`US-025`, `US-026`, `US-027`)
1. **Phân trang & Thứ tự Ưu tiên Active Speaker (`SfuVideoGrid`)**:
   - Mobile (`< 720px`): **4 ô/trang** (`2×2`). Desktop (`>= 720px`): **9 ô/trang** (`3×3`).
   - Danh sách ô sắp xếp động mỗi chu kỳ `ACTIVE_SPEAKERS` (có hysteresis `1.5s` tránh nhảy ô liên tục gây rối mắt): **(1) Ô được người dùng Ghim (Pin)** → **(2) 2–4 Active Speakers** → **(3) Thành viên đang bật camera** → **(4) Thành viên chỉ bật mic/tắt cam** → **(5) Ô của chính mình** *(đặt cuối hoặc PiP tùy lựa chọn)*.
   - Ô Active Speaker hiển thị viền `3.0dp` màu `activeSpeakerRing` (`#22C55E` / `#4ADE80`) + icon `Icons.graphic_eq`.
2. **Viewport-Aware Subscription & Debounce `200–300ms` (`US-027` AC#2, #4)**:
   - Client chỉ đăng ký lớp SVC `180p` (`spatial_layer = 0`) cho các ô lưới nhỏ (và nâng lên `0..=2` / `720p` khi ô được Ghim toàn khung).
   - Mọi ô nằm ở trang khác (`index` ngoài trang hiện tại) hoặc khi ứng dụng thu nhỏ (`AppLifecycleState.background` / `isAppMinimized = true`) được gom lại sau **debounce `250ms`** (trong ngưỡng `200–300ms`) và gọi `sfu_update_viewport(roomId, visibleProducerIds, isAppMinimized)` → phát `PAUSE_CONSUMER`/`RESUME_CONSUMER`.
   - Khi một ô vừa được chuyển trang hoặc chuyển sang trạng thái tạm dừng ngoài khung nhìn, ô hiển thị **Viewport Pause Indicator** (avatar + badge `Icons.pause_circle_outline` `"Tạm dừng video để tiết kiệm băng thông"`), **0 copy frame về Dart heap**.
3. **Audio-First Độc lập Từng Luồng (`US-027` AC#3)**:
   - Nhờ `transport-cc`/GCC của `chat-sfu-node` (`SfuRouterBackend` — `ADR-009`), nếu 1 thành viên có mạng 4G yếu (`< 150 kbps` hoặc `loss > 8% trong 5s`), SFU chỉ hạ lớp SVC hoặc tạm dừng video cho **riêng luồng mạng yếu đó**, giữ nguyên video cho 7–15 người còn lại:
     - Trên ô của thành viên bị suy giảm: hiện chip màu `warningContainer` (`Icons.network_check` + `"Chỉ âm thanh"`), thay `Texture` bằng avatar sắc nét.
     - Nếu *chính thiết bị người dùng hiện tại* tụt băng thông: hiển thị thêm `CallAudioFirstBanner` trên đầu sân khấu (*"Mạng yếu — Đã tạm tắt video để giữ rõ tiếng"*).
4. **Banner `RECONNECT_MEDIA` (`US-025` AC#4)**:
   - Khi nhận khung `ReconnectMedia` (`SFU_WORKER_RESTART` hoặc `SERVER_DRAINING`), **tuyệt đối không đóng cửa sổ cuộc gọi**; hiển thị `CallReconnectingBanner` (*"Đang khôi phục kết nối media SFU..."*) ngay phía trên lưới video, giữ nguyên UI và danh sách thành viên, tự thương lượng lại phòng SFU mới trong `<= 5 giây` (tuân thủ `jitter_ms`).
5. **Make-Before-Break P2P → SFU (`InviteThirdPartySheet`, `US-026`)**:
   - Bước 1: Trong cuộc gọi 1-1 P2P, người dùng bấm `"Mời thêm"` → mở `InviteThirdPartySheet`.
   - Bước 2: Chọn thêm tối đa `14` người (tổng phòng `<= 16`), bấm gửi → gọi `call_upgrade_to_sfu(callId, inviteUserIds)` (`CallInviteThirdParty`). Giao diện hiển thị banner không chặn *"Đang giữ cuộc gọi 1-1 và chờ [Tên] tham gia..."*.
   - Bước 3: Khi C chấp nhận, Server trả `CallUpgradeToSfu(room_id, call_join_token)`. `core-sdk` + `WebRtcMediaBridge` dựng transport SFU trước khi đóng `PeerConnection` P2P cũ (gián đoạn âm thanh chuyển mạch **`<= 1.5s`**) và chuyển `CallPage` tại chỗ sang `GroupCallPage`.
   - Bước 4 (Biên): Nếu C từ chối, quá `45s`, hoặc SFU báo lỗi/đầy phòng (`ROOM_CAPACITY_REACHED`) → hiện thông báo gọn và **giữ nguyên cuộc gọi 1-1 P2P hiện tại**.

#### 3.2.3. Đủ 5 Trạng Thái Giao Diện Bắt Buộc (`GroupCallPage` & `InviteThirdPartySheet`)

| Trạng thái UI | Hành vi trên `GroupCallPage` & `InviteThirdPartySheet` |
| :--- | :--- |
| **1. `Loading`** | Đang xin `POST /api/v1/calls/{id}/sfu-token` & `JOIN`/`CREATE_TRANSPORT` SFU: hiển thị bộ khung lưới (2×2 Mobile / 3×3 Desktop) với `CircularProgressIndicator.adaptive` và chữ `"Đang kết nối phòng họp nhóm SFU..."`, thanh công cụ giữ sẵn nút `Kết thúc` (cancel ngay không bị kẹt). Trong `InviteThirdPartySheet`: hiển thị vòng quay tải danh sách thành viên/danh bạ. |
| **2. `Empty`** | Khi mới tạo phòng SFU chỉ có 1 mình người gọi (hoặc mọi người khác vừa rời, còn `<= 1` người): hiển thị card trung tâm với avatar bản thân, thông báo `"Đang chờ các thành viên khác tham gia..."`, nút `"Mời thêm người"`, và bộ đếm lùi an toàn khi phòng trống quá `60 giây` (*"Phòng không có người tham gia khác sẽ tự đóng để tiết kiệm tài nguyên"*). |
| **3. `Populated`** | 3–16 thành viên phân trang (`4` ô/trang Mobile, `9` ô/trang Desktop), rendering zero-copy `Texture(textureId)` từ `flutter_webrtc`, 2–4 Active Speakers được ưu tiên lên trang 1 với viền xanh `activeSpeakerRing` + icon sóng âm, điều khiển Mic/Cam/AudioRoute/ScreenShare/Mời thêm/Rời phòng hoạt động mượt. |
| **4. `Partial / Degraded`** | Bao gồm đủ 4 tình huống suy giảm mượt mà:<br>(a) **`RECONNECT_MEDIA` Banner**: SFU worker khởi động lại → hiện `CallReconnectingBanner` trên đỉnh sân khấu, không đóng cuộc họp, tự nối lại `<= 5s`.<br>(b) **`Audio-First` riêng lẻ từng luồng**: 1 thành viên mạng yếu chỉ mất video của riêng ô đó + chip `warningContainer`, các ô khác giữ nguyên 60fps/24fps.<br>(c) **Viewport Pause Indicator**: Các ô trang 2..N hoặc khi app nền bị `PAUSE_CONSUMER` hiện badge tạm dừng video không tốn băng thông.<br>(d) **Quyền Mic/Cam bị từ chối**: Cho phép vào nghe ở chế độ `Listen-Only` (nút Mic/Cam khóa kèm badge `"Mở cài đặt quyền"`). |
| **5. `Error`** | Lỗi khởi tạo SFU khi nâng cấp từ 1-1 P2P (`InviteThirdPartySheet`) → báo lỗi tại sheet và **bảo toàn nguyên vẹn cuộc gọi 1-1 P2P**. Các lỗi nghiêm trọng `ROOM_CAPACITY_REACHED` (người 17) và `PEER_KICKED` (`< 3s`) xử lý chi tiết tại **Cụm 4**. |

---

### Cụm 3: `ScreenShareStage` & `ScreenShareSourceDialog` (Chia Sẻ Màn Hình 5 OS — `US-028`, `US-029`)

#### 3.3.1. Wireframes ASCII (`ScreenShareSourceDialog`, `ScreenShareStage`, macOS TCC & Linux Portal)

**A. `ScreenShareSourceDialog` (Windows WGC DPI v2 / macOS / Linux X11):**
```text
+-----------------------------------------------------------------------+
| Chia sẻ màn hình hoặc cửa sổ                                      [X] |
| [ℹ Chế độ chữ sắc nét: contentHint="detail" • 5–15 fps • 200–800 kbps] |
+-----------------------------------------------------------------------+
|  [  Màn hình (2)  ]   |   Cửa sổ ứng dụng (6)                         |
+-----------------------------------------------------------------------+
|  ┌─────────────────────────────┐  ┌─────────────────────────────┐     |
|  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░ │  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░ │     |
|  │ ░   [Preview Màn hình 1]  ░ │  │ ░   [Preview Màn hình 2]  ░ │     |
|  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░ │  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░ │     |
|  │ Màn hình 1 (Chính) [150% DPI]│  │ Màn hình 2 (Phụ)   [100% DPI]│     |
|  │ 2560 × 1440 px              │  │ 1920 × 1080 px              │     |
|  └─────────────────────────────┘  └─────────────────────────────┘     |
+-----------------------------------------------------------------------+
|  [x] Tối ưu độ nét văn bản (khuyên dùng cho IDE / Tài liệu / Slide)   |
|                                        [ Hủy ]   [ Bắt đầu chia sẻ ]  |
+-----------------------------------------------------------------------+
  Ghi chú Windows (US-028 AC#2): Huy hiệu [150% DPI] / [100% DPI] dùng `tabularFigures` để phân biệt
  rõ các màn hình tỷ lệ khác nhau dưới Per-Monitor DPI Awareness v2, không bị cắt góc/lệch chuột.
```

**B. `ScreenShareStage` (Trình Phát Chia Sẻ Màn Hình Chữ Sắc Nét — `InteractiveViewer` + `Texture`):**
```text
+------------------------------------------------------------------------------+
| [🖥 Minh đang chia sẻ: Visual Studio Code (main.rs)]  [100%] [-] [+] [Vừa] | [Lưới] |
+---------------------------------------------------------+--------------------+
|                                                         | NGƯỜI NÓI (3/14)   |
|  ┌───────────────────────────────────────────────────┐  | ┌────────────────┐ |
|  │ // InteractiveViewer (minScale: 1.0, maxScale: 4) │  | │█ 🔊 Minh      █│ |
|  │ // bọc zero-copy Texture(textureId: screenTexId)  │  | │█ [Texture]    █│ |
|  │ fn handle_sfu_upgrade() -> Result<(), AppError> { │  | └────────────────┘ |
|  │     // Chữ sắc nét contentHint="detail"           │  | ┌────────────────┐ |
|  │     ...                                           │  | │  🎤 Thảo      │ |
|  │                                                   │  | │  [Texture]    │ |
|  └───────────────────────────────────────────────────┘  | └────────────────┘ |
|  [Bạn có thể cuộn/nhéo để phóng to chi tiết mã nguồn]   | ┌────────────────┐ |
|                                                         | │  🔇 Lan [4G↓] │ |
+---------------------------------------------------------+ └────────────────┘ |
|  [🎤 Mic]  [📷 Cam]  [🖥 Đang xem chia sẻ]  [🔊 Loa]  [📞 Rời phòng]         |
+------------------------------------------------------------------------------+
  (Khi CHÍNH BẠN đang chia sẻ: thanh điều khiển nổi màu `screenShareAccent`
   "Bạn đang chia sẻ: Màn hình 1 (150% DPI) • 12 fps • 420 kbps   [⏹ Dừng chia sẻ]")
```

**C. Hộp thoại Preflight Quyền macOS TCC (`MacosTccPreflightDialog`, `US-028` AC#3):**
```text
+-------------------------------------------------------+
| Cần cấp quyền Quay Màn Hình trên macOS            [X] |
+-------------------------------------------------------+
|  [🛡 Biểu tượng Privacy / Screen Recording]            |
|                                                       |
|  macOS yêu cầu bạn cho phép ứng dụng "Chat & Video    |
|  Call" quyền Screen Recording (TCC) để chia sẻ cửa    |
|  sổ hoặc nội dung màn hình (tránh chia sẻ nền trống). |
|                                                       |
|  Hướng dẫn 2 bước:                                    |
|  1. Nhấn "Mở Cài đặt Hệ thống" và bật công tắc cho    |
|     ứng dụng tại mục Privacy & Security > Screen Rec. |
|  2. Nhấn "Khởi động lại ứng dụng để áp dụng" sau khi  |
|     macOS xác nhận thay đổi quyền.                    |
|                                                       |
|  [ Để sau ]                                           |
|  [ Mở Cài đặt Hệ thống ]                              |
|  [ Khởi động lại ứng dụng để áp dụng ]                |
+-------------------------------------------------------+
```

**D. Thông báo Lỗi Thiếu Portal/PipeWire trên Linux Wayland (`LinuxPortalMissingDialog`, `US-029` AC#4):**
```text
+-------------------------------------------------------+
| Không thể chia sẻ màn hình trên phiên Linux Wayland   |
+-------------------------------------------------------+
|  [⚠] Hệ thống phát hiện phiên Wayland nhưng thiếu     |
|  dịch vụ `xdg-desktop-portal` hoặc `PipeWire` đang    |
|  không hoạt động.                                     |
|                                                       |
|  Cách khắc phục trên Ubuntu / Debian:                 |
|  ┌─────────────────────────────────────────────────┐  |
|  │ sudo apt install pipewire xdg-desktop-portal \  │  |
|  │   xdg-desktop-portal-gtk                        │  |
|  │ systemctl --user enable --now pipewire          │  │
|  └─────────────────────────────────────────────────┘  |
|  [📋 Sao chép lệnh]                        [ Đóng ]   |
+-------------------------------------------------------+
```

#### 3.3.2. Đặc Tả Tương Tác Đa Hệ Điều Hành (`US-028`, `US-029`)
1. **Windows (WGC + Per-Monitor DPI v2)**:
   - Mở `ScreenShareSourceDialog` liệt kê đầy đủ màn hình và cửa sổ qua WGC, gắn nhãn `% DPI` (`100%`, `125%`, `150%`, `200%`) cạnh độ phân giải logic/vật lý.
   - Luồng gửi cấu hình `contentHint="detail"`, tốc độ khung hình động `5–15 fps`, băng thông mục tiêu `200–800 kbps` khi nội dung tĩnh, giữ chữ code/tài liệu sắc nét không nhòe.
2. **macOS (TCC Preflight — `CGPreflightScreenCaptureAccess`)**:
   - Trước khi mở chọn nguồn, gọi `ScreenShareBridge.checkMacosScreenCaptureAccess()`. Nếu `false`, **tuyệt đối không** khởi tạo luồng chụp màn hình trống mà mở `MacosTccPreflightDialog` gồm đúng 2 nút hành động bắt buộc: **`"Mở Cài đặt Hệ thống"`** (mở thẳng System Settings > Privacy & Security > Screen Recording) và **`"Khởi động lại ứng dụng để áp dụng"`** (gọi thoát sạch & relaunch bundle sau khi user cấp quyền).
3. **Ubuntu / Debian Linux (Wayland `xdg-desktop-portal` qua GIO `GDBus` + PipeWire & X11 Fallback)**:
   - Trên phiên **Wayland**: **không** dùng `ScreenShareSourceDialog` tự vẽ nội bộ mà gọi bất đồng bộ `xdg-desktop-portal` ScreenCast qua GIO `GDBus` + PipeWire (không đóng gói cứng `libpipewire` trong AppImage, Main UI Thread hoàn toàn không treo, hiện chip trạng thái có thể hủy).
     - Nếu người dùng bấm **Cancel** trên hộp thoại Portal Wayland → dọn sạch phiên chọn nguồn, quay về `GroupCallPage` bình thường ngay lập tức (`0` lỗi giả, `0` treo spinner).
     - Nếu thiếu `xdg-desktop-portal` hoặc PipeWire tắt → bắt lỗi có cấu trúc và mở `LinuxPortalMissingDialog` hướng dẫn rõ gói cần cài (`0` crash).
   - Trên phiên **X11**: mở `ScreenShareSourceDialog` liệt kê màn hình/cửa sổ X11 sạch sẽ.
4. **Android 14+ (`mediaProjection` FGS) & iOS (`ReplayKit`)**:
   - Android 14+ kích hoạt đúng trình tự: hộp thoại hệ thống `MediaProjection` → cấp quyền → Kotlin Service gọi `startForeground` với `FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION` → mở `MediaProjection` (`0 SecurityException`). Hiện banner nhỏ `"Đang chia sẻ màn hình thiết bị"` kèm nút dừng nhanh.
   - iOS mở `RPSystemBroadcastPickerView` (ReplayKit) cho broadcast toàn hệ thống hoặc chia sẻ nội dung trong app.
5. **Trình xem `ScreenShareStage` (`InteractiveViewer` + `Texture`)**:
   - Dùng `InteractiveViewer(minScale: 1.0, maxScale: 4.0, panEnabled: true, scaleEnabled: true)` bọc `AspectRatio` chứa zero-copy `Texture(textureId: screenShareTextureId)`.
   - Người dùng Desktop có thanh zoom (`-`, `100%`, `+`, `Vừa khung`) và nút chuyển sang `SfuVideoGrid` tạm thời nếu muốn xem tất cả khuôn mặt mà không tắt luồng nhận khi vẫn ở Stage.

#### 3.3.3. Đủ 5 Trạng Thái Giao Diện Bắt Buộc (`ScreenShareStage` & `ScreenShareSourceDialog`)

| Trạng thái UI | Hành vi trên `ScreenShareSourceDialog` & `ScreenShareStage` |
| :--- | :--- |
| **1. `Loading`** | • **Dialog chọn nguồn**: Skeleton 4 thẻ màn hình/cửa sổ + `CircularProgressIndicator.adaptive` trong lúc native WGC/X11 chụp thumbnail đầu.<br>• **Wayland / Android**: Thanh trạng thái không chặn UI *"Đang chờ hệ thống cho phép chọn màn hình..."*.<br>• **Stage người xem**: Khung sân khấu tối `#0F1419` với spinner `"Đang tải khung hình chia sẻ..."` cho tới khi `firstFrameRendered`. |
| **2. `Empty`** | • **Dialog chọn nguồn**: Nếu tab `"Cửa sổ ứng dụng"` chưa có cửa sổ mở (tất cả thu nhỏ) → hiện `"Không có cửa sổ nào đang mở. Bạn có thể chọn tab Màn hình hoặc bấm Làm mới."` + nút `Làm mới`.<br>• **Stage**: Khi không có ai chia sẻ màn hình, `ScreenShareStage` tự thu gọn trả 100% không gian cho `SfuVideoGrid`. |
| **3. `Populated`** | • **Dialog chọn nguồn**: Đầy đủ danh sách màn hình (kèm nhãn `% DPI` trên Windows) và cửa sổ với thumbnail + tooltip tên đầy đủ.<br>• **Stage**: Render `Texture` sắc nét qua `InteractiveViewer`, thanh zoom `1.0x–4.0x`, tên người trình chiếu & nguồn chia sẻ, dải 3–4 Active Speakers bên cạnh/bên dưới. |
| **4. `Partial / Degraded`** | • **Mạng suy giảm (`US-028`)**: Hạ tốc độ khung hình xuống `5 fps` nhưng giữ độ phân giải đọc chữ, hiện nhãn nhẹ `"Mạng chậm • 5 fps"` ở góc thanh tiêu đề Stage.<br>• **Người xem dùng `Audio-First`**: Nếu máy người xem quá yếu không gánh nổi video camera + screen share, ưu tiên giữ luồng Screen Share + Audio và tạm dừng các camera phụ (`PAUSE_CONSUMER`).<br>• **Wayland Cancel**: Bấm Cancel trên Portal Wayland quay về trạng thái cuộc họp bình thường ngay lập tức không giữ spinner. |
| **5. `Error`** | • **macOS thiếu quyền TCC**: Hiện `MacosTccPreflightDialog` với nút `"Mở Cài đặt Hệ thống"` + `"Khởi động lại ứng dụng để áp dụng"`.<br>• **Linux thiếu Portal/PipeWire**: Hiện `LinuxPortalMissingDialog` kèm lệnh cài `pipewire` & `xdg-desktop-portal`.<br>• **Android từ chối `mediaProjection`**: Hiện `SnackBar` `"Đã hủy quyền chia sẻ màn hình"`, giữ cuộc họp bình thường.<br>• **Cửa sổ nguồn đóng đột ngột**: Chuyển qua quy trình thu hồi sạch ở **Cụm 4**. |

---

### Cụm 4: Trạng Thái Lỗi & Cưỡng Bức Thoát (`ROOM_CAPACITY_REACHED`, `PEER_KICKED`, Cửa Sổ Chia Sẻ Đóng Đột Ngột)

#### 3.4.1. Wireframes ASCII 3 Kịch Bản Bắt Buộc

**A. `ROOM_CAPACITY_REACHED` (Người thứ 17 vào phòng SFU đã đủ 16 người — `US-025` AC#2):**
```text
+---------------------------------------------------+
| Phòng họp đã đạt giới hạn tối đa (16/16)      [X] |
+---------------------------------------------------+
|  [👥!]                                            |
|  Phòng gọi nhóm này đã đủ 16 thành viên đang      |
|  tham gia (ngưỡng tối ưu chất lượng SFU).         |
|                                                   |
|  Bạn vẫn có thể theo dõi và nhắn tin trực tiếp    |
|  trong phòng chat nhóm trong khi chờ chỗ trống.   |
|                                                   |
|  [ Thử tham gia lại ]       [ Quay lại phòng chat ]|
+---------------------------------------------------+
  *(Nếu lỗi xảy ra khi đang ở 1-1 P2P bấm nâng cấp SFU: đóng modal và GIỮ NGUYÊN 1-1 P2P!)*
```

**B. `PEER_KICKED` (Bị `ADMIN`/`OWNER` xóa khỏi nhóm khi đang họp SFU — `< 3s` về phòng chat + SnackBar — `US-025` AC#3):**
```text
  [GroupCallPage đang họp]
       │
       │ SfuEvent(PEER_KICKED) / ConversationRemovedEvent (< 3s)
       ▼
  (Ngắt transport SFU + giải phóng Texture/Mic/Cam/CallKit/Android FGS + khóa reconnect)
       │
       ▼
+-----------------------------------------------------------+
| <- Nhóm Backend GĐ3                                       |
+-----------------------------------------------------------+
| [⚠ Bạn không còn là thành viên của cuộc trò chuyện này.  ] |
|                                                [Quay lại] |
+-----------------------------------------------------------+
| ... lịch sử tin nhắn đã tải trước đó (chỉ đọc) ...        |
|                                                           |
| ┌───────────────────────────────────────────────────────┐ |
| │ ⓘ Bạn đã bị xóa khỏi nhóm nên cuộc họp đã kết thúc.   │ | <- SnackBar (5s)
| └───────────────────────────────────────────────────────┘ |
| [📎 (khóa)] [ Bạn không thể gửi tin nhắn... (khóa) ] [➤] |
+-----------------------------------------------------------+
```

**C. Cửa Sổ Đang Chia Sẻ Bị Đóng Đột Ngột (`US-028` AC#4 — Tự thu hồi Stage không rớt cuộc họp):**
```text
  [ScreenShareStage đang chia sẻ cửa sổ VS Code]
       │
       │ Người trình chiếu bấm [X] đóng VS Code -> Native WGC/TCC/PipeWire báo SourceEnded
       ▼
  (1) Dừng local screen share track + hủy screenShareTextureId + gửi PRODUCER_CLOSED
  (2) Thu hồi ScreenShareStage -> chuyển mượt 180ms về SfuVideoGrid
  (3) Âm thanh & Camera của toàn bộ 3-16 người VẪN CHẠY LIÊN TỤC (0 rớt cuộc họp!)
       │
       ▼
+-----------------------------------------------------------------------+
| Họp nhóm Backend GĐ3 • SFU 6/16 • 14:02                               |
+-----------------------------------------------------------------------+
|  ┌─────────────────────────────────────────────────────────────────┐  |
|  │ ⓘ Cửa sổ đang chia sẻ đã đóng — đã tự động dừng chia sẻ màn hình│  | <- Toast/Banner 4s
|  └─────────────────────────────────────────────────────────────────┘  |
|  [Lưới SfuVideoGrid tiếp tục hoạt động bình thường với âm thanh/video]|
+-----------------------------------------------------------------------+
```

#### 3.4.2. Đặc Tả Hành Vi & Thời Gian Phản Hồi Bắt Buộc
1. **`ROOM_CAPACITY_REACHED` (`409` / `ERROR_CODE_ROOM_CAPACITY_REACHED`)**:
   - Người thứ 17 nhận ngay `CoreError(code: CoreErrorCode.roomCapacityReached, userHintKey: L10nKeys.errorRoomCapacityReached)`.
   - Nếu đang vào từ `ChatRoomPage`: hiện `AlertDialog.adaptive` thông báo đủ `16` người, không mở màn hình `GroupCallPage` rỗng, không ảnh hưởng 16 người đang họp.
   - Nếu xảy ra khi gọi `call_upgrade_to_sfu` từ cuộc gọi 1-1 P2P: giữ nguyên cuộc gọi 1-1 P2P hiện có và chỉ báo lỗi trong `InviteThirdPartySheet`.
2. **`PEER_KICKED` (`SfuEvent` `event_type == "PEER_KICKED"` / `ConversationRemovedEvent`)**:
   - Bắt buộc hoàn tất dọn dẹp phiên (`disposeSession`, tắt mic/cam/screen-share textures, `callKit.endCall`, `androidCall.stopCallForegroundService`, gọi `LEAVE` nếu còn socket) và điều hướng về phòng chat hoặc `ConversationListPage` trong **`< 3 giây`** (đạt `US-025` AC#3).
   - **Khóa cứng Reconnect**: Cờ `_kickedFromRoom = true` ngăn tuyệt đối vòng lặp `RECONNECT_MEDIA` hoặc nút `"Thử lại"` gọi lại `POST /sfu-token` (máy chủ cũng từ chối `403 FORBIDDEN`).
   - Hiển thị `SnackBar` rõ ràng ngay sau khi hạ cánh về phòng chat (`"Bạn đã bị xóa khỏi nhóm nên cuộc họp đã kết thúc."`) và kích hoạt trạng thái `conversationRemoved: true` (`MaterialBanner` + khóa composer & khóa nút `"Họp nhóm SFU"`).
3. **Cửa Sổ Đang Chia Sẻ Bị Đóng Đột Ngột (`ScreenShareSourceClosed` / `PRODUCER_CLOSED`)**:
   - Native capture bridge (WGC `GraphicsCaptureItem.Closed`, macOS `SCStreamDelegate.didStopWithError`, Linux PipeWire stream closed, Android `MediaProjection.Callback.onStop`) phát sự kiện `source_closed` về `ScreenShareBridge`.
   - `GroupCallController` hủy duy nhất screen share track & `screenShareTextureId`, phát `CallMediaStateUpdate(screen_share_active: false)` và `PRODUCER_CLOSED`.
   - Cả người trình chiếu lẫn mọi người xem tự động thu hồi `ScreenShareStage`, trả về bố cục `SfuVideoGrid`, hiển thị banner/toast thông báo trung tính 4 giây, **tuyệt đối không ngắt `PeerConnection`/SFU transport của micro và camera**.

#### 3.4.3. Đủ 5 Trạng Thái Giao Diện Bắt Buộc (Cụm Lỗi & Cưỡng Bức Thoát)

| Trạng thái UI | Hành vi trong Cụm Lỗi, Từ chối & Cưỡng bức Thoát |
| :--- | :--- |
| **1. `Loading`** | • **Trước khi bị từ chối `ROOM_CAPACITY_REACHED`**: Hiển thị trạng thái đang kiểm tra phòng trong nút/overlay `"Đang xin vào phòng họp..."` (chống bấm đúp *double-submit* vào nút `"Họp nhóm SFU"`).<br>• **Đang thực thi thoát `PEER_KICKED` (`< 3s`)**: Hiển thị overlay ngắn `"Đang ngắt kết nối và thu hồi quyền..."` trong lúc giải phóng native texture/FGS trước khi `pop()`.<br>• **Đang thu hồi Stage**: Chuyển mượt `180ms` (hoặc `0ms` nếu `disableAnimations`) thu hồi `ScreenShareStage`. |
| **2. `Empty`** | • Sau khi cửa sổ chia sẻ đóng đột ngột, danh sách `activeScreenShares` trở về rỗng (`empty`) → giao diện `ScreenShareStage` biến mất sạch, nhường 100% khung nhìn cho `SfuVideoGrid` mà không để lại khung đen trống rỗng. |
| **3. `Populated`** | • Trạng thái ổn định sau xử lý lỗi: (a) Người dùng ở lại `ChatRoomPage` đọc lịch sử tin nhắn đã đồng bộ cùng banner `conversationRemoved` và `SnackBar` thông báo; hoặc (b) Cuộc gọi nhóm tiếp tục chạy đầy đủ các ô video `SfuVideoGrid` sau khi stage chia sẻ đóng. |
| **4. `Partial / Degraded`** | • **Cửa sổ chia sẻ đóng đột ngột**: Chỉ mất duy nhất kênh screen share (degraded từ *Video + ScreenShare* → *Video + Audio*), 100% âm thanh và camera trong cuộc họp vẫn thông suốt.<br>• **Đầy 16 người lúc nâng cấp 1-1 P2P**: Thất bại nâng cấp SFU nhưng giữ nguyên 100% cuộc gọi 1-1 P2P đang chạy. |
| **5. `Error`** | • **`ROOM_CAPACITY_REACHED` (`409`)**: Hiển thị hộp thoại/banner thân thiện đúng mã lỗi (`L10nKeys.errorRoomCapacityReached`), không retry tự động.<br>• **`PEER_KICKED` (`403` / `PEER_KICKED`)**: Đẩy về phòng chat `< 3s`, gắn `SnackBar`, khóa hoàn toàn mọi thử kết nối lại SFU.<br>• **Lỗi quyền / OS bất ngờ khi kết thúc nguồn share**: Đóng nguồn chia sẻ sạch, ghi log Zero-PII (không lộ tên cửa sổ hay thông tin nhạy cảm vào log hệ thống), giữ cuộc gọi chính an toàn. |

---

## 4. Đề Xuất Mở Rộng `L10nKeys` Cho Giai Đoạn 3 (`WP-27b`)

`L10nKeys.errorRoomCapacityReached` (`error.call.room_capacity_reached`) đã tồn tại sẵn trong [l10n_keys.dart](../../client/lib/shared/l10n/l10n_keys.dart#L27). Nhóm triển khai `WP-27b` bổ sung các khóa sau vào `l10n_keys.dart` & `l10n_phase3_messages.dart` (song ngữ VI + EN):

| Khóa Đề xuất (`L10nKeys`) | Chuỗi Tiếng Việt (`vi`) | Chuỗi Tiếng Anh (`en`) |
| :--- | :--- | :--- |
| `callGroupStartSfu` | `Họp nhóm SFU` | `Group SFU Call` |
| `callGroupJoinActive` | `Tham gia họp ({count})` | `Join Call ({count})` |
| `callGroupInviteMore` | `Mời thêm người` | `Invite people` |
| `callGroupUpgradingToSfu` | `Đang giữ cuộc gọi 1-1 và mời thêm thành viên...` | `Keeping 1-1 call while upgrading to group SFU...` |
| `callGroupUpgradeFallbackP2p` | `Không thể nâng cấp SFU — tiếp tục cuộc gọi 1-1.` | `Could not upgrade to SFU — continuing 1-1 call.` |
| `callGroupEmptyWaiting` | `Đang chờ thành viên khác tham gia...` | `Waiting for other participants...` |
| `callGroupSfuReconnecting` | `Đang khôi phục kết nối media SFU...` | `Reconnecting SFU media...` |
| `callGroupViewportPaused` | `Tạm dừng video ngoài trang` | `Video paused off-page` |
| `callGroupStreamAudioFirst` | `Mạng yếu — Chỉ âm thanh` | `Weak network — Audio only` |
| `callGroupPeerKickedNotice` | `Bạn đã bị xóa khỏi nhóm nên cuộc họp đã kết thúc.` | `You were removed from the group; the call has ended.` |
| `screenShareActionStart` | `Chia sẻ màn hình` | `Share screen` |
| `screenShareActionStop` | `Dừng chia sẻ` | `Stop sharing` |
| `screenShareSourceTitle` | `Chọn màn hình hoặc cửa sổ` | `Select display or window` |
| `screenShareWindowClosedNotice` | `Cửa sổ đang chia sẻ đã đóng — đã dừng chia sẻ màn hình.` | `Shared window was closed — screen sharing stopped.` |
| `screenShareMacosTccTitle` | `Cần cấp quyền Quay Màn Hình trên macOS` | `macOS Screen Recording Permission Required` |
| `screenShareMacosTccOpenSettings` | `Mở Cài đặt Hệ thống` | `Open System Settings` |
| `screenShareMacosTccRestartApp` | `Khởi động lại ứng dụng để áp dụng` | `Restart app to apply` |
| `screenShareLinuxPortalMissingTitle` | `Thiếu dịch vụ chia sẻ màn hình Wayland` | `Wayland Screen Share Service Unavailable` |
| `screenShareLinuxPortalMissingBody` | `Không tìm thấy xdg-desktop-portal hoặc PipeWire. Hãy cài đặt và bật dịch vụ trên hệ thống.` | `xdg-desktop-portal or PipeWire was not found. Please install and start the system service.` |
| `workspaceEmptySelectPrompt` | `Chọn một cuộc trò chuyện hoặc nhấn Ctrl/Cmd+K để tìm kiếm.` | `Select a conversation or press Ctrl/Cmd+K to search.` |

---

## 5. Danh Mục Tự Kiểm Tra Tuân Thủ UI/UX & A11y (DoD cho `WP-27a`, `WP-27b`, `WP-30`, `WP-31`)

- [ ] **Breakpoints**: Kiểm thử Widget Test tại 3 độ rộng thực tế (`390×844` Compact, `900×700` Medium 2-pane, `1280×800` Expanded 3-pane) xác nhận 0 lỗi `RenderFlex overflow` và số ô SFU Grid đổi đúng **`4` ô/trang (`< 720px`)** ↔ **`9` ô/trang (`>= 720px`)**.
- [ ] **Platform-Adaptive Controls**: Xác minh sử dụng `.adaptive` (`Switch.adaptive`, `CircularProgressIndicator.adaptive`, `AlertDialog.adaptive`) và **0 package UI mới** trong `client/pubspec.yaml`.
- [ ] **Desktop Affordances**: Xác minh Hover Toolbar + Right-Click Context Menu (`Chỉnh sửa / Thu hồi / Sao chép / Báo cáo`), Focus Ring khi bấm `Tab`, phím tắt `Ctrl/Cmd+K` và `Escape`.
- [ ] **WCAG 2.2 AA & Hit Targets**: Tương phản chữ `>= 4.5:1`, viền Active Speaker/Focus Ring `>= 3.0:1`, hit target Mobile `>= 48×48dp` & Desktop `>= 32×32dp`, đủ `Semantics` labels cho nút gọi nhóm, chia sẻ màn hình, ô Active Speaker, Viewport Pause và banner `Audio-First`/`RECONNECT_MEDIA`.
- [ ] **5 Trạng thái UI & Lỗi Bắt buộc**: Xác minh đủ `Loading`, `Empty`, `Populated`, `Partial / Degraded`, `Error` trên cả 4 cụm màn hình; kiểm chứng macOS TCC dialog (đủ 2 nút), Linux Portal missing + Cancel, Windows DPI `%`, `ROOM_CAPACITY_REACHED`, `PEER_KICKED < 3s` và đóng cửa sổ chia sẻ đột ngột không rớt cuộc gọi.
- [ ] **Kỷ luật FSD & Coding Standards**: Toàn bộ tệp Dart production `<= 400` dòng, hàm `<= 60` dòng, tuân thủ FSD 6 tầng, `dart format -l 100`, `flutter analyze --fatal-infos --fatal-warnings`, và `check-dependency-policy.{ps1,sh}` đạt `0` vi phạm.
