# Đặc Tả Màn Hình, Luồng Tương Tác & 5 Trạng Thái UI Giai Đoạn 3 & 4 (`screen-specs.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)
- **Giai đoạn**: Giai đoạn 3 (`GĐ3`: **`UI-D1` Platform-Adaptive UI**, **Group Call 3–16 SFU**, **Screen Share 5 OS**), Giai đoạn 4 (`GĐ4`: **E2EE/SFrame**, **Encrypted SQLite/Backup/QR LAN Transfer**, **Low Storage `< 50 MB`**, **Telemetry Opt-in & QUIC/Geo-Region**) & **Wave 5 End-to-End Screen Redesign**
- **Vai trò sở hữu**: `agile-ui-ux` (`ui-ux-p3`, `ui-ux-p4`, `ui-ux-lead`)
- **Cập nhật lần cuối**: `2026-11-25`
- **Tài liệu Liên kết**:
  - [ui-ux-design-system.md](./ui-ux-design-system.md) (Semantic Tokens GĐ3–GĐ4, Breakpoints `<720` / `720..1099` / `>=1100`, `.adaptive`, Desktop Affordances, WCAG 2.2 AA)
  - [architecture-decision-record.md](./architecture-decision-record.md) (`ADR-009`: `chat-sfu-node`, `UI-D1`; `ADR-010`: Pure-Rust Encrypting SQLite VFS `encrypted_vfs.rs`, X3DH/DR/Sender Keys/SFrame/iOS NSE Spool, `quinn` QUIC/Smart Heartbeat, `ClusterBroker`, Geo-SFU/TURN)
  - [api-design.md](./api-design.md) (`WirePayload`, `signaling.proto` gồm lệnh 10 `CLOSE_PRODUCER`, REST E2EE/Telemetry/Geo-Region, FRB v2 GĐ3–GĐ4, `ErrorCode`)
  - [product-backlog.md](../02-product-planning/product-backlog.md) (`US-025`..`US-033`, `US-043`..`US-045`)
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

---

## 6. Đặc Tả Màn Hình, Luồng Tương Tác & 5 Trạng Thái UI Giai Đoạn 4 (`GĐ4`)

Phần này mở rộng trực tiếp các Cụm 1–4 của GĐ3 cho **4 Cụm Màn Hình Giai Đoạn 4 (Cụm 5 → Cụm 8)**, bám sát hợp đồng `ADR-010`, `api-design.md` GĐ4, `database-design.md` (PG18 migration `000004` + SQLite `v2` Encrypting VFS) và hệ thống token tại [ui-ux-design-system.md](./ui-ux-design-system.md) §8.

### 6.1. Ma Trận Truy Vết Màn Hình GĐ4 ↔ Backlog ↔ Hợp Đồng Kỹ Thuật

| Cụm Màn Hình GĐ4 | Stories / Nợ GĐ3 | Tuyến Đường (`AppRoutes`) | Hợp Đồng Backend / FRB v2 / Native | Mã Lỗi & Sự Kiện Phản Hồi Chính |
| :--- | :--- | :--- | :--- | :--- |
| **Cụm 5. E2EE Chat, SFU SFrame, Safety Number 60 Số, Key Change & Desync** | `US-033`, `CLOSE_PRODUCER` | `/conversations/:conversationId`, `/conversations/:conversationId/details`, `/conversations/:conversationId/security`, `/calls/:callId` | `PUT /api/v1/e2ee/keys/prekey-bundle`, `GET /api/v1/e2ee/users/{id}/prekey-bundle`, `POST /api/v1/e2ee/conversations/{id}/sender-keys`; FRB: `enable_conversation_e2ee`, `get_safety_number`, `mark_safety_number_verified`, `accept_peer_key_change`, `request_e2ee_resync`, `ingest_ios_nse_spool`, `sfu_close_producer` | `E2eeKeyChangedEvent`, `E2eeDesyncEvent`, `E2eeSessionResyncedEvent`, `SFrameKeyRotatedEvent`, `PRODUCER_CLOSED`, `E2EE_PREKEY_EXHAUSTED`, `E2EE_DECRYPT_FAILED` |
| **Cụm 6. Encrypted SQLite Unlock, Backup Mã Hóa & Chuyển Lịch Sử LAN/P2P Qua QR** | `US-032` | `/settings/storage-security`, `/settings/lan-transfer` *(hỗ trợ modal sheet/wizard trên Desktop)* | FRB: `get_encrypted_db_status`, `migrate_db_encrypt_in_place`, `unlock_encrypted_db`, `export_encrypted_backup`, `import_encrypted_backup`, `start_lan_transfer_sender`, `connect_lan_transfer_receiver`, `resume_lan_transfer`, `cancel_and_rollback_lan_transfer` | `DbMigrationProgressEvent`, `TransferProgressEvent`, `TransferInterruptedEvent` *(mốc `60%`)*, `KEYCHAIN_LOCKED`, `BACKUP_INVALID_PASSPHRASE`, `LAN_SAS_MISMATCH`, `LAN_TRANSFER_INTERRUPTED` |
| **Cụm 7. Cảnh Báo Dung Lượng Thấp `< 50 MB` & Dọn Nhanh Bộ Đệm Media** | `US-031` AC#3 | Banner toàn cục tại `AdaptiveWorkspaceShell` / `ConversationListPage` / `ChatRoomPage` + thẻ chi tiết trong `/settings/storage-security` | FRB: `get_storage_health`, `evict_media_cache_lru`; sự kiện `StoragePressureEvent(free_bytes, reclaimable_media_bytes, auto_evicted_bytes)` | `LOW_STORAGE_CRITICAL` (`< 50 MB`), `StorageEvictionCompletedEvent`, `STORAGE_WRITE_FAILED` |
| **Cụm 8. Opt-in Remote Telemetry Zero-PII & Chỉ Báo Truyền Tải QUIC / Geo-Region** | `US-043`, `US-044`, `US-045` | `/settings` (mục Telemetry & Chẩn đoán), pill siêu gọn trên thanh trạng thái kết nối & `GroupCallAppBar` | `POST /api/v1/telemetry/client-events`, `GET /api/v1/calls/ice-servers?region=`, `POST /api/v1/calls/{id}/sfu-token?region=`; `ClientHello.capabilities` (`"E2EE_V1"`, `"QUIC_WEBTRANSPORT"`, `"SMART_HEARTBEAT"`); FRB: `set_telemetry_opt_in`, `get_telemetry_sample_preview`, `get_transport_status`, `set_preferred_media_region` | `TransportProtocolChangedEvent` (`QUIC` ↔ `WSS` `<= 2s`), `SmartHeartbeatUpdatedEvent` (`45s..300s`), `MediaRegionFailoverEvent` (`<= 30s`), `TELEMETRY_UPLOAD_SKIPPED` |

---

### 6.2. Sơ Đồ Luồng Người Dùng Giai Đoạn 4 (Mermaid)

#### 6.2.1. Luồng E2EE Chat, Safety Number 60 Chữ Số, Key Change & Decryption Desync (`US-033`)

```mermaid
stateDiagram-v2
    [*] --> StandardChat : Hội thoại chuẩn (TLS 1.3 + SQLite mã hóa)
    StandardChat --> ConfirmE2ee : Bật công tắc E2EE trong GroupInspector
    ConfirmE2ee --> E2eeActive : Xác nhận -> enable_conversation_e2ee (X3DH / Sender Keys)
    ConfirmE2ee --> StandardChat : Hủy

    state "Hội thoại E2EE & SFrame (US-033)" as E2eeActive {
        [*] --> VerifiedOrUnverified : Hiện huy hiệu khóa E2EE (và SFrame trên GroupCallPage)
        VerifiedOrUnverified --> SafetyModal : Bấm huy hiệu khóa / Xem Safety Number
        SafetyModal --> VerifiedOrUnverified : Đối chiếu 12 nhóm 5 số + QR -> Đánh dấu Đã xác minh

        VerifiedOrUnverified --> KeyChangeWarn : Nhận E2eeKeyChangedEvent (đổi thiết bị / cài lại app)
        KeyChangeWarn --> SafetyModal : Bấm Xem & Xác minh Safety Number
        KeyChangeWarn --> VerifiedOrUnverified : Chấp nhận khóa mới (accept_peer_key_change)

        VerifiedOrUnverified --> DesyncCard : Lỗi giải mã gói tin (KHÔNG hiện ký tự rác)
        DesyncCard --> VerifiedOrUnverified : Tự động hoặc bấm Thử đồng bộ lại -> giải mã thành công
    }
```

#### 6.2.2. Luồng Encrypt-in-Place SQLite, Backup AEAD & QR LAN Transfer Có Gián Đoạn `60%` (`US-032`)

```mermaid
flowchart TD
    SettingsStart["Cài đặt -> Bảo mật & Dữ liệu cục bộ"] --> Choice{"Chọn tác vụ US-032"}

    Choice -->|"Mã hóa CSDL cục bộ"| CheckEnc{"SQLite đã mã hóa VFS?"}
    CheckEnc -->|"Chưa (DB GĐ1-GĐ3)"| RunMigrate["Chạy Encrypt-in-Place (encrypted_vfs.rs)\nThanh tiến trình % • Giữ 100% tin & FTS5"]
    CheckEnc -->|"Đã mã hóa"| EncActive["Hiển thị trạng thái Đã bảo vệ bằng OS Keychain"]
    RunMigrate --> EncActive

    Choice -->|"Xuất / Nhập Sao lưu Mã hóa"| BackupWiz["EncryptedBackupWizard\nNhập mật khẩu khôi phục (Argon2id + ChaCha20-Poly1305)"]
    BackupWiz --> BackupProg["Tiến trình % -> Hợp nhất (server_msg_id, seq_id)\nÁp dụng Tombstone + Đánh chỉ mục FTS5"]
    BackupProg --> BackupDone["Hoàn tất Sao lưu / Khôi phục"]

    Choice -->|"Chuyển lịch sử LAN/P2P qua QR"| Role{"Vai trò thiết bị?"}
    Role -->|"Thiết bị cũ (Gửi)"| ShowQr["Hiển thị Mã QR X25519 + Mã SAS 6 số (482-917)\nMở LAN TCP Listener cục bộ"]
    Role -->|"Thiết bị mới (Nhận)"| ScanQr["Quét QR hoặc dán mã ghép đôi\nĐối chiếu trùng khớp mã SAS 6 số"]
    ShowQr --> ChunkSync["Truyền khối mã hóa 64 KiB (0% -> 100%)"]
    ScanQr --> ChunkSync

    ChunkSync -->|"Mất Wi-Fi / Đứt TCP tại 60%"| Interrupt60["Trạng thái Gián đoạn ở 60% (600/1000 khối)\nGiữ nguyên DB cũ của Thiết bị mới"]
    Interrupt60 -->|"Tự nối lại / Bấm Nối lại từ 60%"| ChunkSync
    Interrupt60 -->|"Bấm Hủy & Rollback sạch"| CleanRollback["Xóa vùng đệm tạm -> DB Thiết bị mới nguyên vẹn 100%"]
    ChunkSync -->|"Đạt 100%"| MergeVerify["Hợp nhất không trùng lặp + Tombstone + FTS5 -> Hoàn tất"]
```

#### 6.2.3. Luồng Low Storage `< 50 MB`, Telemetry Opt-in & QUIC / Geo-Region (`US-031`, `US-043`..`US-045`)

```mermaid
flowchart LR
    DiskCheck["Giám sát bộ nhớ thiết bị"] -->|"Trống < 50 MB"| AutoEvict["core-sdk tự dọn thumbnail/media tạm LRU\nPhát StoragePressureEvent"]
    AutoEvict --> LowBanner["Hiện LowStorageBanner trên đầu khung làm việc\nKhẳng định giữ nguyên 100% tin nhắn text"]
    LowBanner -->|"Bấm Dọn nhanh bộ đệm media"| EvictAction["Gọi evict_media_cache_lru()\nBáo số MB đã giải phóng -> Ẩn banner khi >= 50 MB"]

    NetStart["Khởi tạo kết nối core-sdk"] --> TryQuic["Thử QUIC/WebTransport (0-RTT)\n+ Smart Heartbeat Mars (45s..300s)"]
    TryQuic -->|"UDP mở"| BadgeQuic["Pill gọn: QUIC • ap-southeast"]
    TryQuic -->|"UDP bị chặn (<= 2s)"| BadgeWss["Fallback mượt: WSS • ap-southeast"]

    CallGeo["Mở cuộc gọi SFU/TURN"] --> GeoCheck{"Vùng media chính khỏe?"}
    GeoCheck -->|"Có"| GeoOk["Hiển thị chip nhẹ: SFrame • ap-southeast"]
    GeoCheck -->|"Lỗi healthcheck (<= 30s)"| GeoFail["Tự định tuyến vùng dự phòng\nToast nhẹ: Đã chuyển vùng media dự phòng"]
```

---

### 6.3. Đặc Tả Chi Tiết 4 Cụm Màn Hình GĐ4 (Đủ 5 Trạng Thái UI)

---

#### Cụm 5: E2EE Chat, SFU SFrame (`GroupCallPage`), Safety Number 60 Chữ Số, Key Change & Decryption Desync (`US-033`)

##### 6.3.1. Wireframes ASCII (Desktop & Mobile)

**A. Thanh Tiêu Đề Phòng Chat E2EE + `E2eeKeyChangeBanner` + `E2eeDesyncMessageCard`:**
```text
+----------------------------------------------------------------------+
| <- Nhóm Bảo mật GĐ4  [🔒 E2EE]  (8 thành viên)    [📹 SFU] [🔍] [ℹ] |
+----------------------------------------------------------------------+
| ┌──────────────────────────────────────────────────────────────────┐ |
| │ [🛡!] Khóa bảo mật của Minh (@minh) vừa thay đổi (đổi thiết bị). │ | <- e2eeWarningContainer
| │       [ Xem & Xác minh Safety Number ]   [ Chấp nhận khóa mới ]  │ |    (liveRegion: true)
| └──────────────────────────────────────────────────────────────────┘ |
|                                                                      |
|   ┌──────────────────────────────────────────────────────────────┐   |
|   │ Lan: Đã bật mã hóa đầu-cuối cho toàn bộ tin nhắn mới.   10:12│   |
|   └──────────────────────────────────────────────────────────────┘   |
|                                                                      |
|   ┌──────────────────────────────────────────────────────────────┐   |
|   │ [🔄🔒] Đang đồng bộ lại khóa bảo mật...                 10:14│   | <- desyncSurface
|   │        Tin nhắn sẽ tự hiện ngay khi phiên khóa khớp lại.     │   |    (0 ký tự rác!)
|   │        [ Thử đồng bộ lại ]                                   │   |
|   └──────────────────────────────────────────────────────────────┘   |
|                                                                      |
|                                  ┌───────────────────────────────┐   |
|                                  │ Đã đối chiếu Safety Number OK │   |
|                                  │                     🔒 10:15  │   |
|                                  └───────────────────────────────┘   |
+----------------------------------------------------------------------+
| [📎] [ Nhập tin nhắn được mã hóa đầu-cuối...                   ] [➤] |
+----------------------------------------------------------------------+
```

**B. Màn Hình / Hộp Thoại `SafetyNumberDialog` (12 Nhóm 5 Chữ Số + QR So Sánh):**
```text
+-------------------------------------------------------+
| Xác minh Mã An Toàn (E2EE)                        [X] |
+-------------------------------------------------------+
|  Đối chiếu với: Minh Kỹ sư (@minh)                    |
|  Trạng thái: [✓ Đã xác minh lúc 10:15] (hoặc Chưa xm) |
|                                                       |
|           ┌─────────────────────────────┐             |
|           │  ██████  ██  ████  ██████   │  <- Nền     |
|           │  ██  ██  ████  ██  ██  ██   │     #FFFFFF |
|           │  ██████  ██  ██████  ████   │     16dp    |
|           │  [QrMatrixPainter 19.32:1]  │     quiet   |
|           └─────────────────────────────┘     zone    |
|                                                       |
|  MÃ AN TOÀN 60 CHỮ SỐ (12 nhóm 5 số):                 |
|  ┌─────────────────────────────────────────────────┐  |
|  │  14829    50317    92841    66024               │  |  <- Monospace
|  │  73105    28940    41562    80713               │  |     tabularFigures
|  │  95428    16309    37281    64950               │  |     (4x3 trên Mobile,
|  └─────────────────────────────────────────────────┘  |      3x4 trên Desktop)
|                                                       |
|  [📷 Quét / Nhập mã đối chiếu]   [📋 Sao chép mã]     |
|                                                       |
|  [✓ Đánh dấu Đã xác minh]                [ Đóng ]     |
+-------------------------------------------------------+
```

**C. Huy Hiệu SFrame & Nút Điều Khiển `CLOSE_PRODUCER` Trong `GroupCallPage`:**
```text
+--------------------------------------------------------------------------+
| Họp nhóm Bảo mật  •  [🔒 SFrame]  •  [ap-southeast]  •  8/16  •  08:42   |
+--------------------------------------------------------------------------+
|  ^ e2eeStageAccent (#6EE7B7 trên #0F1419 = 12.14:1) — chạm xem chi tiết  |
|    SFrame (SFU chỉ định tuyến khung mã hóa, 0 giải mã nội dung media).   |
|  * Khi bấm tắt Camera (V) hoặc Dừng Chia sẻ (S): gửi lệnh thứ 10         |
|    `CLOSE_PRODUCER` sạch tới `chat-sfu-node` để giải phóng tức thì!      |
+--------------------------------------------------------------------------+
```

##### 6.3.2. Đặc Tả Tương Tác & Kết Nối Hợp Đồng (`US-033`)
1. **Toggle Bật E2EE Theo Hội Thoại**:
   - Đặt trong `GroupInspector` / `GroupDetailsPage` (`SwitchListTile.adaptive` với nhãn `"Mã hóa đầu-cuối (E2EE)"`). Đối với phòng nhóm, chỉ `OWNER`/`ADMIN` được bật; phòng 1-1 bất kỳ thành viên nào đều bật được.
   - Khi bật, hiển thị `showAdaptiveConfirmDialog` giải thích rõ: tin nhắn mới & cuộc gọi nhóm SFU (SFrame) sẽ được mã hóa đầu-cuối, máy chủ không thể đọc nội dung; trên iOS, thông báo đẩy giải mã an toàn qua `append-only AEAD spool files` (`< 24 MB` RAM, 0 mở SQLite WAL).
2. **Huy Hiệu Khóa E2EE & SFrame**:
   - Trong `ConversationMasterPane`: biểu tượng `Icons.lock` (`14dp`, màu `onE2eeVerifiedContainer`) cạnh tên phòng E2EE.
   - Trong `ChatRoomAppBar`: chip gọn `[🔒 E2EE]` (bấm mở `SafetyNumberDialog`); nếu đang có thành viên đổi khóa chưa xác minh, đổi sang biểu tượng `[🛡!]` màu `e2eeWarningContainer`.
   - Trong `GroupCallPage`: chip `[🔒 SFrame]` màu `e2eeStageAccent` trên `GroupCallAppBar` (kèm tooltip/dialog giải thích SFU không giải mã media); khi tắt camera hoặc dừng chia sẻ màn hình, controller gửi lệnh **`CLOSE_PRODUCER`** (`sfu_close_producer`) để xóa sạch producer trên `chat-sfu-node` và giải phóng slot/HUD phía người xem ngay lập tức.
3. **`SafetyNumberDialog` (60 Chữ Số + QR)**:
   - Hiển thị **đúng 12 nhóm 5 chữ số** lấy từ `get_safety_number(conversationId, peerUserId)` kèm `QrMatrixPainter` (không thêm package ngoài).
   - Cho phép quét QR (Mobile) hoặc dán/nhập chuỗi 60 số để đối chiếu tự động; nếu khớp trả trạng thái `Đã xác minh` (`e2eeVerifiedContainer`) và lưu vào `e2ee_peer_identities`, nếu sai báo rõ `"Mã an toàn không khớp — hãy kiểm tra trực tiếp với đối phương!"` màu `errorContainer`.
4. **`E2eeKeyChangeBanner`**:
   - Xuất hiện tức thì ở đầu `ChatRoomPage` (và notice gọn trên `GroupCallPage` nếu xảy ra giữa cuộc gọi SFrame) khi nhận `E2eeKeyChangedEvent`.
   - Hiển thị tên thành viên, thời điểm phát hiện, và 2 nút hit target `>= 48dp` Mobile / `>= 32dp` Desktop: `"Xem & Xác minh Safety Number"` và `"Chấp nhận khóa mới"`.
5. **`E2eeDesyncMessageCard` (0 Ký Tự Rác)**:
   - Bất kỳ bản ghi tin nhắn nào có trạng thái giải mã thất bại / thiếu ratchet key đều **bắt buộc** ẩn hoàn toàn `ciphertext` thô và render `E2eeDesyncMessageCard` (màu `desyncSurface`) với đúng thông điệp `"Đang đồng bộ lại khóa bảo mật..."` kèm nút `"Thử đồng bộ lại"` (có chống bấm đúp `cooldown 3s`).
   - Khi `E2eeSessionResyncedEvent` trả về, thẻ tự thay thế bằng nội dung văn bản/media gốc mà không cần tải lại cả trang.

##### 6.3.3. Đủ 5 Trạng Thái Giao Diện Bắt Buộc (Cụm 5 — E2EE & SFrame)

| Trạng thái UI | Hành vi trên Cụm E2EE Chat, SFrame & Safety Number |
| :--- | :--- |
| **1. `Loading`** | • Đang bật E2EE / tải PreKey Bundle (`GET /prekey-bundle`): công tắc `SwitchListTile.adaptive` khóa tạm kèm `AdaptiveLoadingIndicator(size: 16)` và nhãn `"Đang thiết lập khóa đầu-cuối..."`.<br>• Mở `SafetyNumberDialog`: hiển thị khung skeleton cho ô QR (`200×200dp`) và 12 nhóm số (0 giật CLS).<br>• Bấm `"Thử đồng bộ lại"` trên tin nhắn Desync: nút đổi sang spinner nhỏ `"Đang đồng bộ khóa..."`. |
| **2. `Empty`** | • Hội thoại chưa bật E2EE: hiển thị card hướng dẫn ngắn trong `GroupInspector` (*"Chưa bật mã hóa đầu-cuối. Bật để chỉ các thành viên trong phòng mới đọc được tin nhắn và giải mã cuộc gọi SFrame."*) kèm công tắc `.adaptive`.<br>• Phòng nhóm E2EE chưa có thành viên nào khác thiết lập khóa: hiện thông báo trung lập `"Đang chờ thành viên khác đồng bộ bộ khóa bảo mật."` |
| **3. `Populated`** | • Huy hiệu `[🔒 E2EE]` hiển thị trên danh sách hội thoại & `ChatRoomAppBar`; `GroupCallPage` hiện chip `[🔒 SFrame]`.<br>• `SafetyNumberDialog` hiện đủ 12 nhóm 5 chữ số rõ ràng + mã QR trắng-đen `19.32:1` + nút đánh dấu `Đã xác minh`.<br>• Tin nhắn giải mã tức thì trên cả 5 OS (kể cả sau khi Main App iOS tự hợp nhất `append-only AEAD spool files` từ NSE). |
| **4. `Partial / Degraded`** | • **Key Change Warning (`US-033` AC#3)**: Hiện `E2eeKeyChangeBanner` màu `e2eeWarningContainer` cảnh báo thành viên đổi thiết bị/cài lại app, cho phép mở đối chiếu Safety Number ngay.<br>• **Decryption Desync (`US-033` AC#4)**: Tin nhắn lệch khóa hiện `E2eeDesyncMessageCard` (*"Đang đồng bộ lại khóa bảo mật..."*) + nút `"Thử đồng bộ lại"`, các tin nhắn khác trong phòng vẫn đọc/gửi bình thường.<br>• **Ngoại tuyến**: Vẫn xem và đối chiếu được Safety Number 60 chữ số đã lưu cục bộ trong `e2ee_peer_identities`, nhưng vô hiệu hóa nút bật E2EE mới kèm gợi ý `"Cần mạng để trao đổi khóa công khai"`. |
| **5. `Error`** | • **Mã QR / Safety Number đối chiếu KHÔNG khớp**: Hiện banner đỏ `errorContainer` *"Mã an toàn không khớp! Khóa bảo mật của hai thiết bị khác nhau."* kèm nút `"Kiểm tra lại"`.<br>• **Hết One-Time PreKey / Lỗi mạng (`E2EE_PREKEY_EXHAUSTED` / `E2EE_DECRYPT_FAILED` sau nhiều lần thử)**: Hiện thông báo dễ hiểu *"Không thể hoàn tất đồng bộ khóa bảo mật. Vui lòng thử lại khi thiết bị đối phương trực tuyến."* — **tuyệt đối không hiển thị ký tự rác hay stack trace**. |

---

#### Cụm 6: Encrypted SQLite Unlock / Encrypt-in-Place, Backup Mã Hóa & Chuyển Lịch Sử LAN/P2P Qua QR (`US-032`)

##### 6.3.4. Wireframes ASCII (Desktop & Mobile)

**A. Màn Hình `StorageSecurityPage` (`/settings/storage-security`) — Encrypt-in-Place & Xuất/Nhập Backup:**
```text
+----------------------------------------------------------------------+
| <- Bảo mật & Dữ liệu Cục bộ                                          |
+----------------------------------------------------------------------+
| [🔒 MÃ HÓA CSDL SQLITE CỤC BỘ (Encrypted VFS — ChaCha20 + HKDF)]     |
| ┌──────────────────────────────────────────────────────────────────┐ |
| │ Trạng thái: [Chưa mã hóa (DB GĐ1–GĐ3)] -> Nâng cấp an toàn       │ |
| │ Toàn bộ tin nhắn & chỉ mục FTS5 được mã hóa page-level tại máy,  │ |
| │ khóa bảo vệ bởi OS Keychain. Giữ nguyên 100% lịch sử hiện có.    │ |
| │ [██████████████░░░░░░]  72.0%  (Đang mã hóa tại chỗ — không tắt) │ |
| │                                    [ Bật Mã hóa CSDL Cục bộ ]    │ |
| └──────────────────────────────────────────────────────────────────┘ |
|                                                                      |
| [💾 SAO LƯU & KHÔI PHỤC CỤC BỘ MÃ HÓA (AEAD Argon2id)]               |
| ┌──────────────────────────────────────────────────────────────────┐ |
| │  [ Xuất sao lưu mã hóa ]    |    [ Nhập từ tệp sao lưu ]         │ |
| │------------------------------------------------------------------│ |
| │  Mật khẩu khôi phục: [ ••••••••••••••••  👁 ]   Độ mạnh: Mạnh    │ |
| │  Xác nhận mật khẩu:  [ ••••••••••••••••  👁 ]                    │ |
| │  ⚠ Nếu quên mật khẩu này, tệp sao lưu sẽ không thể giải mã.      │ |
| │  Tiến trình: [████████████████░░░░] 80.0% • 14.200 / 17.750 tin  │ |
| │                                      [ Bắt đầu Xuất Sao lưu ]    │ |
| └──────────────────────────────────────────────────────────────────┘ |
|                                                                      |
| [📶 CHUYỂN LỊCH SỬ VƯỢT TTL SANG THIẾT BỊ MỚI (LAN / P2P QR)]        |
|  Chuyển lịch sử > 30 ngày trực tiếp qua Wi-Fi nội bộ không qua máy   |
|  chủ. Hỗ trợ nối lại khi gián đoạn.     [ Mở Chuyển lịch sử QR -> ]  |
+----------------------------------------------------------------------+
```

**B. Màn Hình `LanQrTransferPage` (`/settings/lan-transfer`) — Ghép Đôi QR + SAS & Trạng Thái Gián Đoạn `60%`:**
```text
  (1) THIẾT BỊ CŨ (GỬI)                        (2) TRẠNG THÁI GIÁN ĐOẠN Ở 60%
+------------------------------------+      +----------------------------------------+
| <- Chuyển lịch sử qua LAN          |      | <- Chuyển lịch sử qua LAN              |
+------------------------------------+      +----------------------------------------+
| Bước 1: Mở ứng dụng trên máy mới   |      | [⚠!] Kết nối LAN bị gián đoạn tại 60%  | <- e2eeWarningContainer
| chọn "Nhận lịch sử từ thiết bị cũ" |      |      Đã lưu tạm an toàn 600 / 1.000    |    (liveRegion: true)
|                                    |      |      khối (38.4 / 64.0 MB).            |
|        ┌──────────────────┐        |      |      CSDL hiện tại của máy mới CHƯA    |
|        │ ████  ██  ██████ │        |      |      bị ghi đè hay hư hại.             |
|        │ ██  ████  ██  ██ │        |      |                                        |
|        │ [QrMatrixPainter]│        |      |  [████████████░░░░░░░░]  60.0%         |
|        └──────────────────┘        |      |  Đang tự dò lại thiết bị trên LAN...   |
|                                    |      |                                        |
|   MÃ ĐỐI CHIẾU SAS (6 SỐ):         |      |  [ 🔄 Nối lại từ 60% ]                 |
|         ┌────────────┐             |      |  [ ↩ Hủy & Khôi phục sạch (Rollback) ] |
|         │  482 - 917 │             |      +----------------------------------------+
|         └────────────┘             |
|  Đảm bảo 2 máy hiện cùng mã này.   |
|  [📋 Sao chép mã ghép đôi]         |
+------------------------------------+
```

##### 6.3.5. Đặc Tả Tương Tác & Kết Nối Hợp Đồng (`US-032`)
1. **Nâng Cấp Encrypt-in-Place & Mở Khóa SQLite Mã Hóa**:
   - Người dùng bấm `"Bật Mã hóa CSDL Cục bộ"` → `showAdaptiveConfirmDialog` nhắc giữ ứng dụng mở trong vài giây → gọi `migrate_db_encrypt_in_place()`.
   - Hiển thị thanh tiến trình xác định (`%` bằng `tabularFigures`), khóa thao tác thoát ngang trong lúc di trú để bảo toàn atomic WAL; hoàn tất hiện badge `e2eeVerifiedContainer` *"CSDL đã mã hóa an toàn (ChaCha20 + HKDF + OS Keychain)"*.
   - Nếu khi khởi động app gặp `KEYCHAIN_LOCKED` (ví dụ Linux thiếu `libsecret` hoặc Keychain đang khóa): mở màn hình/dialog **Mở khóa CSDL Cục bộ** cho phép mở khóa Keychain hệ thống hoặc nhập mật khẩu khôi phục — tuyệt đối không xóa DB cũ hay crash.
2. **Trình Hướng Dẫn Xuất / Nhập Sao Lưu Mã Hóa (`EncryptedBackupWizard`)**:
   - Gồm 2 tab rõ ràng (`Xuất sao lưu` / `Nhập sao lưu`).
   - Ô nhập mật khẩu khôi phục bắt buộc độ dài tối thiểu `>= 10` ký tự (chỉ báo độ mạnh theo văn bản + màu + icon, không chỉ màu), nút ẩn/hiện mật khẩu `>= 48dp`/`>= 32dp`, xác nhận lại mật khẩu khi xuất.
   - Khi nhập: hiển thị 2 pha rõ ràng (`Giải mã & Hợp nhất lịch sử: 0%..85%` → `Áp dụng Revocation Tombstone & Đánh chỉ mục FTS5: 85%..100%`), đảm bảo hợp nhất idempotent không trùng lặp theo `(server_msg_id, seq_id)`.
3. **Chuyển Lịch Sử LAN/P2P Qua QR (`LanQrTransferPage`)**:
   - Thiết bị Gửi tạo phiên ghép đôi cục bộ (`start_lan_transfer_sender`), render `QrMatrixPainter` + **mã SAS 6 số** (`482-917`) cỡ `24dp` `tabularFigures` + nút sao chép mã ghép đôi cho Desktop không có camera.
   - Thiết bị Nhận quét QR (hoặc dán mã ghép đôi), hiện màn hình **Đối chiếu mã SAS 6 số** với 2 nút rõ ràng: `"Mã trùng khớp — Bắt đầu nhận"` và `"Mã khác nhau — Hủy ngay"`.
   - Khi đang truyền các khối **`64 KiB`**: hiển thị thanh `LinearProgressIndicator` màu `transferAccent`, `%`, `sent_chunks / total_chunks`, tốc độ `MB/s`.
   - **Xử lý Gián đoạn tại `60%` (`US-032` AC#3)**: Khi rớt Wi-Fi / đứt socket TCP tại mốc `60%`, UI chuyển ngay sang trạng thái `Partial / Degraded` (banner `e2eeWarningContainer`), khóa giữ `600/1.000` khối trong vùng staging tạm (không ghi đè DB chính của Thiết bị B), tự động thăm dò nối lại trong `15s` đồng thời cung cấp 2 nút tức thì:
     - **`"Nối lại từ 60%"`** (`resume_lan_transfer` từ `resume_from_chunk = 600`).
     - **`"Hủy & Khôi phục sạch (Rollback)"`** (`showAdaptiveConfirmDialog` → `cancel_and_rollback_lan_transfer`, xóa sạch file staging tạm, giữ nguyên 100% DB Thiết bị B không hư hại).

##### 6.3.6. Đủ 5 Trạng Thái Giao Diện Bắt Buộc (Cụm 6 — Encrypted SQLite, Backup & LAN QR)

| Trạng thái UI | Hành vi trên `StorageSecurityPage`, `EncryptedBackupWizard` & `LanQrTransferPage` |
| :--- | :--- |
| **1. `Loading`** | • **Encrypt-in-Place**: Thanh tiến trình xác định `0%..100%` kèm số trang đã mã hóa, chặn đóng cửa sổ đột ngột.<br>• **Backup Export/Import**: Thanh tiến trình `%` + trạng thái từng bước (`Sinh khóa Argon2id...`, `Mã hóa/Giải mã...`, `Đánh chỉ mục FTS5...`), vô hiệu hóa nút gửi chống double-submit.<br>• **LAN QR**: Spinner ngắn `"Đang khởi tạo kênh LAN mã hóa & sinh mã QR..."` trước khi hiện `QrMatrixPainter` + mã SAS. |
| **2. `Empty`** | • Chưa có bản sao lưu nào được chọn (tab Nhập): hiển thị khung chọn tệp trống với nút `"Chọn tệp sao lưu (.cchatbak)"` và mô tả định dạng.<br>• Thiết bị Gửi chưa có tin nhắn nào trong lịch sử: báo rõ `"Chưa có lịch sử tin nhắn cục bộ để xuất hoặc chuyển sang thiết bị mới."` (vô hiệu hóa nút bắt đầu). |
| **3. `Populated`** | • SQLite đã bật Encrypted VFS: thẻ trạng thái xanh `e2eeVerifiedContainer`, thời điểm mã hóa, trạng thái OS Keychain OK.<br>• LAN Transfer đang chạy mượt `0% -> 100%`: hiện QR + SAS đã xác thực, thanh tiến trình `tabularFigures`, tổng kết sau hoàn tất (*"Đã hợp nhất 12.450 tin nhắn mới, bỏ qua 320 tin trùng lặp, áp dụng 14 lệnh thu hồi Tombstone & cập nhật FTS5"*). |
| **4. `Partial / Degraded`** | • **Gián đoạn LAN Transfer ở `60%` (`US-032` AC#3)**: Hiện banner `e2eeWarningContainer` *"Kết nối LAN bị gián đoạn tại 60% (600/1.000 khối)"*, khẳng định DB chính của Thiết bị B vẫn an toàn, tự động thử nối lại kèm nút **`"Nối lại từ 60%"`** và **`"Hủy & Khôi phục sạch (Rollback)"`**.<br>• **Linux thiếu `libsecret` khi mở app**: Cảnh báo dùng phiên tạm/mở khóa bằng mật khẩu khôi phục thay vì crash. |
| **5. `Error`** | • **Sai mật khẩu giải mã Backup (`BACKUP_INVALID_PASSPHRASE`)**: Gắn lỗi trực tiếp dưới ô mật khẩu *"Mật khẩu khôi phục không đúng hoặc tệp sao lưu đã bị hỏng."* (không làm hỏng DB hiện có).<br>• **Lệch mã SAS (`LAN_SAS_MISMATCH`)**: Ngắt phiên ngay lập tức, hiện cảnh báo đỏ *"Mã đối chiếu SAS không khớp — đã hủy ghép đôi để bảo vệ an toàn."*<br>• **Hết dung lượng ổ đĩa giữa chừng**: Tự động Rollback sạch tệp tạm và chuyển hướng sang hành động dọn bộ đệm media (Cụm 7). |

---

#### Cụm 7: Cảnh Báo Dung Lượng Thấp `< 50 MB` & Dọn Nhanh Bộ Đệm Media (`US-031` AC#3)

##### 6.3.7. Wireframes ASCII (`LowStorageBanner` — Mobile & Desktop)

```text
+------------------------------------------------------------------------+
| [⚠💾] Bộ nhớ thiết bị sắp đầy (còn 34.2 MB < 50 MB)                    | <- storageCriticalContainer
|       Đã tự động giải phóng 18.5 MB ảnh thu nhỏ tạm.                   |    (#FFDAD6 / #680008 Light)
|       ✓ Giữ nguyên 100% lịch sử tin nhắn văn bản — chỉ xóa bộ đệm      |    (#7A000C / #FFDAD6 Dark)
|         media/thumbnail tạm (có thể dọn thêm 46.8 MB).                 |
|                                                                        |
|       [ 🧹 Dọn nhanh bộ đệm media (46.8 MB) ]     [ Chi tiết bộ nhớ ]  |
+------------------------------------------------------------------------+
  * Trên Mobile (< 720px): 2 nút tự xếp xuống dòng gọn gàng (`Wrap`), mỗi nút >= 48dp chiều cao.
  * Trên Desktop (>= 720px): hiện 1 dải banner gọn ngang đầu Detail/Workspace, không che composer.
```

##### 6.3.8. Đặc Tả Tương Tác & Đủ 5 Trạng Thái Giao Diện (`US-031` AC#3)
- **Kích hoạt tự động**: Khi `core-sdk` phát `StoragePressureEvent` với `freeBytes < 50 * 1024 * 1024` (`< 50 MB`), `core-sdk` đã chủ động dọn trước một phần thumbnail/media tạm LRU không làm crash app, đồng thời UI hiển thị `LowStorageBanner` (`liveRegion: true`) ở đầu `AdaptiveWorkspaceShell` / `ConversationListPage` / `ChatRoomPage`.
- **Cam kết Minh bạch Dữ liệu**: Văn bản trong banner và hộp thoại xác nhận **bắt buộc** khẳng định rõ: **"Giữ nguyên 100% tin nhắn văn bản — chỉ dọn ảnh thu nhỏ và tệp media tạm"** để người dùng không lo mất lịch sử chat khi bấm dọn.
- **Khóa tự động thao tác nặng**: Khi `< 50 MB`, tạm vô hiệu hóa tải trước ảnh/video tự động và nút `Xuất sao lưu` lớn cho đến khi dung lượng trống phục hồi `>= 50 MB`.

| Trạng thái UI | Hành vi trên `LowStorageBanner` & Mục Quản Lý Bộ Đệm |
| :--- | :--- |
| **1. `Loading`** | Khi người dùng bấm `"Dọn nhanh bộ đệm media"`: nút chuyển sang trạng thái bận với `AdaptiveLoadingIndicator(size: 16)` + `"Đang dọn bộ đệm media tạm..."` (chống bấm đúp). |
| **2. `Empty`** | Khi bộ đệm media tạm đã bằng `0 MB` (`reclaimableMediaBytes == 0`) nhưng dung lượng trống thiết bị vẫn `< 50 MB`: ẩn nút dọn bộ đệm và hiển thị hướng dẫn *"Bộ đệm media của ứng dụng đã trống (0 MB). Hãy giải phóng thêm bộ nhớ trên hệ điều hành."* kèm nút `"Kiểm tra lại"`. |
| **3. `Populated`** | Sau khi dọn xong và dung lượng trống đạt `>= 50 MB`: `LowStorageBanner` tự thu gọn kèm `SnackBar` xanh `successContainer`: *"Đã giải phóng 46.8 MB bộ đệm media tạm — 100% tin nhắn văn bản được giữ nguyên."* |
| **4. `Partial / Degraded`** | Dung lượng trống `< 50 MB` nhưng ứng dụng vẫn mở đọc, tìm kiếm FTS5 và nhắn tin văn bản bình thường; chỉ tạm dừng tải tự động ảnh/tệp đính kèm mới và hiện `LowStorageBanner` cho phép dọn nhanh 1 chạm. |
| **5. `Error`** | Nếu hệ điều hành từ chối ghi/xóa (`STORAGE_WRITE_FAILED` / ổ đĩa chỉ đọc): giữ banner cảnh báo kèm thông báo rõ *"Không thể dọn một số tệp tạm do hệ điều hành đang khóa. Vui lòng giải phóng bộ nhớ thiết bị và thử lại."* — **0 crash**. |

---

#### Cụm 8: Remote Telemetry Opt-in Zero-PII & Chỉ Báo Truyền Tải QUIC / Geo-Region (`US-043`..`US-045`)

##### 6.3.9. Wireframes ASCII (`SettingsPage` Telemetry Opt-in + Chỉ Báo `QUIC` / `Geo-Region` Siêu Gọn)

**A. Mục Telemetry Tự Nguyện & Chẩn Đoán Truyền Tải Trong `SettingsPage`:**
```text
+----------------------------------------------------------------------+
| Chia sẻ Chẩn đoán Kỹ thuật (Tùy chọn • Zero-PII)                     |
| ┌──────────────────────────────────────────────────────────────────┐ |
| │ Chia sẻ chỉ số hiệu năng ẩn danh                 [ ○─── ] (TẮT)  │ | <- SwitchListTile.adaptive
| │ Hoàn toàn tự nguyện (mặc định Tắt). Chỉ gửi số liệu kỹ thuật     │ |    (mặc định false!)
| │ tổng hợp theo mẫu (Crash-free, Cold-start P95, SQLITE_BUSY,      │ |
| │ kích thước -wal) tới cụm Telemetry tách biệt.                    │ |
| │ ✓ 0% PII: Không bao giờ gửi nội dung tin nhắn, tên tài khoản,    │ |
| │   số điện thoại, danh bạ hay địa chỉ IP cá nhân.                 │ |
| │                                    [ Xem mẫu dữ liệu gửi đi ]    │ |
| └──────────────────────────────────────────────────────────────────┘ |
|                                                                      |
| Truyền tải Mạng & Vùng Media (QUIC / Smart Heartbeat / Geo-SFU)      |
| ┌──────────────────────────────────────────────────────────────────┐ |
| │ Giao thức hiện tại:   [⚡ QUIC (0-RTT)]  (Fallback WSS <= 2s)    │ |
| │ Smart Heartbeat NAT:  180 giây (đã tự học theo hồ sơ Wi-Fi này)  │ |
| │ Vùng Media SFU/TURN:  [🌐 Tự động (ap-southeast • 24 ms)  ▾]     │ |
| └──────────────────────────────────────────────────────────────────┘ |
+----------------------------------------------------------------------+
```

**B. Chỉ Báo Nhẹ Nhàng Trên Thanh Trạng Thái Kết Nối & `GroupCallAppBar` (0 Phình Layout):**
```text
  [Master Pane Footer / Header trạng thái]
+----------------------------------+
| ● Trực tuyến   [⚡QUIC • ap-se]  |  <- Pill cao 20dp, nằm cùng dòng trạng thái hiện có
+----------------------------------+     (không tăng chiều cao thanh tiêu đề hay thu hẹp list!)

  [GroupCallAppBar khi đang họp SFU]
+--------------------------------------------------------------------+
| Họp nhóm Backend • [🔒 SFrame] • [ap-southeast] • 12/16 • 05:18    |
+--------------------------------------------------------------------+
  (Nếu vùng ap-southeast lỗi healthcheck -> tự chuyển sg-backup <= 30s + Toast nhẹ 3s)
```

##### 6.3.10. Đặc Tả Tương Tác & Đủ 5 Trạng Thái Giao Diện (`US-043`..`US-045`)
1. **Switch `.adaptive` Opt-in Remote Telemetry (`SettingsPage`)**:
   - Mặc định **`false` (TẮT)** với mọi tài khoản mới hoặc nâng cấp từ GĐ3; không bật lén sau cập nhật.
   - Nút `"Xem mẫu dữ liệu gửi đi"` mở hộp thoại gọn hiển thị JSON mẫu thực tế từ `get_telemetry_sample_preview()` (chỉ gồm `schema_ver`, `os`, `cold_start_ms_bucket`, `sqlite_busy_count`, `wal_size_kb`, `transport_mode`, hoàn toàn **0** `user_id`, **0** `username`, **0** `message`, **0** `ip`).
   - Khi người dùng bật, lưu ưu tiên cục bộ và chỉ gửi theo chu kỳ mẫu (`sampled`) tới `POST /api/v1/telemetry/client-events` (cụm tách biệt khỏi chat lõi); tắt là dừng ngay tức thì.
2. **Chỉ Báo Truyền Tải `QUIC` / `WSS` & Vùng Media `Geo-Region` (Không Phình Layout)**:
   - Pill siêu gọn (`height: 20–22dp`, màu `transportBadgeContainer`) đặt **cùng dòng** với trạng thái `Trực tuyến` trên `ConversationListPage`/`AdaptiveWorkspaceShell` và trên dòng tiêu đề phụ của `GroupCallAppBar` — **tuyệt đối không thêm thanh bar thừa**.
   - Khi mạng chặn UDP và `core-sdk` tự fallback từ `QUIC` sang `WSS/TLS 1.3` trong `<= 2 giây` (`US-045` AC#1), pill đổi mượt sang `WSS` không làm gián đoạn hay hiện popup gây phiền.
   - Trong `SettingsPage` mục Chẩn đoán mạng: hiển thị chi tiết hơn (chu kỳ Smart Heartbeat đang học `45s..300s`, hồ sơ mạng hiện tại, và bộ chọn vùng Media `Tự động` hoặc chọn vùng ưu tiên cho `?region=`).
   - Nếu cụm SFU/TURN vùng chính lỗi healthcheck và tự failover sang vùng dự phòng trong `<= 30 giây` (`US-044` AC#3), chỉ hiển thị thông báo ngắn (Toast/Banner 3s) *"Đã chuyển sang vùng media dự phòng ({region})"* và cập nhật tên vùng trên pill.

| Trạng thái UI | Hành vi trên `TelemetryOptInSection` & `TransportRegionIndicator` |
| :--- | :--- |
| **1. `Loading`** | • Đang tải cấu hình vùng media khả dụng hoặc đang lưu công tắc Telemetry: hiển thị `AdaptiveLoadingIndicator(size: 16)` ngay bên cạnh dòng tương ứng.<br>• Đang thương lượng `QUIC` (trong cửa sổ `<= 2s`): pill trạng thái hiển thị `"Đang kết nối..."` (0 nhấp nháy lỗi). |
| **2. `Empty`** | • Telemetry ở trạng thái mặc định **TẮT (`false`)**: hiển thị rõ nhãn `"Đang tắt — không gửi dữ liệu chẩn đoán từ xa"`.<br>• Chưa có phép đo Smart Heartbeat nào cho mạng mới: hiển thị `"Đang dùng chu kỳ an toàn 30s (chưa học hồ sơ mạng)"`. |
| **3. `Populated`** | • Telemetry bật: hiển thị trạng thái đã bật + thời điểm gửi mẫu ẩn danh gần nhất (nếu có) + nút xem mẫu JSON.<br>• Truyền tải hoạt động tối ưu: pill gọn `[⚡ QUIC • ap-southeast]` (hoặc `[WSS • ap-southeast]`), Smart Heartbeat hiển thị chu kỳ tự học (`180s`), chọn vùng media hiển thị danh sách vùng + độ trễ `ms` (`tabularFigures`). |
| **4. `Partial / Degraded`** | • **Mạng chặn UDP (QUIC → WSS `<= 2s`)**: Chuyển mượt sang pill `WSS` (tooltip: *"UDP/QUIC bị chặn trên mạng này — đang dùng WSS/TLS 1.3 ổn định"*), 0 gián đoạn chat.<br>• **NAT ngắn (Wi-Fi công cộng 45s)**: Smart Heartbeat hạ về `30s` và hiện nhãn nhẹ `"Đang học lại chu kỳ mạng"` trong Settings.<br>• **Failover Geo-SFU/TURN (`<= 30s`)**: Đổi vùng dự phòng + hiện thông báo ngắn 3 giây, không phá vỡ layout cuộc gọi. |
| **5. `Error`** | • **Cụm Telemetry tách biệt tạm lỗi (`TELEMETRY_UPLOAD_SKIPPED`)**: Bỏ qua âm thầm (`best-effort`), **tuyệt đối không hiện lỗi đỏ làm phiền luồng chat**; chỉ ghi chú nhẹ trong Settings *"Lần gửi chẩn đoán gần nhất chưa thành công (tự thử lại sau)"*.<br>• **Không tải được danh sách vùng Media**: Giữ mặc định `"Tự động (Auto)"` kèm nút `"Làm mới"` trong Settings. |

---

### 6.4. Đề Xuất Mở Rộng `L10nKeys` Cho Giai Đoạn 4 (`WP-39` — `l10n_keys.dart` & `l10n_phase4_messages.dart`)

Tương tự cấu trúc `L10nPhase2Messages` và `L10nPhase3Messages` trong [l10n_keys.dart](../../client/lib/shared/l10n/l10n_keys.dart), `WP-39` bổ sung `L10nPhase4Messages` (song ngữ VI + EN) và đăng ký các hằng số khóa sau vào `L10nKeys`:

| Nhóm | Khóa Đề xuất (`L10nKeys`) | Chuỗi Tiếng Việt (`vi`) | Chuỗi Tiếng Anh (`en`) |
| :--- | :--- | :--- | :--- |
| **E2EE & SFrame (`US-033`)** | `e2eeToggleTitle` | `Mã hóa đầu-cuối (E2EE)` | `End-to-end encryption (E2EE)` |
| | `e2eeToggleSubtitle` | `Chỉ các thành viên trong hội thoại mới giải mã được tin nhắn mới và cuộc gọi SFrame.` | `Only conversation members can decrypt new messages and SFrame calls.` |
| | `e2eeEnableConfirmTitle` | `Bật mã hóa đầu-cuối cho hội thoại này?` | `Enable end-to-end encryption for this chat?` |
| | `e2eeBadgeLabel` | `E2EE` | `E2EE` |
| | `e2eeSframeBadgeLabel` | `SFrame` | `SFrame` |
| | `e2eeSframeTooltip` | `Cuộc gọi nhóm mã hóa đầu-cuối SFrame (SFU không giải mã media)` | `Group call encrypted with SFrame (SFU never decrypts media)` |
| | `e2eeSafetyNumberTitle` | `Xác minh Mã An Toàn (60 chữ số)` | `Verify Safety Number (60 digits)` |
| | `e2eeSafetyNumberVerified` | `Đã xác minh` | `Verified` |
| | `e2eeSafetyNumberUnverified` | `Chưa xác minh` | `Not verified yet` |
| | `e2eeSafetyNumberMarkVerified` | `Đánh dấu Đã xác minh` | `Mark as verified` |
| | `e2eeSafetyNumberScanCompare` | `Quét / Nhập mã đối chiếu` | `Scan / Enter code to compare` |
| | `e2eeSafetyNumberMismatch` | `Mã an toàn không khớp — hãy kiểm tra trực tiếp với đối phương.` | `Safety Number mismatch — verify directly with your contact.` |
| | `e2eeKeyChangeBanner` | `Khóa bảo mật của {name} vừa thay đổi (đổi thiết bị hoặc cài lại ứng dụng).` | `{name}'s security key changed (new device or reinstall).` |
| | `e2eeKeyChangeVerifyAction` | `Xem & Xác minh Safety Number` | `View & Verify Safety Number` |
| | `e2eeKeyChangeAcceptAction` | `Chấp nhận khóa mới` | `Accept new key` |
| | `e2eeDesyncPlaceholder` | `Đang đồng bộ lại khóa bảo mật...` | `Resynchronizing security keys...` |
| | `e2eeDesyncHint` | `Tin nhắn sẽ tự hiển thị ngay khi khóa phiên khớp lại.` | `Message will appear automatically once session keys resync.` |
| | `e2eeDesyncRetryAction` | `Thử đồng bộ lại` | `Retry key sync` |
| **SQLite VFS, Backup & LAN QR (`US-032`)** | `storageSecurityTitle` | `Bảo mật & Dữ liệu Cục bộ` | `Local Storage & Security` |
| | `storageDbEncryptedLabel` | `CSDL SQLite đã mã hóa (OS Keychain)` | `Encrypted SQLite DB (OS Keychain)` |
| | `storageDbEncryptAction` | `Bật Mã hóa CSDL Cục bộ` | `Enable Local DB Encryption` |
| | `storageDbMigratingProgress` | `Đang mã hóa CSDL tại chỗ ({percent}%) — vui lòng không tắt ứng dụng.` | `Encrypting database in place ({percent}%) — please keep the app open.` |
| | `storageDbUnlockTitle` | `Mở khóa CSDL cục bộ` | `Unlock local database` |
| | `backupWizardTitle` | `Sao lưu & Khôi phục Mã hóa` | `Encrypted Backup & Restore` |
| | `backupTabExport` | `Xuất sao lưu` | `Export backup` |
| | `backupTabImport` | `Nhập sao lưu` | `Import backup` |
| | `backupPassphraseLabel` | `Mật khẩu khôi phục` | `Recovery passphrase` |
| | `backupPassphraseConfirmLabel` | `Xác nhận mật khẩu khôi phục` | `Confirm recovery passphrase` |
| | `backupPassphraseWarning` | `Nếu quên mật khẩu này, tệp sao lưu sẽ không thể khôi phục.` | `If you lose this passphrase, the backup cannot be recovered.` |
| | `backupInvalidPassphrase` | `Mật khẩu khôi phục không đúng hoặc tệp sao lưu bị hỏng.` | `Invalid recovery passphrase or corrupted backup file.` |
| | `lanTransferTitle` | `Chuyển lịch sử qua LAN (QR)` | `LAN History Transfer (QR)` |
| | `lanTransferSendRole` | `Gửi từ thiết bị này` | `Send from this device` |
| | `lanTransferReceiveRole` | `Nhận trên thiết bị mới` | `Receive on new device` |
| | `lanTransferSasLabel` | `Mã đối chiếu SAS` | `SAS verification code` |
| | `lanTransferSasConfirm` | `Mã trùng khớp — Bắt đầu nhận` | `Codes match — Start transfer` |
| | `lanTransferSasMismatch` | `Mã đối chiếu SAS không khớp — đã hủy ghép đôi an toàn.` | `SAS code mismatch — pairing safely canceled.` |
| | `lanTransferChunkProgress` | `Đang chuyển {percent}% ({done}/{total} khối)` | `Transferring {percent}% ({done}/{total} chunks)` |
| | `lanTransferInterrupted` | `Kết nối LAN bị gián đoạn tại {percent}% ({done}/{total} khối). Dữ liệu hiện tại trên thiết bị vẫn an toàn.` | `LAN transfer interrupted at {percent}% ({done}/{total} chunks). Existing device data remains intact.` |
| | `lanTransferResumeAction` | `Nối lại từ {percent}%` | `Resume from {percent}%` |
| | `lanTransferRollbackAction` | `Hủy & Khôi phục sạch` | `Cancel & Clean Rollback` |
| | `lanTransferRollbackDone` | `Đã hủy và dọn sạch dữ liệu tạm — CSDL hiện tại nguyên vẹn.` | `Transfer canceled and staging cleaned — existing DB intact.` |
| **Low Storage `< 50 MB` (`US-031` AC#3)** | `storageLowBannerTitle` | `Bộ nhớ thiết bị sắp đầy (còn {freeMb} MB < 50 MB)` | `Device storage critically low ({freeMb} MB < 50 MB free)` |
| | `storageLowKeepTextNotice` | `Giữ nguyên 100% lịch sử tin nhắn văn bản — chỉ xóa bộ đệm media tạm.` | `100% of text messages are preserved — only temporary media cache is cleared.` |
| | `storageLowClearCacheAction` | `Dọn nhanh bộ đệm media ({reclaimMb} MB)` | `Quick-clear media cache ({reclaimMb} MB)` |
| | `storageLowCacheClearedNotice` | `Đã giải phóng {freedMb} MB bộ đệm media tạm (giữ nguyên 100% tin nhắn văn bản).` | `Freed {freedMb} MB of temporary media cache (100% of text messages preserved).` |
| **Telemetry & QUIC / Geo (`US-043`..`US-045`)** | `telemetryOptInTitle` | `Chia sẻ chỉ số kỹ thuật ẩn danh (Zero-PII)` | `Share anonymous technical metrics (Zero-PII)` |
| | `telemetryOptInSubtitle` | `Tự nguyện (mặc định Tắt). Không bao giờ gửi nội dung chat, tài khoản hay IP cá nhân.` | `Opt-in (Off by default). Never sends chat content, account IDs, or personal IPs.` |
| | `telemetryPreviewAction` | `Xem mẫu dữ liệu gửi đi` | `Preview sample payload` |
| | `transportBadgeQuic` | `QUIC` | `QUIC` |
| | `transportBadgeWss` | `WSS` | `WSS` |
| | `transportSmartHeartbeatLabel` | `Smart Heartbeat NAT: {seconds}s` | `Smart Heartbeat NAT: {seconds}s` |
| | `mediaRegionAutoLabel` | `Tự động ({region})` | `Auto ({region})` |
| | `mediaRegionFailoverNotice` | `Đã chuyển sang vùng media dự phòng ({region}).` | `Switched to backup media region ({region}).` |

---

### 6.5. Danh Mục Tự Kiểm Tra Tuân Thủ UI/UX & A11y Giai Đoạn 4 (DoD cho `WP-39`, `WP-40`, `WP-42`, `WP-43`)

- [ ] **E2EE & SFU SFrame (`US-033`)**: Kiểm thử Widget Test xác minh bật E2EE theo hội thoại, huy hiệu khóa E2EE & chip SFrame trên `GroupCallPage`, `SafetyNumberDialog` đủ **12 nhóm 5 chữ số + `QrMatrixPainter`** (quiet zone trắng `16dp` ở cả Light/Dark), `E2eeKeyChangeBanner` hiện đủ 2 nút hành động, và `E2eeDesyncMessageCard` hiển thị `"Đang đồng bộ lại khóa bảo mật..."` + nút `"Thử đồng bộ lại"` với **0 ký tự rác / ciphertext thô**.
- [ ] **Encrypted SQLite, Backup & QR LAN Transfer (`US-032`)**: Xác minh luồng Encrypt-in-Place (giữ nguyên tin nhắn + FTS5), Backup Export/Import yêu cầu mật khẩu khôi phục & báo `%`, LAN Transfer hiện QR + mã SAS 6 số + thanh tiến trình chunk `64 KiB`, và kiểm thử kịch bản **gián đoạn ở `60%`** hoạt động đúng cả 2 nhánh (`Nối lại từ 60%` và `Hủy & Khôi phục sạch (Rollback)` không hỏng DB).
- [ ] **Low Storage `< 50 MB` (`US-031` AC#3)**: Xác minh `LowStorageBanner` hiện khi `< 50 MB`, khẳng định rõ **giữ nguyên 100% tin nhắn văn bản**, nút `"Dọn nhanh bộ đệm media"` chạy thành công và báo số MB đã giải phóng.
- [ ] **Telemetry Opt-in & QUIC / Geo-Region (`US-043`..`US-045`)**: Xác minh `SwitchListTile.adaptive` Telemetry mặc định **`false`**, có xem mẫu JSON Zero-PII; pill `QUIC`/`WSS` + `Geo-Region` nằm gọn không làm phình AppBar hay `SfuVideoGrid` ở cả 3 breakpoints (`390×844`, `900×700`, `1280×800`).
- [ ] **WCAG 2.2 AA, `.adaptive`, `0` Package Mới & FSD 6 Tầng**: Tương phản chữ `>= 4.5:1`, QR `19.32:1`, hit target Mobile `>= 48×48dp` & Desktop `>= 32×32dp`, đủ `Semantics` labels & `liveRegion` cho cả 4 cụm mới, **0 thay đổi `client/pubspec.yaml`**, toàn bộ tệp Dart `<= 400` dòng, hàm `<= 60` dòng, `dart format -l 100`, `flutter analyze --fatal-infos --fatal-warnings`, và `check-dependency-policy.{ps1,sh}` đạt `0` vi phạm.

---

## 7. Wave 4.1 UX Polish & Anti-UUID Redesign

Bổ sung chuẩn tương tác và khắc phục triệt để 2 lỗi nghiêm trọng + rò rỉ raw UUID trên toàn bộ màn hình Chat & Video Call:

1. **Triệt tiêu Raw UUID & Chuẩn hóa Avatar / Thời gian**:
   - Mọi tiêu đề hội thoại, thanh tiêu đề `ChatRoomAppBar`, màn hình `CallPage` / `GroupCallPage` và `GroupDetailsPage` bắt buộc đi qua `safeConversationTitle` + `AppAvatar` (`app_avatar.dart`) + `formatConversationTime` (`app_formatters.dart`); **không bao giờ** hiển thị UUID thô hay `"Phòng <uuid>"`.
   - Sửa lỗi `GroupDetailsPage` quay vòng vô hạn khi mở chi tiết nhóm: đảm bảo chuyển trạng thái rõ ràng từ `Loading` sang `Populated` hoặc `Error` (kèm nút `"Thử lại"`), không kẹt spinner.
2. **Ended Call Auto-Return (`1.5s`) & Sửa Lỗi Close Call Hiện ID**:
   - Khi cuộc gọi chuyển sang trạng thái kết thúc (`Ended`), hiển thị `AppAvatar` + tên hiển thị sạch của đối phương/nhóm (tuyệt đối không lộ `peerId`/`callId` khi đóng), thời lượng cuộc gọi (`callEndedDurationLabel`), thông báo `callPhaseReturning` (`"Đang quay về phòng chat..."`), nút `Gọi lại` (`callActionRedial`) và tự động quay về phòng chat sau **`1.5s`** (hoặc ngay lập tức khi bấm `Đóng`).
3. **`@username` Picker cho Hội thoại & Thêm Thành viên**:
   - Luồng tạo trò chuyện 1-1 / tạo nhóm / thêm thành viên sử dụng bộ chọn tìm kiếm theo `@username` và `displayName` kèm `AppAvatar`, loại bỏ yêu cầu nhập UUID thủ công.
4. **Message Grouping & Date Separators**:
   - Trong `MessageBubbleList`, các tin nhắn liên tiếp cùng người gửi trong cùng một ngày (`isSameCalendarDay`) được gom cụm gọn gàng (chỉ hiển thị avatar/tên ở đầu cụm, bo góc liền mạch, `formatMessageClockTime` `HH:mm`), tách ngày bằng `formatDateSeparator` (`Hôm nay`, `Hôm qua`, `dd/MM/yyyy`).

---

## 8. Wave 4.2 — Global Active-Call Bar, Call Stage Remote Indicators, Smart Re-entry & Contacts Direct Calling

Mở rộng trải nghiệm gọi thoại/video 1-1 và họp nhóm SFU theo tiêu chuẩn đa nhiệm mượt mà trên Mobile & Desktop:

1. **Tách biệt trạng thái Media đối phương (`RemoteCallMediaState`) trên `CallVideoSurface`**:
   - Trạng thái micro, camera và Audio-First của đối phương (`session.remoteMedia`) tách biệt hoàn toàn với bộ điều khiển cục bộ (`session.controls`).
   - `CallVideoSurface` ẩn luồng video đối phương khi `!remoteCameraEnabled` hoặc `remoteAudioFirstFallbackActive` mà vẫn giữ nguyên khung PiP và thanh điều khiển cục bộ; đồng thời hiển thị badge trạng thái đối phương rõ ràng (`callRemoteMicMuted`, `callRemoteCameraOff`, `callRemoteAudioFirst`).
2. **Thanh gọi nổi toàn cục (`ActiveCallReturnBar`) & Thu nhỏ cuộc gọi không ngắt kết nối**:
   - `CallPage` (`CallStageAppBar`) và `GroupCallPage` (`GroupCallAppBar`) bổ sung nút **Thu nhỏ cuộc gọi** (`Icons.keyboard_arrow_down_rounded`, tooltip `callActionMinimize`) và phím tắt `Escape` (khi không nhập văn bản) giúp quay về màn hình trước mà **không** gọi `hangup()` / `leaveCall()`. `GroupCallAppBar` đồng thời hiển thị bộ đếm thời lượng `MM:SS` (`CallLiveDurationText`) khi đã kết nối.
   - Tại shell toàn cục trong `router.dart` (`_LocalThemeShell`), khi đã đăng nhập và đang ở tuyến ngoài `/calls/...`, nếu tồn tại cuộc gọi nhóm SFU hoặc cuộc gọi 1-1 đang hoạt động thì tự động hiển thị `ActiveCallReturnBar` độ tương phản cao phía trên mọi màn hình (ưu tiên nhóm SFU trước 1-1), kèm `MediaQuery.removePadding(removeTop: true)` cho nội dung bên dưới:
     - Hiển thị avatar, biểu tượng thoại/video/nhóm, tên sạch (chặn raw UUID), thời lượng `MM:SS` theo `Timer.periodic(1s)` (không dùng animation lặp vô hạn), gợi ý `callBannerTapToReturn`.
     - Cuộc gọi đang đến (`incomingRinging`): nút nhanh Nghe thoại, Nhận video (nếu video) và Từ chối.
     - Cuộc gọi đang gọi / đang kết nối: nút tắt/bật mic nhanh và nút kết thúc nhanh; chạm vào thanh để quay thẳng lại `/calls/:id` (`?group=1` với nhóm SFU).
     - Tự động ẩn khi chưa đăng nhập, khi đang ở `/calls/...`, hoặc khi phiên ở trạng thái `idle`/`ended`/`kicked`.
3. **Smart Re-entry & Chống xung đột cuộc gọi**:
   - Từ `ChatRoomPage`, menu ngữ cảnh của `AdaptiveWorkspaceShell` và kết quả tìm kiếm của `ContactsPage`: nếu người dùng bấm gọi trên **chính hội thoại đang có cuộc gọi sống**, ứng dụng quay thẳng về màn hình cuộc gọi hiện tại thay vì tạo cuộc gọi trùng gây lỗi Conflict.
   - Nếu đang có cuộc gọi sống ở **hội thoại khác**, hiển thị `SnackBar` (`callBannerOtherCallActive`) kèm nút hành động `callActionReturnToCall` để chuyển ngay về cuộc gọi đang mở.
   - `AppCallCoordinator` tự động điều hướng trên cả pha `outgoingRinging` (có chống double-push theo đường dẫn hiện tại).
4. **Gọi nhanh trực tiếp từ `ContactsPage`**:
   - Mỗi dòng kết quả tìm kiếm người dùng trên `ContactsPage` bổ sung nút **Gọi thoại** (`Icons.call_outlined`) và **Gọi video** (`Icons.videocam_outlined`), dùng chung luồng tạo/mở hội thoại 1-1 và cơ chế Smart Re-entry.

---

## 9. Wave 5 End-to-End Screen Redesign Blueprint

Áp dụng trọn vẹn **Wave 5 Unified Visual Design System v2** ([ui-ux-design-system.md §10](./ui-ux-design-system.md#10-wave-5-unified-visual-design-system-v2-5-os-production-overhaul)) lên toàn bộ 9 nhóm màn hình của ứng dụng, bảo đảm **đủ 5 trạng thái giao diện (`Loading / Empty / Populated / Partial / Error`)**, cảm giác bản địa 5 OS, và tương thích 100% với bộ 178 tests hiện hữu.

---

### 9.1. Nhóm 1 — Auth Suite (`LoginPage`, `RegisterPage`, `ForgotPasswordPage`, `ResetPasswordPage`, `ChangePasswordPage`)

#### Wireframe ASCII (Centered Tonal Card — Mobile & Desktop)
```text
+--------------------------------------------------+
| Chat & Video Call                                |  <- AppBar (surface #F8FAFC / #151A23)
+--------------------------------------------------+
|                                                  |
|        ┌────────────────────────────────┐        |  <- Card (surfaceContainerLowest,
|        │         ( 💬 Brand )           │        |     maxWidth: 420dp / 440dp Register,
|        │           Đăng nhập            │        |     border 1dp outlineVariant)
|        │                                │        |
|        │ ┌────────────────────────────┐ │        |  <- AppNoticeBanner(inlineCard)
|        │ │ ℹ Phiên cũ đã đăng xuất [×]│ │        |     thay 3 private notice box cũ!
|        │ └────────────────────────────┘ │        |
|        │                                │        |
|        │ [ 👤 Tên đăng nhập hoặc Email ]│        |  <- InputDecorationTheme thống nhất
|        │ [ 🔒 Mật khẩu            [👁] ]│        |     (textInputAction: next -> done)
|        │                                │        |
|        │ [          Đăng nhập          ]│        |  <- FilledButton (height >= 44-48dp)
|        │                                │        |
|        │  Quên mật khẩu?    Đăng ký TK  │        |
|        └────────────────────────────────┘        |
+--------------------------------------------------+
```

#### Đặc tả Tương tác & 5 Trạng thái UI (`Auth Suite`)
- **Chuẩn hóa**: Xóa bỏ hoàn toàn `_TonalNoticeBox`, `_RegisterNoticeBox`, `_buildNotice` và thay bằng `AppNoticeBanner(variant: inlineCard)` (`info`/`warning`/`error`/`success`). Toàn bộ ô mật khẩu có toggle ẩn/hiện (`Icons.visibility`/`visibility_off`) đạt `>= 48dp` Mobile / `>= 36dp` Desktop. Vừa gọn khung `800×600` Desktop mà không tràn, có `AdaptiveScrollbar` cho màn hình nhỏ.

| Trạng thái | Hành vi Cụ thể |
| :--- | :--- |
| **`Loading`** | Nút submit (`Đăng nhập` / `Tạo tài khoản` / `Đổi mật khẩu`) khóa chống double-submit và hiện `AdaptiveLoadingIndicator(size: 18)` ở trung tâm nút; giữ nguyên nội dung các ô đang nhập. |
| **`Empty`** | Form sẵn sàng nhập với label rõ ràng, không hiện lỗi trước khi người dùng bấm gửi hoặc tương tác; tự động focus hợp lý không cướp focus gây khó chịu cho Screen Reader. |
| **`Populated`** | Nhấn `Enter` chuyển qua `next` → `done` và gọi `_submit()`; đăng nhập/đăng ký thành công chuyển thẳng `AppRoutes.home`; đổi/đặt lại mật khẩu hiện `AppNoticeBanner(tone: success)` rõ ràng. |
| **`Partial / Degraded`** | Khi bị `forceLogoutBannerKey` (`SESSION_REVOKED` / `SESSION_COMPROMISED`), hiện `AppNoticeBanner(tone: info/warning)` có nút đóng; khi mạng chập chờn vẫn giữ dữ liệu form người dùng đã điền. |
| **`Error`** | Lỗi trường hợp lệ (trống, sai định dạng, xác nhận mật khẩu lệch) gắn ngay dưới trường form; lỗi từ máy chủ (`errorMessage`) hiện bằng `AppNoticeBanner(tone: error, liveRegion: true)` ở đầu card. |

---

### 9.2. Nhóm 2 — Mobile 4-Tab (`< 720px`) & Desktop 3-Pane Workspace Shell (`720..1099px` / `>= 1100px`)

#### Wireframe ASCII (Surface Ladder 5 Bậc Thấy Rõ Ranh Giới)
```text
[Mobile < 720px]                          [Desktop >= 1100px — 3-Pane Surface Ladder]
+----------------------------------+      +------+--------------------+-------------------------------+--------------------+
| Hội thoại                    [+] |      | Rail | Hội thoại   [⌘K][+]| Phòng Chat / Welcome Detail   | Thông tin      [×] |
| [🔍 Tìm nhanh...            [×]] |      | Bậc1 | [🔍 Tìm nhanh...  ]|   (Bậc 3: chatCanvasSurface   | (Bậc 2: surface    |
|----------------------------------|      |#EEF2 |--------------------|    #EDF2F8 / #0D1117)         |  #F8FAFC/#151A23)  |
| (AN) An Nguyễn             10:22 |      | [💬3]| [● An Nguyễn  10:22|                               |  (Avatar 56dp)     |
|      Đã gửi bản thiết kế    (2)  |      | Chat |    Đã gửi bản... 2]|        ┌──────────────┐       |  Nhóm Backend      |
|----------------------------------|      |      |--------------------|        │  (💬 72dp)   │       |  [🔒 E2EE Bật]     |
| (👥) Nhóm Backend          09:15 |      | [👥] | (👥) Nhóm Backend  |        │ Bắt đầu trò  │       |--------------------|
|      Minh: Test SFU xong         |      | D.bạ |    Minh: Test SFU  |        │   chuyện     │       | THÀNH VIÊN (12)    |
|----------------------------------|      |      |--------------------|        │ [Tạo HT]     │       | • Lan [OWNER]      |
| ● Trực tuyến    [⚡QUIC • ap-se] |      | [🔍] |                    |        │ [Tìm (Ctrl+K)]       | • Minh [ADMIN]     |
+----------------------------------+      | Tìm  |                    |        └──────────────┘       |--------------------|
| [💬3]   [👥]    [🔍]    [⚙]      |      | [⚙]  | ● Trực tuyến [QUIC]|                               | MEDIA GẦN ĐÂY      |
+----------------------------------+      +------+--------------------+-------------------------------+--------------------+
 ^ NavigationBar (Bậc 1)                   72dp        320dp (Bậc 2)          Expanded (Bậc 3)             300dp (Bậc 2)
```

#### Đặc tả Tương tác & 5 Trạng thái UI (`Workspace Shell`)
- **Surface Demarcation**: `NavRail` / `BottomBar` (Bậc 1) tách bằng `VerticalDivider(width: 1)` với `MasterPane` (Bậc 2), tách bằng `VerticalDivider(width: 1)` với `ChatCanvas` (Bậc 3), tách bằng `VerticalDivider(width: 1)` với `GroupInspectorPanel` (Bậc 2).
- **`AppSearchField`**: Đồng nhất giữa `ConversationListPage` (Mobile) & `ConversationMasterPane` (Desktop), tự hiện `Icons.close` khi có từ khóa, badge phím tắt **`⌘K`** trên macOS / **`Ctrl+K`** trên Win-Linux. `EmptyWorkspaceDetail` dùng `AppEmptyState` giữ nguyên `'Bắt đầu trò chuyện'`, `'Tạo hội thoại'`, `'Tìm kiếm (Ctrl+K)'`.

| Trạng thái | Hành vi Cụ thể |
| :--- | :--- |
| **`Loading`** | `ConversationSkeletonList` cố định `6` hàng cao `72dp` bằng khối tonal tĩnh (0 CLS, 0 shimmer lặp vô hạn). |
| **`Empty`** | (a) Danh sách hội thoại trống: `AppEmptyState` giữ đúng chuỗi `'Chưa có cuộc trò chuyện nào.'` + CTA `'Tạo hội thoại'`, `'Nhập mã mời'`, `'Làm mới'`. (b) Lọc cục bộ 0 kết quả: `AppEmptyState(compact: true)` kèm nút `'Tìm sâu trong tin nhắn FTS5'`. (c) Desktop chưa chọn phòng: `EmptyWorkspaceDetail`. |
| **`Populated`** | `ConversationMasterTile` bo `12dp`, mục đang chọn tô `secondaryContainer`/`onSecondaryContainer`, hover `hoverSurface`, badge unread `tabularFigures`, phím mũi tên `Up/Down/Enter`, chuột phải/nhấn giữ mở `showAdaptiveActionMenu`. |
| **`Partial / Degraded`** | Ngoại tuyến / Đang bảo trì (`draining`): hiện `AppNoticeBanner(tone: warning, variant: inlineCard)` ngay dưới thanh tìm kiếm + `MasterConnectionFooter` đổi icon/màu + giữ nguyên đọc & tìm FTS5 cục bộ. Nếu `< 50 MB`, hiện `LowStorageBanner` (xây trên `AppNoticeBanner(tone: storageCritical)`). |
| **`Error`** | `AsyncError` hiển thị `AppErrorState` kèm `resolveCoreErrorMessage(error)` và nút `'Thử lại'` gọi `onRefresh()`. |

---

### 9.3. Nhóm 3 — Chat Room + Grouped Bubbles + Media Cards + Smart Composer

#### Wireframe ASCII (`ChatRoomPage` trên `chatCanvasSurface` Tinted)
```text
+-------------------------------------------------------------------+
| [<-] (👥) Nhóm Backend [🔒E2EE]     [📹 Họp nhóm SFU] [🔍][⚑][ℹ] |  <- ChatRoomAppBar (surface)
+-------------------------------------------------------------------+
| [AppNoticeBanner: LowStorage / E2EE KeyChange / Removed (nếu có)] |  <- topStrip thống nhất
+-------------------------------------------------------------------+
|                         ( Hôm nay )                               |  <- Timeline chip (surfaceContainerHigh)
|      ┌─────────────────────────────────┐                          |
|      │ Minh                            │                          |  <- isFirstInGroup: tên tác giả
|      │ Mình vừa gửi ảnh chụp DPI mới!  │  [✎][↩][📋][⚑]          |  <- Incoming (#FFFFFF + border #D5DEE9)
|      │                            10:14│  ^ Hover Toolbar Desktop |     & khoảng cách nội cụm 2dp
|      └─────────────────────────────────┘                          |
| (MN) ┌─────────────────────────────────┐                          |  <- Avatar neo ĐÁY (isLastInGroup)
|      │ [🖼] report_dpi_150.png         │                          |     khớp đuôi bong bóng 4dp!
|      │      2.4 MB                     │                          |  <- Media Card phân cấp rõ
|      │                            10:14│                          |
|      └─────────────────────────────────┘                          |
|                    (Khoảng tách cụm 10dp)                         |
|                                 ┌───────────────────────────────┐ |
|                                 │ Đã nhận, chữ nét lắm!         │ |  <- Outgoing (#D4E7FF / #0B2545 Light)
|                                 │          (đã chỉnh sửa) 10:15✓│ |     (#1A457A / #EAF2FF Dark)
|                                 └───────────────────────────────┘ |
|                                                        [↓ Mới nhất]| <- Pill nổi khi cuộn lên > 180dp
+-------------------------------------------------------------------+
| [📎]  [ Nhập tin nhắn...                                  ]  [➤]  |  <- Smart Composer (Bậc 1)
+-------------------------------------------------------------------+     [➤] tonal mờ khi rỗng -> primary khi có text
```

#### Đặc tả Tương tác & 5 Trạng thái UI (`ChatRoomPage`)
- **Banners hợp nhất**: `room.conversationRemoved`, `room.errorMessage`, `E2eeKeyChangeBanner` và `LowStorageBanner` dùng chung ngôn ngữ `AppNoticeBanner(variant: topStrip)` gọn gàng, 0 `MaterialBanner` nặng nề, 0 `Text` đỏ trần.
- **Smart Composer**: `ValueListenableBuilder<TextEditingValue>` chỉ rebuild nút Gửi; `IconButton(Icons.send)` luôn có mặt trong cây widget; `Enter` gửi / `Shift+Enter` xuống dòng trên Desktop.

| Trạng thái | Hành vi Cụ thể |
| :--- | :--- |
| **`Loading`** | Khung giữa hiện `AdaptiveLoadingIndicator` trên `chatCanvasSurface`; AppBar & `MessageComposerBar` cố định vị trí tránh nhảy layout; khi tải tin cũ hơn hiện nút trạng thái `'Đang tải...'` ở đầu danh sách. |
| **`Empty`** | Hiển thị Welcome Card (`AppEmptyState` với `AppAvatar(radius: 32)`, tiêu đề phòng, chip E2EE nếu bật, giữ nguyên văn bản `'Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'`). |
| **`Populated`** | Tin nhắn nhóm cụm (`3 phút`, cùng ngày), avatar đối phương neo đáy cụm (`isLastInGroup`), dải phân cách ngày (`Hôm nay`/`Hôm qua`/`dd/MM/yyyy`), `CallEventBubble`, `E2eeDesyncMessageCard`, hover toolbar & context menu hoạt động mượt. |
| **`Partial / Degraded`** | (a) Ngoại tuyến: tin mới hiện icon `Icons.schedule` (`Đang gửi...`), nút `Họp nhóm SFU` vô hiệu hóa. (b) Outbox lỗi `FAILED`: hiện `Gửi thất bại` + nút `Thử lại`; `FAILED_NO_PERMISSION` ẩn `Thử lại`. (c) Media hết hạn hiện thẻ `errorContainer` `MEDIA_EXPIRED`. (d) `conversationRemoved`: `AppNoticeBanner(tone: warning)` khóa composer & khóa nút gọi. |
| **`Error`** | `room.errorMessage != null` hiển thị `AppNoticeBanner(tone: error, liveRegion: true)` có nút `'Thử lại'` / `'Đóng'`, không xóa nội dung đang soạn trong composer. |

---

### 9.4. Nhóm 4 — Unified 1-1 & Group SFU Call Stage + `ActiveCallReturnBar`

#### Wireframe ASCII (Đồng Bộ 100% Sân Khấu Tối `callStageSurface` & Circular Control Dock)
```text
[Global ActiveCallReturnBar — trên mọi màn hình khi thu nhỏ cuộc gọi]
+----------------------------------------------------------------------+
| ● (AV) Nhóm Backend · 04:18  — Chạm để quay lại        [🎤]  [📞]   | <- #166534/#14532D, nút tròn >=44-48dp Mobile
+----------------------------------------------------------------------+

[CallPage 1-1 P2P — callStageSurface #0F1419]       [GroupCallPage SFU 3-16 — CÙNG callStageSurface #0F1419]
+----------------------------------------+          +----------------------------------------------------+----------------+
| [⌄] Gọi video                [👤+]     |          | [⌄] Nhóm Backend                  [🔒SFrame][12/16]| Thành viên (12)|
|     Đang kết nối · 04:18               |          |     04:18 · ap-southeast                      [👥] | (callSidebar   |
+----------------------------------------+          +----------------------------------------------------|  #151B23)      |
|  [AppNoticeBanner(tone: callStage)]    |          |  [AppNoticeBanner(tone: callStage / reconnecting)] | 🔊 Minh        |
|                             ┌────────┐ |          |  ┌──────────────┐ ┌──────────────┐ ┌──────────────┐| 🎤 Hùng (Bạn)  |
|                             │ Local  │ |          |  │█ 🔊 Minh    █│ │  (AppAvatar) │ │  (AppAvatar) │| 🔇 Lan [4G↓]   |
|       (Remote Video /       │  PiP   │ |          |  │█ [Texture]  █│ │  🔇 Lan [4G↓]│ │  🎤 Thảo     │| ⏸  Nam         |
|        AppAvatar 48dp +     │ 16dp r │ |          |  └──────────────┘ └──────────────┘ └──────────────┘| ...            |
|        Peer Name + Timer)   └────────┘ |          |  ┌──────────────┐ ┌──────────────┐ ┌──────────────┐|                |
|                                        |          |  │  [Texture]   │ │  [Texture]   │ │  ⏸ Trang 2   │|                |
|    [🔇 Đối phương tắt mic] (pills)     |          |  └──────────────┘ └──────────────┘ └──────────────┘| [+ Mời thêm]   |
|                                        |          |                     1 / 2                          |                |
|  ┌──────────────────────────────────┐  |          |  ┌──────────────────────────────────────────────┐  |                |
|  │ (🎤)  (📹)  (🔄)  (🔊)   (📞🔴) │  |          |  │ (🎤) (📹) (🔄) (🔊) (🖥) (👤+)  (📞🔴)       │  |                |
|  │ Tắt   Tắt   Lật   Loa    Kết     │  |          |  │ Tắt  Tắt  Lật  Loa  Chia  Mời    Kết         │  |                |
|  │ mic   cam   cam   ngoài  thúc    │  |          |  │ mic  cam  cam  ngoài sẻ   thêm   thúc        │  |                |
|  └──────────────────────────────────┘  |          |  └──────────────────────────────────────────────┘  |                |
+----------------------------------------+          +----------------------------------------------------+----------------+
  ^ AppCallControlDock (#18202A) + AppCallActionButton (48dp Mobile / 44dp Desktop + nhãn L10n bên dưới)
```

#### Đặc tả Tương tác & 5 Trạng thái UI (`CallPage`, `GroupCallPage` & `ActiveCallReturnBar`)
- **Đồng nhất tuyệt đối**: `CallPage` (1-1), `GroupCallPage` (SFU), `ScreenShareStage`, `CallEndedSummaryCard`, `GroupCallEmptyWaitingView`, `GroupCallCapacityOrErrorView`, và `GroupCallParticipantSidebar` đều chạy trên hệ màu tối sân khấu (`callStageSurface`, `callTileSurface`, `callDockSurface`, `callSidebarSurface`).
- **Tách trạng thái đối phương & Smart Re-entry**: Giữ nguyên toàn bộ hành vi Wave 4.2 (`session.remoteMedia` tách khỏi `controls`, `Escape`/nút `keyboard_arrow_down_rounded` thu nhỏ không ngắt máy, `ActiveCallReturnBar` ưu tiên SFU trước 1-1, `handleActiveCallGuard` chống xung đột).

| Trạng thái | Hành vi trên `CallPage` & `GroupCallPage` |
| :--- | :--- |
| **`Loading`** | (a) `CallPage` `outgoingRinging`/`connecting`: `CallVideoSurface` tối hiện `AppAvatar` + phụ đề pha + `AppCallControlDock` sẵn sàng `Kết thúc`. (b) `GroupCallPage` `joining`: `AdaptiveLoadingIndicator` sáng trên `callStageSurface` + chuỗi `callGroupJoining`, giữ sẵn dock `Kết thúc`. |
| **`Empty`** | `GroupCallEmptyWaitingView` nằm trong thẻ tối `callTileSurface` (`AppEmptyState(onDarkStage: true)`) hiển thị `AppAvatar(isGroup: true)`, thông điệp `callGroupEmptyWaiting`, bộ đếm ngược `60s` (`tabularFigures`) và nút `Mời thêm`. |
| **`Populated`** | (a) 1-1: remote `Texture` + local PiP góc phải + remote badges (`micMuted`, `cameraOff`, `audioFirst`) + dock 5 nút tròn (`IncomingCallControls` có 2–3 nút tròn: Từ chối đỏ, Nghe thoại, Nghe video xanh). (b) Nhóm SFU: `SfuVideoGrid` (`4` ô Mobile `1 / 3` / `9` ô Desktop `1 / 2`) hoặc `ScreenShareStage`, mỗi ô tắt cam hiển thị `AppAvatar`, sidebar tối `Thành viên (N)`, dock 7 nút tròn. |
| **`Partial / Degraded`** | `RECONNECT_MEDIA` (`CallReconnectingBanner` / `ReconnectingSfuBanner`), `Audio-First` (riêng ô mạng yếu & banner toàn cục), `WaylandWaitingBanner`, `E2eeKeyChangeBanner` — tất cả hiển thị bằng `AppNoticeBanner(tone: callStage / warning / e2ee)` tương phản cao trên nền tối, không đóng cuộc gọi. |
| **`Error`** | (a) `GroupCallCapacityOrErrorView` (`ROOM_CAPACITY_REACHED` 16/16 hoặc lỗi SFU): thẻ tối `callTileSurface` dùng `AppErrorState(onDarkStage: true)` với 2 nút `Thử lại` & `Quay về phòng chat`. (b) `PEER_KICKED`: đóng sạch media & hiện `SnackBar` nổi. (c) `CallPage` `ended`: `CallEndedSummaryCard` tối gọn + auto-return `1.5s` + nút `Gọi lại` / `Đóng`. |

#### 9.4.5. Trải nghiệm Khôi phục & Quay lại Cuộc gọi Sau Khi Tắt/Mở lại App (Call Recovery & Rejoin — 5 OS)

Xử lý dứt điểm trải nghiệm khi một bên bất ngờ tắt ứng dụng (*swipe-kill / Quit*) hoặc rớt kết nối giữa cuộc gọi đang diễn ra mà không để lại cuộc gọi ma (*zombie call*), không tự bật mic/camera bất ngờ, và đồng bộ toàn diện trên cả **5 hệ điều hành**:

##### A. Wireframe ASCII — Khôi Phục 1-1 P2P (Cửa Sổ Chờ `20s`) & Banner Tham Gia Lại SFU
```text
[Bên B ở lại 1-1 — khi WS A ngắt (< 1s)]              [Bên A mở lại app trong <= 20s — Auto-Recover]
+----------------------------------------+            +----------------------------------------+
| [⌄] Gọi video                [👤+]     |            | [⌄] Gọi video                          |
|     Đang kết nối lại · 04:18           |            |     Đang kết nối lại · 04:21           |
+----------------------------------------+            +----------------------------------------+
| [⏳ Đối phương đang kết nối lại...]    | <- topStrip| [⏳ Đang kết nối lại cuộc gọi...]      |
+----------------------------------------+  callStage +----------------------------------------+
|                                        |            |                                        |
|          (AppAvatar / Video cuối)      |            |          (AppAvatar / Tên sạch)        |
|               An Nguyễn                |            |               Minh Kỹ sư               |
|           Đang kết nối lại...          |            |     Đang khôi phục âm thanh/video...   |
|                                        |            |                                        |
|  ┌──────────────────────────────────┐  |            |  ┌──────────────────────────────────┐  |
|  │ (🎤)  (📹)  (🔄)  (🔊)   (📞🔴) │  |            |  │ (🎤)  (📹)  (🔄)  (🔊)   (📞🔴) │  |
|  │ Tắt   Tắt   Lật   Loa    Kết     │  |            |  │ Tắt   Tắt   Lật   Loa    Kết     │  |
|  │ mic   cam   cam   ngoài  thúc    │  |            |  │ mic   cam   cam   ngoài  thúc    │  |
|  └──────────────────────────────────┘  |            |  └──────────────────────────────────┘  |
+----------------------------------------+            +----------------------------------------+
  * Nút Đỏ [Kết thúc] luôn bấm được ngay!               * Xong ICE_RESTART -> tự về pha active!

[Bên A mở lại app khi phòng Nhóm SFU vẫn còn mở — ActiveSfuRoomBanner trên Workspace]
+----------------------------------------------------------------------+
| (👥) Cuộc gọi nhóm đang diễn ra · Nhóm Backend (5/16)                | <- AppNoticeBanner(tone: info)
|      Chưa bật mic/camera — chọn Tham gia lại nếu muốn quay về phòng  |    (KHÔNG tự động kéo vào!)
|                                       [ Tham gia lại ]   [ Bỏ qua ]  |
+----------------------------------------------------------------------+
```

##### B. Luồng UX 2 Phía Cho Cuộc Gọi 1-1 P2P (Cửa Sổ Chờ `20s`) & Notification Android `41001`
1. **Bên B (đang ở lại cuộc gọi khi bên A tắt app / rớt WS)**:
   - Trong **`< 1s`** kể từ lúc WS của thiết bị A ngắt, máy chủ giữ phiên `Active` trong cửa sổ tối đa **`20s`** và gửi sự kiện `CallPeerReconnecting` (`PEER_RECONNECTING`) tới B.
   - Màn hình B **giữ nguyên sân khấu `callStageSurface`** (không đóng cuộc gọi đột ngột), chuyển pha `CallUiPhase.reconnecting` nhẹ nhàng và hiển thị `AppNoticeBanner(tone: callStage, variant: topStrip, isLoading: true, liveRegion: true)` với chuỗi `L10nKeys.callPeerReconnectingBanner` (**`"Đối phương đang kết nối lại..."`**).
   - **Quyền chủ động của B**: Nút Đỏ `Kết thúc` (`callDangerSurface`) trong `AppCallControlDock` (và trên `ActiveCallReturnBar` nếu B đang thu nhỏ) **luôn hoạt động tức thì** để B có thể cúp máy ngay nếu không muốn chờ `20s`.
   - **Hết cửa sổ `20s`**: Nếu A không quay lại và không gửi tín hiệu `CallIceRestart` xác nhận khôi phục, máy chủ đóng phiên sạch với lý do `PEER_DISCONNECTED`; B tự chuyển sang `CallEndedSummaryCard` hiển thị tên đối phương sạch (**0 UUID thô**), thời lượng cuộc gọi, lý do kết nối gián đoạn qua khóa **`L10nKeys.callEndedPeerDisconnected`** (ví dụ `"Kết nối đối phương đã bị gián đoạn"`), nút `Gọi lại` / `Đóng` và tự quay về phòng chat sau `1.5s`.
2. **Bên A (mở lại app trong vòng `20s`) — 2-Way `CallIceRestart` (Audio + Video/TURN)**:
   - Ngay khi cold-start khôi phục kết nối WS, `core-sdk` gọi `GET /api/v1/calls/active` (**endpoint thuần chỉ-đọc**, không tự đánh dấu khôi phục trên server; chỉ khung `CallIceRestart` gửi qua WSS mới xác nhận khôi phục thành công tại server) và phát sự kiện `ACTIVE_CALL_RECOVERY` cho phiên 1-1 thuộc thiết bị này.
   - Ứng dụng A tự nạp `CallSessionView(phase: CallUiPhase.reconnecting)` với tên đối phương/phòng sạch (đi qua `safeConversationTitle` — 0 UUID thô), **tải lại cấu hình ICE/TURN + cấp phát lại `localTextureId` / `remoteTextureId` cho cuộc gọi video** khi khởi tạo WebRTC `ICE_RESTART` Offer (`CallIceRestart(isAnswer: false)`), bật lại `CallForegroundService` trên Android (khi app đã ở foreground), và **tự động điều hướng thẳng về `CallPage` (`/calls/:callId`)** kèm `AppNoticeBanner(tone: callStage, variant: topStrip, isLoading: true, liveRegion: true)` với chuỗi `L10nKeys.callRecoveringLocalBanner` (**`"Đang kết nối lại cuộc gọi..."`**).
   - Bên B khi nhận `CallIceRestart(isAnswer: false)` tạo SDP Answer **giữ nguyên luồng media & texture đang hoạt động** và gửi lại qua **`CallIceRestart(isAnswer: true)`**; ngay khi 2 chiều `CallIceRestart` hoàn tất và media (cả âm thanh lẫn video) nối lại, cả 2 bên tự chuyển về `CallUiPhase.active` và ẩn banner mượt mà. Nếu người dùng A thu nhỏ trong lúc đang khôi phục hoặc sau khi đã kết nối, `ActiveCallReturnBar` hiển thị đồng bộ ở đỉnh màn hình.
   - Nếu A mở lại **sau khi đã quá `20s`** (hoặc B đã bấm `Kết thúc`): `GET /api/v1/calls/active` trả `active_p2p_call: null` → app A vào thẳng màn hình chính bình thường (**0 cuộc gọi ma**, **0 điều hướng lạc vào màn gọi đã chết**).
3. **Hành vi Notification Android `41001` (`ACTION_OPEN_ACTIVE_CALL`) cho cả 1-1 & SFU**:
   - `CallForegroundService` (thông báo `41001`) được kích hoạt đồng bộ cho **cả cuộc gọi 1-1 P2P lẫn họp nhóm SFU** với khóa Intent chuẩn `EXTRA_CALL_ID = "extra_call_id"` và `EXTRA_IS_GROUP`. Khi app thu nhỏ xuống nền hoặc đang mở ở màn khác, chạm vào thông báo `41001` (`ACTION_OPEN_ACTIVE_CALL`) sẽ đưa app lên trước và mở thẳng đúng màn gọi (`/calls/:callId` hoặc `/calls/:callId?group=1`).
   - Khi người dùng **vuốt tắt hẳn ứng dụng khỏi Recents trên Android**, `CallForegroundService.onTaskRemoved()` chủ động hủy sạch thông báo `41001` qua `NotificationManager.cancel(ONGOING_NOTIFICATION_ID)` + `stopForegroundSafely()` + `stopSelf()`, ngăn chặn hoàn toàn tình trạng thông báo ma tự hồi sinh sau `1s`.

##### C. Luồng UX Cho Cuộc Gọi Nhóm SFU (`ActiveSfuRoomBanner` — Tự Nguyện, Không Tự Bật Mic/Cam)
- Khi app A tắt và mở lại trong lúc một hoặc nhiều phòng họp nhóm SFU mà người dùng vẫn là thành viên hợp lệ (chưa bị `PEER_KICKED`) đang còn người hoạt động (`GET /api/v1/calls/active` trả `active_sfu_rooms` khác rỗng), `core-sdk` phát `ACTIVE_SFU_ROOM_AVAILABLE`.
- UI hiển thị **`ActiveSfuRoomBanner`** (xây dựng trên `AppNoticeBanner(tone: info, variant: topStrip, liveRegion: true)`) ngay đầu `AdaptiveWorkspaceShell` / `ConversationListPage` (hoặc đầu `ChatRoomPage` của đúng phòng đó) với nội dung **`"Cuộc gọi nhóm đang diễn ra · Tham gia lại"`** kèm tên phòng sạch, số người tham gia `tabularFigures`, nút **`"Tham gia lại"`** (gọi `joinOrStartGroupCall` và mở `GroupCallPage`) và nút **`"Bỏ qua"`** (ẩn banner cho phiên đó mà không ảnh hưởng phòng họp).
- **Quy tắc riêng tư bất biến**: **Tuyệt đối không** tự động điều hướng hoặc tự động kéo người dùng vào phòng nhóm SFU khi chưa bấm `"Tham gia lại"` để tránh tự bật micro/camera ngoài ý muốn.

##### D. Ma Trận Hành Vi 5 Hệ Điều Hành (Swipe-Kill / Quit App vs Minimize / Home / Escape)
| Hệ điều hành | Thu nhỏ (`Minimize` / `Home` / nút `⌄` / `Escape`) | Tắt hẳn App (`Swipe-Kill` / `Quit`) | Mở lại App Trong `20s` (1-1 P2P) | Mở lại App Khi Còn Phòng Nhóm SFU |
| :--- | :--- | :--- | :--- | :--- |
| **Android** | Giữ cuộc gọi sống cho cả 1-1 & SFU qua `CallForegroundService` (`41001`, `EXTRA_CALL_ID`, `EXTRA_IS_GROUP`) + `ActiveCallReturnBar` trong app; bấm notif `41001` (`ACTION_OPEN_ACTIVE_CALL`) mở thẳng `CallPage`/`GroupCallPage`. | `onTaskRemoved()` gọi `NotificationManager.cancel(41001)` + `stopForegroundSafely()` + `stopSelf()` (0 notif ma); WS ngắt → server giữ phiên `20s` & báo `CallPeerReconnecting` cho B. | Cold-start → `GET /api/v1/calls/active` (chỉ-đọc) → nạp lại ICE/TURN & texture video, bật lại FGS (foreground), gửi `CallIceRestart` 2 chiều, tự mở `CallPage` nối lại âm thanh & video. | Hiện `ActiveSfuRoomBanner` (`Tham gia lại` / `Bỏ qua`), **không** tự kéo vào phòng. |
| **iOS** | Giữ cuộc gọi sống qua CallKit / VoIP audio session + `ActiveCallReturnBar` khi quay lại app; chạm thanh trạng thái xanh hệ thống về ngay màn gọi. | Đóng tiến trình → WS ngắt → server giữ phiên `20s` & báo `CallPeerReconnecting` cho B. | Cold-start → `ACTIVE_CALL_RECOVERY` → tự mở `CallPage` + `ICE_RESTART` khôi phục phiên & đồng bộ lại trạng thái CallKit. | Hiện `ActiveSfuRoomBanner` (`Tham gia lại` / `Bỏ qua`), **không** tự kéo vào phòng. |
| **Windows** | Thu nhỏ cửa sổ (`Minimize`) hoặc bấm `⌄`/`Esc` → giữ cuộc gọi sống + `ActiveCallReturnBar` ở đỉnh cửa sổ Workspace; SFU tự `PAUSE_CONSUMER` khi cửa sổ bị ẩn. | Đóng cửa sổ / Thoát tiến trình → WS ngắt → server giữ phiên `20s` & báo `CallPeerReconnecting` cho B. | Mở lại app → `ACTIVE_CALL_RECOVERY` → tự mở `CallPage` + `ICE_RESTART` nối lại. | Hiện `ActiveSfuRoomBanner` đầu Workspace (`Tham gia lại` / `Bỏ qua`). |
| **macOS** | `Cmd+H` / Minimize / bấm `⌄`/`Esc` → giữ cuộc gọi sống + `ActiveCallReturnBar`. | `Cmd+Q` / Force Quit → WS ngắt → server giữ phiên `20s` & báo `CallPeerReconnecting` cho B. | Mở lại app → `ACTIVE_CALL_RECOVERY` → tự mở `CallPage` + `ICE_RESTART` nối lại. | Hiện `ActiveSfuRoomBanner` đầu Workspace (`Tham gia lại` / `Bỏ qua`). |
| **Ubuntu / Linux** | Minimize cửa sổ / bấm `⌄`/`Esc` → giữ cuộc gọi sống + `ActiveCallReturnBar`. | Đóng ứng dụng / `SIGTERM` → WS ngắt → server giữ phiên `20s` & báo `CallPeerReconnecting` cho B. | Mở lại app → `ACTIVE_CALL_RECOVERY` → tự mở `CallPage` + `ICE_RESTART` nối lại. | Hiện `ActiveSfuRoomBanner` đầu Workspace (`Tham gia lại` / `Bỏ qua`). |

##### E. Đủ 5 Trạng Thái Giao Diện Chuyên Biệt (`Call Recovery & Rejoin`)
| Trạng thái UI | Điều kiện Kích hoạt | Hành vi Hiển thị & Tương tác |
| :--- | :--- | :--- |
| **1. `Loading`** | App A vừa mở lại và đang đồng bộ phiên ban đầu (`finish_ws_connected` → `GET /api/v1/calls/active`), hoặc người dùng vừa bấm `"Tham gia lại"` trên `ActiveSfuRoomBanner`. | Giữ luồng khởi động mượt (không chặn màn hình chính); nếu là thao tác bấm `"Tham gia lại"` SFU, khóa nút kèm `AdaptiveLoadingIndicator(size: 16)` chống double-tap và chuyển sang `GroupCallPage(phase: joining)`. |
| **2. `ReconnectingPeer`** | Bên B đang ở `CallPage` (hoặc thu nhỏ có `ActiveCallReturnBar`) và nhận `CallPeerReconnecting` khi WS A ngắt (`< 1s`). | Giữ nguyên `callStageSurface`, hiện `AppNoticeBanner(tone: callStage, variant: topStrip, isLoading: true, liveRegion: true)` `"Đối phương đang kết nối lại..."`; nút Đỏ `Kết thúc` luôn hoạt động ngay lập tức. Nếu B thu nhỏ, `ActiveCallReturnBar` cập nhật phụ đề trạng thái kết nối lại. |
| **3. `RecoveringLocal`** | Bên A mở lại trong cửa sổ `20s`, nhận `ACTIVE_CALL_RECOVERY` và đang thực thi 2-way `ICE_RESTART`. | Tự điều hướng tới `CallPage` với tên sạch + `AppAvatar`, hiện `AppNoticeBanner(tone: callStage, variant: topStrip, isLoading: true, liveRegion: true)` `"Đang kết nối lại cuộc gọi..."`; giữ dock điều khiển (nút `Kết thúc` luôn bấm được); tự ẩn banner khi chuyển sang `active`. |
| **4. `RecoveryExpired`** | Quá `20s` A không quay lại (hoặc B cúp máy giữa chừng / lỗi `ICE_RESTART`), server đóng phiên `PEER_DISCONNECTED`. | Bên B chuyển sang `CallEndedSummaryCard` tối với thông điệp lý do sạch (**0 UUID thô**), nút `Gọi lại` / `Đóng` và auto-return `1.5s`. Bên A nếu mở lại sau `20s` nhận `active_p2p_call: null` và ở lại Workspace sạch (**0 zombie call**); nếu rớt ngay giữa lúc đang `RecoveringLocal` thì chuyển `CallEndedSummaryCard` có nút `Gọi lại`. |
| **5. `SfuRejoinPrompt`** | App A mở lại và nhận `ACTIVE_SFU_ROOM_AVAILABLE` (phòng SFU còn người hoạt động, chưa bị kick). | Hiển thị `ActiveSfuRoomBanner` (`AppNoticeBanner(tone: info, variant: topStrip, liveRegion: true)`) với `"Cuộc gọi nhóm đang diễn ra · Tham gia lại"`, nút `"Tham gia lại"` & `"Bỏ qua"`. Không tự vào phòng; tự động ẩn nếu người dùng bấm `"Bỏ qua"` hoặc phòng kết thúc. |

---

### 9.5. Nhóm 5 — Group Details & Desktop Inspector (`GroupDetailsPage`, `GroupInspectorPanel`)

#### Wireframe ASCII
```text
+-----------------------------------+
| Thông tin phòng              [×]  |  <- Inspector header (Desktop) / AppBar (Mobile)
|-----------------------------------|
|          (Avatar 56dp)            |
|        Nhóm Backend GĐ3           |
|     12 thành viên • RBAC          |
|    [+ Thêm]  [🔗 Mã mời]  [✎ Sửa] |  <- Hoặc [📞][📹][🔍] cho chat 1-1
|-----------------------------------|
| ┌───────────────────────────────┐ |  <- Card (surfaceContainerLowest)
| │ Mã hóa đầu-cuối (E2EE)  [●──] │ |  <- SwitchListTile.adaptive
| │ [📱 Xác minh Mã An Toàn]      │ |
| └───────────────────────────────┘ |
|                                   |
| 👥 THÀNH VIÊN (12)                |  <- AppSectionHeader
| ┌───────────────────────────────┐ |
| │ (LP) Lan PM          [OWNER]  │ |
| │ (MN) Minh            [ADMIN]⋮ │ |
| └───────────────────────────────┘ |
|                                   |
| 🖼 MEDIA & TỆP GẦN ĐÂY            |  <- AppSectionHeader
| [AppEmptyState compact hoặc list] |
|                                   |
| [ 🚪 Rời nhóm ] (destructive)     |
+-----------------------------------+
```

#### 5 Trạng thái UI (`GroupDetailsPage` & `GroupInspectorPanel`)
| Trạng thái | Hành vi Cụ thể |
| :--- | :--- |
| **`Loading`** | Lần tải đầu hiện `AdaptiveLoadingIndicator` ở trung tâm; khi refresh giữ nguyên nội dung cũ (`skipLoadingOnRefresh: true`) kèm `LinearProgressIndicator(minHeight: 2)` phía trên — 0 chớp trắng, 0 spinner kẹt vô hạn. |
| **`Empty`** | Khi phòng chưa có ảnh/tệp: `AppEmptyState(compact: true)` hiển thị icon `Icons.photo_library_outlined` + `'Chưa có ảnh hoặc tệp nào.'`. |
| **`Populated`** | Header sạch qua `safeConversationTitle` + `AppAvatar`, thẻ E2EE bật/tắt có `showAdaptiveConfirmDialog`, danh sách thành viên phân vai trò RBAC (`OWNER`/`ADMIN`/`MEMBER`), media gần đây, nút `Rời nhóm` nhắc chọn chủ phòng kế nhiệm nếu là `OWNER`. |
| **`Partial / Degraded`** | Khi ngoại tuyến: vẫn hiển thị đầy đủ dữ liệu cache cục bộ; khóa các nút sửa đổi (`Thêm thành viên`, `Tạo mã mời`, công tắc E2EE, `Rời nhóm`, menu đổi vai trò) và giữ trạng thái disabled rõ ràng. |
| **`Error`** | `AsyncError` hiển thị `AppErrorState` kèm `resolveCoreErrorMessage(error)` và nút `'Thử lại'` (+ `'Đóng'` trên Desktop Inspector). |

---

### 9.6. Nhóm 6 — Contacts & Profile (`ContactsPage`, `EditProfileDialog`)

#### Wireframe ASCII (Responsive Action Row — Khắc phục Hit Target `< 48dp` Mobile)
```text
+----------------------------------------------------+
| Hồ sơ, Danh bạ & Chặn                              |
+----------------------------------------------------+
| 👤 Hồ sơ cá nhân                                   |  <- AppSectionHeader
| ┌────────────────────────────────────────────────┐ |
| │ (AN) An Nguyễn  (@an_nguyen)              [✎]  │ |  <- Card (surfaceContainerLowest)
| └────────────────────────────────────────────────┘ |
|                                                    |
| 🔍 Tìm người dùng                                  |  <- AppSectionHeader
| ┌────────────────────────────────────────────────┐ |
| │ [🔍 Nhập @username hoặc tên...      [×] [→]]   │ |  <- AppSearchField
| │------------------------------------------------│ |
| │ (MN) Minh (@minh)       [📞] [📹] [💬] [⋮]     │ |  <- Mobile <720px: 3 nút >=48dp + [⋮] (Chặn/Báo cáo)
| │                         (Desktop: 5 nút >=32dp)│ |
| └────────────────────────────────────────────────┘ |
|                                                    |
| 🔗 Mã mời kết nối         | 🚫 Người dùng đã chặn  |  <- AppSectionHeader + Card + AppEmptyState
+----------------------------------------------------+
```

#### 5 Trạng thái UI (`ContactsPage`)
| Trạng thái | Hành vi Cụ thể |
| :--- | :--- |
| **`Loading`** | Profile/Blocked dùng `AdaptiveLoadingIndicator` trong card; tìm người dùng hiện `LinearProgressIndicator(minHeight: 2)` ngay dưới `AppSearchField`. |
| **`Empty`** | Danh sách chặn trống hiển thị `AppEmptyState(compact: true)` (`Icons.shield_outlined`, `'Danh sách chặn đang trống.'`); tìm người dùng chưa nhập hoặc 0 kết quả hiển thị gợi ý nhập `@username`. |
| **`Populated`** | Profile cá nhân mở `EditProfileDialog`; mỗi kết quả tìm kiếm hỗ trợ gọi thoại/video trực tiếp (có `handleActiveCallGuard` Smart Re-entry), nhắn tin 1-1, chặn và báo cáo vi phạm; tạo & đổi mã mời kèm chip sao chép nhanh. |
| **`Partial / Degraded`** | Android thiếu quyền Thông báo / Full-Screen Intent / Pin: hiển thị `PermissionHealthWizardCard` chuẩn `AppNoticeBanner` / `Card` ngay cuối trang với nút mở cài đặt từng quyền. |
| **`Error`** | Lỗi tải profile/blocked/search/invite hiển thị bằng `AppNoticeBanner(tone: error, variant: inlineCard)` trong đúng section bị lỗi, không làm trắng các section khác. |

---

### 9.7. Nhóm 7 — Full-Text Search FTS5 (`FtsSearchPage`)

#### Wireframe ASCII & 5 Trạng thái UI
```text
+----------------------------------------------------+
| Tìm kiếm tin nhắn                              [×] |  <- Hoặc 'Tìm trong cuộc trò chuyện'
+----------------------------------------------------+
| [🔍 Nhập từ khóa tiếng Việt có hoặc không dấu [×]→]|  <- AppSearchField (Icons.close tự động)
| ══════════════════════════════════════════════════ |  <- LinearProgressIndicator khi isLoading
| ┌────────────────────────────────────────────────┐ |
| │ (MN) ...đã test [150% DPI] trên Windows... 10h>│ |  <- Highlight tertiaryContainer + tabular time
| │      Nhóm Backend GĐ3                          │ |
| └────────────────────────────────────────────────┘ |
+----------------------------------------------------+
```

| Trạng thái | Hành vi Cụ thể |
| :--- | :--- |
| **`Loading`** | `LinearProgressIndicator(minHeight: 2)` dưới `AppSearchField`, giữ danh sách kết quả cũ trong lúc gõ/tìm lại tránh nhấp nháy. |
| **`Empty`** | Dùng `AppEmptyState`: (a) `query.isEmpty` → `Icons.manage_search_rounded` + `'Nhập từ khóa để bắt đầu tìm kiếm.'`; (b) `query.isNotEmpty && hits.isEmpty` → `Icons.search_off_rounded` + `'Không có kết quả.'` + nút xóa bộ lọc. |
| **`Populated`** | Danh sách `ListTile` phân cách bằng `Divider(height: 1)`, có `AppAvatar`, đoạn trích FTS5 highlight màu `tertiaryContainer`, tiêu đề phòng sạch (`safeConversationTitle`), thời gian `tabularFigures`, chạm để nhảy thẳng tới `anchorRowId` (và unfocus bàn phím). |
| **`Partial / Degraded`** | Hoạt động 100% offline trên SQLite FTS5 nội bộ kể cả khi mất mạng (`ConnectionStateDto.offline`), hỗ trợ tiếng Việt có dấu & không dấu (`đ/Đ ↔ d`). |
| **`Error`** | `errorMessage != null` hiển thị `AppNoticeBanner(tone: error, variant: inlineCard)` ngay trên vùng kết quả. |

---

### 9.8. Nhóm 8 — Settings & Device Management (`SettingsPage`, `DeviceManagementPage`)

#### Wireframe ASCII & 5 Trạng thái UI
```text
[SettingsPage — maxWidth: 760dp]                      [DeviceManagementPage — maxWidth: 760dp]
+------------------------------------------------+    +------------------------------------------------+
| Cài đặt & Chẩn đoán                            |    | Quản lý thiết bị                           [↻] |
+------------------------------------------------+    +------------------------------------------------+
| [AppNoticeBanner: Linux Keyring / Error]       |    | ════════════════ (LinearProgress khi refresh)  |
| ┌────────────────────────────────────────────┐ |    | ┌────────────────────────────────────────────┐ |
| │ 🎨 Giao diện & Thông báo                   │ |    | │ [💻] Windows Desktop · Thiết bị này        │ |
| │    [Hệ thống | Sáng | Tối]                 │ |    | │      Đăng nhập: 10:05 · Đang hoạt động     │ |
| │    Không làm phiền (DND)            [○───] │ |    | └────────────────────────────────────────────┘ |
| └────────────────────────────────────────────┘ |    | ┌────────────────────────────────────────────┐ |
| ┌────────────────────────────────────────────┐ |    | │ [📱] Android · Pixel 8                     │ |
| │ 🛡 Tài khoản & Bảo mật (Thiết bị, MK, DB…) │ |    | │      Hoạt động gần nhất: Hôm qua  [Đăng xuất]|
| └────────────────────────────────────────────┘ |    | └────────────────────────────────────────────┘ |
| ┌────────────────────────────────────────────┐ |    +------------------------------------------------+
| │ 💓 Mạng & Chẩn đoán (Telemetry, QUIC, Log) │ |
| └────────────────────────────────────────────┘ |
| ┌────────────────────────────────────────────┐ |
| │ 👤 Phiên & Tài khoản (Đăng xuất, Xóa TK)   │ |
| └────────────────────────────────────────────┘ |
+------------------------------------------------+
```

- **Giữ nguyên hợp đồng test `SettingsPage`**: Đúng 4 `SettingsSectionCard` (`Giao diện & Thông báo`, `Tài khoản & Bảo mật`, `Mạng & Chẩn đoán`, `Phiên & Tài khoản`), đúng 2 `SwitchListTile` (DND & Telemetry Opt-in mặc định `false`), ẩn `'Hồ sơ, Danh bạ & Chặn'` khi `embeddedMode == true`. Thay `Card(errorContainer)` bằng `AppNoticeBanner(tone: warning/error)`.

| Trạng thái | Hành vi trên `SettingsPage` & `DeviceManagementPage` |
| :--- | :--- |
| **`Loading`** | `SettingsPage`: nút bảo trì/xuất log hiện `AdaptiveLoadingIndicator(size: 16)`. `DeviceManagementPage`: lần đầu hiện `AdaptiveLoadingIndicator`; khi refresh **giữ nguyên danh sách thiết bị cũ** + hiện `LinearProgressIndicator(minHeight: 2)` phía trên (0 chớp trắng). |
| **`Empty`** | `DeviceManagementPage` khi danh sách trống hiện `AppEmptyState` (`Icons.devices_other`, mô tả ngắn, nút `'Làm mới'`). |
| **`Populated`** | `SettingsPage` đủ 4 section gọn gàng; `DeviceManagementPage` hiện thẻ thiết bị có icon chuẩn từng OS (`android`, `ios`, `windows`, `macos`, `linux`), badge thiết bị hiện tại, nút đăng xuất từ xa xác nhận qua `showAdaptiveConfirmDialog(isDestructive: true)`. |
| **`Partial / Degraded`** | Linux thiếu Keyring/Secret Service hiện `AppNoticeBanner(tone: warning)` giải thích phiên tạm trên RAM; Android thiếu quyền hiện `PermissionHealthWizardCard`; mạng chặn UDP tự chuyển pill `WSS`. |
| **`Error`** | Lỗi tải thiết bị / lỗi bảo trì / lỗi xuất log hiển thị `AppErrorState` hoặc `AppNoticeBanner(tone: error)` kèm nút `'Thử lại'`. |

---

### 9.9. Nhóm 9 — E2EE Safety Number, Encrypted Storage, Backup & LAN QR Transfer

#### Đặc tả Hợp Nhất Wave 5 (`SafetyNumberDialog`, `StorageSecurityPage`, `EncryptedBackupWizardPage`, `LanQrTransferPage`)
- **Đồng bộ hệ thống**: Toàn bộ các màn hình GĐ4 áp dụng `AppSectionHeader`, `Card` tonal (`surfaceContainerLowest`), `AppNoticeBanner` (`tone: e2ee / warning / error / storageCritical`), và **gỡ bỏ hoàn toàn `OutlineInputBorder()` hardcode** ở `SafetyNumberViewPage` (`safety_number_dialog.dart`), `BackupPasswordForm`, `TransportDiagnosticsCard`, `ReportAbuseDialog`, `DeleteAccountDialog`.
- **Bất biến QR**: Khung `QrMatrixPainter` giữ nền trắng cố định `#FFFFFF`, module `#0B0E14` (`19.32:1`) và quiet zone trắng tối thiểu `16dp` ở **cả Light lẫn Dark Mode**.
- **5 Trạng thái UI**: Giữ trọn vẹn đặc tả 5 trạng thái (`Loading / Empty / Populated / Partial / Error`) đã khóa tại **§6.3** (gồm Encrypt-in-Place, Backup Export/Import 2 pha, gián đoạn LAN Transfer tại `60%` với 2 nhánh `Nối lại từ 60%` & `Hủy & Khôi phục sạch (Rollback)`, và `LowStorageBanner < 50 MB` cam kết giữ nguyên 100% tin nhắn văn bản).

---

### 9.10. Hợp Đồng Bảo Toàn 178 Tests & Tiêu Chí Nghiệm Thu Wave 5

Mọi bản triển khai Wave 5 bắt buộc vượt qua toàn bộ 178 tests hiện hữu và bổ sung test cho các primitive mới:
1. **Theme & Tokens**: `AppSemanticColors.light.activeSpeakerRing == Color(0xFF22C55E)`, `dark == Color(0xFF4ADE80)`; `bodyLarge.height >= 1.35`, `headlineSmall.height >= 1.35`; `0` `BackdropFilter`; `0` package ngoài `client/pubspec.yaml`.
2. **Call & Group Call**: `AppCallActionButton` luôn hiển thị đúng chuỗi L10n bên dưới vòng tròn (`callActionMute`, `callActionCameraOff`, `callActionFlipCamera`, `callActionRouteEarpiece`, `callActionHangup`, `callActionAcceptAudio/Video`, `callActionDecline`, `callActionClose`, `callActionRedial`, `screenShareActionStart`, `callGroupInviteMore`); giữ `Icons.keyboard_arrow_down_rounded`, `Icons.person_add_alt_1_outlined`, `Thành viên (N)`, `1 / 3`, `1 / 2`, định dạng `MM:SS` và ` · MM:SS` trên `ActiveCallReturnBar`. Với **Call Recovery & Rejoin (§9.4.5)**: khóa đủ **6 khóa L10n mới** (`callPeerReconnectingBanner`, `callRecoveringLocalBanner`, `callEndedPeerDisconnected`, `callSfuRejoinBanner`, `callSfuRejoinAction`, `callSfuRejoinDismiss`); xác minh `GET /api/v1/calls/active` thuần chỉ-đọc (chỉ `CallIceRestart` qua WSS xác nhận khôi phục server), banner `CallPeerReconnecting` giữ nút `Kết thúc` hoạt động, `ACTIVE_CALL_RECOVERY` nạp lại ICE/TURN + texture video mở `CallPage` không lộ raw UUID, `PEER_DISCONNECTED` hiển thị `callEndedPeerDisconnected` trên `CallEndedSummaryCard`, Android FGS `41001` hoạt động cho cả 1-1 & SFU (`EXTRA_CALL_ID`, `EXTRA_IS_GROUP`), và `ActiveSfuRoomBanner` (`Tham gia lại` / `Bỏ qua`) không tự động join phòng SFU khi chưa bấm.
3. **Chat & Shell**: Giữ `NavigationBar` / `NavigationRail` + unread badge, `ConversationMasterTile`, `Họp nhóm SFU` + Semantics `'Bắt đầu họp nhóm video SFU'`, `IconButton(Icons.send)` luôn tồn tại trong `MessageComposerBar`, `Icons.info_outline`, `'Tạo hội thoại'`, `'Tìm kiếm (Ctrl+K)'`, `'Chưa có cuộc trò chuyện nào.'`, `'Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'`, `MessageHoverToolbar` (`edit_outlined`, `undo`, `copy_outlined`, `flag_outlined`).
4. **Auth / Search / Settings / E2EE**: Giữ `FilledButton('Đăng nhập')`, `Icons.visibility`/`visibility_off`, 4 `SettingsSectionCard` đúng tiêu đề, đúng 2 `SwitchListTile` trên `SettingsPage`, `'Tìm kiếm tin nhắn'` + `Icons.close`, và `QrMatrixSurface` nền `#FFFFFF` + quiet zone `16dp` trên Dark mode.
5. **Kỷ luật Mã Nguồn**: Mọi tệp `.dart` `<= 400` dòng, hàm `<= 60` dòng, kết thúc dòng LF (`CR = 0`), FSD 1 chiều (`check-dependency-policy.ps1` `0` vi phạm), `dart format -l 100`, `flutter analyze --fatal-infos --fatal-warnings`, và WCAG 2.2 AA đạt `100%`.
