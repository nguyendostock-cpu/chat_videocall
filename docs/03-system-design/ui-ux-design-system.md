# Hệ Thống Thiết Kế Giao Diện & Quy Chuẩn Đa Nền Tảng (`ui-ux-design-system.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (Windows, macOS, Ubuntu/Debian Linux, Android, iOS)
- **Giai đoạn**: Giai đoạn 3 (`GĐ3`: **`UI-D1` Platform-Adaptive UI**, **Group Call 3–16 SFU**, **Screen Share 5 OS**), Giai đoạn 4 (`GĐ4`: **E2EE/SFrame**, **Encrypted SQLite/Backup/QR LAN Transfer**, **Low Storage `< 50 MB`**, **Telemetry Opt-in & QUIC/Geo-Region**) & **Wave 5 Unified Visual Design System v2**
- **Vai trò sở hữu**: `agile-ui-ux` (`ui-ux-p3`, `ui-ux-p4`, `ui-ux-lead`)
- **Cập nhật lần cuối**: `2026-11-25`
- **Tài liệu & Mã nguồn Tham chiếu Bắt buộc**:
  - [agile-state.md](../04-sprint-management/agile-state.md) (`UI-D1`, `G3-P2-D2`, `G3-P3-D2`)
  - [architecture-decision-record.md](./architecture-decision-record.md) (`ADR-009`: `chat-sfu-node` Pure-Rust `SfuRouterBackend`, `chat.videocall/screen_share` & `screen_share_events`, `UI-D1`; `ADR-010`: Pure-Rust Encrypting SQLite VFS `encrypted_vfs.rs`, X3DH/Double Ratchet/Sender Keys/SFrame/iOS NSE Spool, `quinn` QUIC + Smart Heartbeat, Geo-SFU/TURN & 5-OS Packaging)
  - [product-backlog.md](../02-product-planning/product-backlog.md) (`US-025`..`US-033`, `US-043`..`US-045`)
  - [user-personas.md](../02-product-planning/user-personas.md) (`P-01`..`P-05`)
  - [system-architecture.md](./system-architecture.md) (FSD 6 tầng + `core-sdk` + `flutter_webrtc` Native `Texture`)
  - [coding-standards.md](./coding-standards.md) (§3.3 Flutter FSD, `<= 400` dòng/tệp, `<= 60` dòng/hàm, `ref.select()`, `.autoDispose`)
  - [tech-stack-decision.md](./tech-stack-decision.md) (Khóa cứng `client/pubspec.yaml`, không thêm package ngoài)
  - Hiện trạng Client: [app_theme.dart](../../client/lib/shared/ui/app_theme.dart), [l10n_keys.dart](../../client/lib/shared/l10n/l10n_keys.dart), [conversation_list_page.dart](../../client/lib/pages/chat/conversation_list_page.dart), [chat_room_page.dart](../../client/lib/pages/chat/chat_room_page.dart), [call_page.dart](../../client/lib/pages/call/call_page.dart), [call_banners.dart](../../client/lib/widgets/call/call_banners.dart), [call_controls_bar.dart](../../client/lib/widgets/call/call_controls_bar.dart), [call_video_surface.dart](../../client/lib/widgets/call/call_video_surface.dart)

---

## 1. Định Hướng Thẩm Mỹ, Mật Độ Thông Tin & Ràng Buộc Tài Nguyên

### 1.1. Triết Lý Thiết Kế *Signal-First, Zero-Bloat*
Hệ thống phục vụ đồng thời **5 hệ điều hành** trên một codebase Flutter duy nhất (`UI-D1`, `A4`) cho các nhóm người dùng kỹ thuật, quản lý di động, vận hành đa màn hình và vùng sóng yếu (`P-01`..`P-05`):
1. **Tối ưu GPU & Ngân sách RAM (`NFR-04`)**: Tuyệt đối không dùng hiệu ứng đắt đỏ như `BackdropFilter` blur đa tầng hay đổ bóng phức tạp (`BoxShadow` lớn) trên lưới video SFU 9–16 ô để giữ **RAM Idle ≤ 120 MB (Desktop) / ≤ 90 MB (Mobile)** và **Group Call ≤ 320 MB (Desktop) / ≤ 220 MB (Mobile)** cùng 60fps trên Android cấu hình thấp (`P-04`). Phân tầng thị giác thực hiện bằng **Material 3 Tonal Surface** (`surfaceContainerLowest` → `surfaceContainerHighest`) và viền sắc nét `1dp`–`3dp`.
2. **Mật độ Thông tin Thích ứng (*Adaptive Information Density*)**:
   - **Mobile (`< 720px`)**: Ưu tiên thao tác một tay, khoảng đệm rộng thoáng, vùng chạm tối thiểu `>= 48x48dp`, lưới video tối đa **4 ô/trang**.
   - **Desktop (`>= 720px` & `>= 1100px`)**: Mật độ thông tin cao kiểu *workspace* chuyên nghiệp (Navigation Rail `72dp` + Danh sách hội thoại `320dp` + Phòng chat mở rộng + Ngăn ngữ cảnh `300dp`), giảm số lần chuyển trang nhờ phím tắt `Ctrl/Cmd+K`, `Escape`, hover toolbar và menu chuột phải.
3. **Chính xác Dấu Tiếng Việt & Đa Nền Tảng**: Thiết kế chiều cao dòng (`line-height >= 1.35x`) và font fallback bản địa bảo đảm không cắt ngọn/chân các ký tự tiếng Việt ghép dấu nặng như `ậ`, `ệ`, `ộ`, `ử`, `Đ/đ`.
4. **Ràng Buộc Phụ Thuộc Cứng (`client/pubspec.yaml`)**: **Không thêm bất kỳ package UI bên thứ 3 nào** (cấm `fluent_ui`, `macos_ui`, `yaru`, `libadwaita`, `context_menus`). 100% hành vi thích ứng nền tảng sử dụng `package:flutter/material.dart`, `package:flutter/cupertino.dart` và `package:flutter/services.dart` sẵn có trong Flutter SDK `3.50.0`.

---

## 2. Semantic Design Tokens (`client/lib/shared/ui/`)

### 2.1. Tổ Chức Mô-đun `client/lib/shared/ui/` (Tuân thủ `<= 400` dòng/tệp & Anti-Junk-Drawer)
Hiện tại `client/lib/shared/ui/` mới có duy nhất [app_theme.dart](../../client/lib/shared/ui/app_theme.dart) (`23` dòng). Để triển khai `UI-D1` sạch sẽ mà không phình vượt trần `400` dòng và tuyệt đối không tạo tệp rác (`utils.dart`/`helpers.dart`), tầng `shared/ui/` được tổ chức thành các mô-đun trách nhiệm đơn nhất:

| Tệp trong `client/lib/shared/ui/` | Trách nhiệm duy nhất | Trần dòng mục tiêu |
| :--- | :--- | :---: |
| `app_theme.dart` *(hiện hữu)* | Giữ `_seedColor = Color(0xFF1A73E8)`, cấu hình `ThemeData.light()` / `ThemeData.dark()`, gắn `ThemeExtension` tokens, `TextTheme` & `ScrollbarThemeData`. | `120–180` |
| `app_semantic_colors.dart` *(mới)* | Định nghĩa `AppSemanticColors extends ThemeExtension<AppSemanticColors>` cho màu SFU Active Speaker, Stage, Scrim, Success, Warning, ScreenShare, Hover & Focus Ring (Light/Dark). | `120–180` |
| `app_spacing.dart` *(mới)* | Hằng số `AppSpacing` (lưới `4dp`/`8dp`), `AppRadii`, `AppElevation`, `AppDurations` (tôn trọng `disableAnimations`). | `80–120` |
| `app_breakpoints.dart` *(mới)* | Enum `WindowSizeClass` (`compact < 720`, `medium 720..1099`, `expanded >= 1100`), hằng số độ rộng pane (`72dp`, `320dp`, `300dp`), helper `isDesktopPointerPlatform(TargetPlatform)`. | `80–120` |
| `adaptive_controls.dart` *(mới)* | Wrapper mỏng dùng chuẩn `.adaptive` (`Switch.adaptive`, `CircularProgressIndicator.adaptive`, `showAdaptiveDialog`, action sheet di động vs popup menu desktop, focus ring container). | `150–250` |

### 2.2. Bảng Màu Ngữ Nghĩa (Color Roles — Material 3 Light & Dark)

#### A. Bảng Màu Material 3 Cốt Lõi (Khớp `ColorScheme.fromSeed(seedColor: Color(0xFF1A73E8))`)
Giữ nguyên hạt giống thương hiệu `Color(0xFF1A73E8)` trong [app_theme.dart](../../client/lib/shared/ui/app_theme.dart) và bảo toàn toàn bộ vai trò màu đã dùng ở GĐ1–GĐ2 để không phá vỡ test/widget hiện tại:

> [!IMPORTANT]
> **Quy tắc Tương phản Seed `#1A73E8`**: Giá trị seed thô `#1A73E8` chỉ đạt `4.27:1` trên nền `#F8F9FA` (không đạt `4.5:1` cho chữ nhỏ). Do đó, mã UI **tuyệt đối không** hardcode `Color(0xFF1A73E8)` cho văn bản; luôn dùng `Theme.of(context).colorScheme.primary` (Material 3 Tone-40 trong Light đạt ~`#0B57D0` với `6.06:1`, Tone-80 trong Dark đạt ~`#A8C7FA` với `10.81:1`).

| Token Material 3 (`ColorScheme`) | Light Hex Tham Chiếu | Dark Hex Tham Chiếu | Vai trò Áp dụng Thực tế (GĐ1–GĐ3) |
| :--- | :--- | :--- | :--- |
| `primary` / `onPrimary` | `#0B57D0` / `#FFFFFF` | `#A8C7FA` / `#062E6F` | Nút CTA chính (`FilledButton`), badge unread, icon trạng thái kết nối, tiêu điểm điều hướng đang chọn. |
| `primaryContainer` / `onPrimaryContainer` | `#D3E4FF` / `#001D36` | `#004A77` / `#D3E4FF` | Bong bóng tin nhắn của tôi (`isMine` trong `message_bubble_list.dart`), avatar mặc định (`call_video_surface.dart`), pill `"Họp nhóm SFU"` đang hoạt động. |
| `secondaryContainer` / `onSecondaryContainer` | `#DAE2F9` / `#131C2B` | `#3B475E` / `#DAE2F9` | Banner `CallReconnectingBanner` (`call_banners.dart`), thẻ `PermissionHealthWizardCard` khi thiếu quyền (`permission_health_wizard_card.dart`), mục được chọn trong danh sách hội thoại Desktop Master Pane. |
| `tertiaryContainer` / `onTertiaryContainer` | `#EADDFF` / `#1F1635` | `#4F378B` / `#EADDFF` | Highlight tin nhắn nhảy từ FTS5 (`isHighlighted` trong `message_bubble_list.dart`), highlight từ khóa FTS5 (`fts_search_page.dart`), `CallAudioFirstBanner` (`call_banners.dart`). |
| `surface` / `surfaceContainerLow` / `surfaceContainerHigh` / `surfaceContainerHighest` | `#F8F9FA` / `#F1F3F6` / `#E6E8EE` / `#E1E2E9` | `#111318` / `#191B20` / `#24262C` / `#33353A` | Phân tầng 3 cột `AdaptiveWorkspaceShell`: Nav Rail (`surfaceContainerLow`), Master List (`surface`), Chat Canvas (`surfaceContainerLowest`), Inspector (`surfaceContainerLow`), bong bóng tin nhắn đối phương (`surfaceContainerHighest`). |
| `onSurface` / `onSurfaceVariant` | `#1A1C1E` / `#44474E` | `#E2E2E9` / `#C4C6D0` | Văn bản chính (`text-primary`) & phụ đề/timestamp/username (`text-secondary`). |
| `outline` / `outlineVariant` | `#74777F` / `#C4C6D0` | `#8E9099` / `#44474E` | Đường chia cột `1dp` giữa các pane Desktop, viền ô nhập liệu, viền Local PiP (`call_video_surface.dart`). |
| `error` / `errorContainer` / `onErrorContainer` | `#BA1A1A` / `#FFDAD6` / `#410002` | `#FFB4AB` / `#93000A` / `#FFDAD6` | Nút gác máy/từ chối (`call_controls_bar.dart`), `CallEventBubble` cuộc gọi nhỡ, cảnh báo `DeleteAccountDialog`, cảnh báo thiếu Linux Keyring (`settings_page.dart`), lỗi `conversationRemoved` / `PEER_KICKED`. |

#### B. Extended Semantic Tokens (`AppSemanticColors` — Bổ sung cho GĐ3 SFU, Screen Share & Desktop Affordances)
| Token (`AppSemanticColors`) | Light Value | Dark Value | Mục đích & Ngưỡng Tương phản |
| :--- | :--- | :--- | :--- |
| `callStageSurface` | `#0F1419` | `#0B0E14` | Nền sân khấu cuộc gọi nhóm & `ScreenShareStage` (luôn tối trên cả Light/Dark để chống chói mắt khi xem video/màn hình chia sẻ). |
| `callTileSurface` | `#1B222C` | `#171C24` | Nền mỗi ô thành viên khi tắt camera hoặc đang tạm dừng ngoài viewport (`Viewport Pause`). |
| `callTileScrim` / `onCallScrim` | `#B80B0E14` *(72% alpha)* / `#FFFFFF` | `#B80B0E14` / `#FFFFFF` | Nền bán trong suốt cho nhãn tên thành viên, badge mic tắt, chỉ báo `Audio-First` đè lên `Texture` video (`19.32:1` khi nén trên nền tối). |
| `activeSpeakerRing` | `#22C55E` | `#4ADE80` | Viền `3.0dp` quanh ô `SfuParticipantTile` đang nói (`ACTIVE_SPEAKERS`). Trên nền stage `#0F1419`: Light `#22C55E` đạt `8.12:1`, Dark `#4ADE80` đạt `10.62:1` (`>> 3.0:1`). |
| `activeSpeakerText` | `#15803D` | `#4ADE80` | Nhãn chữ/icon trạng thái nói trên nền sáng (`#F8F9FA` -> `4.76:1`) hoặc nền tối (`10.62:1`). |
| `successContainer` / `onSuccessContainer` | `#DCFCE7` / `#14532D` | `#14532D` / `#DCFCE7` | Badge trạng thái `"Trực tuyến"`, `"SFU Sẵn sàng"`, quyền đã cấp. |
| `warningContainer` / `onWarningContainer` | `#FFDEA6` / `#4A2800` | `#613900` / `#FFDEA6` | Badge `Audio-First` trên **riêng luồng mạng yếu** (`US-027` AC#3), cảnh báo `RECONNECT_MEDIA` (`10.19:1` Light / `7.76:1` Dark). |
| `screenShareAccent` / `onScreenShareAccent` | `#6D28D9` / `#FFFFFF` | `#5B21B6` / `#EDE9FE` | Badge & viền `2.0dp` chỉ thị người đang trình chiếu trên `ScreenShareStage` (`7.10:1` Light / `7.57:1` Dark). |
| `hoverSurface` | `#0F1A1C1E` *(6% alpha)* | `#14E2E2E9` *(8% alpha)* | Nền phản hồi hover chuột trên Desktop cho hàng hội thoại, thanh công cụ nổi trên tin nhắn, và nút điều hướng. |
| `focusRing` | `#1A56C4` | `#9ECAFF` | Viền `2.0dp` (`offset 2.0dp`) khi điều hướng bàn phím `Tab`/Arrow (`6.28:1` Light / `10.92:1` Dark). |

---

### 2.3. Typography Scale & Hỗ Trợ Tiếng Việt (`TextTheme`)
Không nhúng tệp font bên ngoài để bảo toàn dung lượng bộ cài (`<= 20–35 MB` Mobile, `<= 45 MB` Desktop). Dùng font hệ thống bản địa có hỗ trợ đầy đủ Unicode tiếng Việt dựng sẵn (`Segoe UI` trên Windows, `.SF Pro Text`/`.SF Pro Display` trên macOS/iOS, `Roboto` trên Android, `Noto Sans`/`Ubuntu` trên Linux) kèm tỷ lệ `height` rộng hơn chuẩn mặc định để không chạm dấu mũ tiếng Việt.

| Role (`TextTheme`) | Cỡ chữ (`sp/dp`) | Độ cao dòng (`height`) | Trọng lượng (`FontWeight`) | Letter Spacing | Ứng dụng Cụ thể |
| :--- | :---: | :---: | :---: | :---: | :--- |
| `headlineSmall` | `22` | `1.36` (`30dp`) | `w600` | `0.0` | Tên đối phương khi không có video (`call_video_surface.dart`), tiêu đề phòng trong `GroupInspector` (`group_details_page.dart`). |
| `titleMedium` | `16` | `1.38` (`22dp`) | `w600` | `0.1` | Tiêu đề `AppBar` phòng chat / cuộc gọi nhóm, tiêu đề mục trong `ContactsPage` & `SettingsPage`. |
| `titleSmall` | `14` | `1.43` (`20dp`) | `w600` | `0.1` | Tên hội thoại trong Master List, tên tác giả trong nhóm, tiêu đề card `PermissionHealthWizardCard`. |
| `bodyLarge` | `15` | `1.47` (`22dp`) | `w400` | `0.15` | Nội dung tin nhắn chính trong `MessageBubbleList`, ô nhập `MessageComposerBar`. |
| `bodyMedium` | `14` | `1.43` (`20dp`) | `w400` | `0.2` | Đoạn trích FTS5 (`fts_search_page.dart`), nội dung hộp thoại TCC/Portal/Report, phụ đề danh sách. |
| `bodySmall` | `12` | `1.42` (`17dp`) | `w400` | `0.25` | Xem trước tin nhắn cuối (`lastMessagePreview`), trạng thái phụ (`@username • OWNER`). |
| `labelMedium` | `12` | `1.33` (`16dp`) | `w600` | `0.3` | Nhãn nút điều khiển cuộc gọi, badge **DPI `%`** (`150% DPI`), phím tắt (`Ctrl+K`), chip trạng thái. |
| `labelSmall` | `11` | `1.36` (`15dp`) | `w500` | `0.3` | Trạng thái kết nối (`Trực tuyến` / `Ngoại tuyến`), nhãn `(đã chỉnh sửa)`, `Đang gửi...`, tên trên ô video SFU. |

> **Quy tắc `FontFeature.tabularFigures()`**: Bắt buộc bật `fontFeatures: [FontFeature.tabularFigures()]` cho đồng hồ cuộc gọi (`04:12`), bộ đếm người tham gia (`12/16`), chỉ số trang lưới SFU (`1/2`), huy hiệu chưa đọc (`99+`), tiến độ upload (`12.4 / 25.0 MB`), và nhãn DPI (`100% DPI`, `150% DPI`) để chữ số không giật ngang khi cập nhật theo giây.

---

### 2.4. Lưới Khoảng Cách (`4dp`/`8dp` Grid), Bo Góc, Độ Nổi & Chuyển Động

| Nhóm Token | Tên Token | Giá trị (`dp` / `ms`) | Ánh xạ & Quy tắc Sử dụng |
| :--- | :--- | :---: | :--- |
| **Spacing (`AppSpacing`)** | `xs` / `sm` / `md` | `4` / `8` / `12` | `4dp`: khoảng cách icon-label nội bộ, khe giữa các ô `SfuVideoGrid`; `8dp`: padding `MessageComposerBar` & khoảng hở giữa avatar-text; `12dp`: padding timeline `MessageBubbleList`, khoảng cách card. |
| **Spacing (`AppSpacing`)** | `lg` / `xl` / `xxl` | `16` / `20` / `24` | `16dp`: padding chuẩn trang (`GroupDetailsPage`, `ContactsPage`, `SettingsPage`, `CallPage` controls); `20dp`–`24dp`: khoảng tách section & padding nội dung `AlertDialog`. |
| **Layout Sizing** | `navRailWidth` / `masterPaneWidth` / `inspectorPaneWidth` | `72` / `320` / `300` | Rộng cố định của thanh điều hướng trái (`72dp`), danh sách hội thoại (`320dp`), ngăn ngữ cảnh phải (`300dp`). |
| **Radius (`AppRadii`)** | `xs` / `sm` / `md` / `lg` / `pill` | `4` / `8` / `12` / `16` / `999` | `4dp`: badge DPI/shortcut; `8dp`: hover toolbar, menu ngữ cảnh, input; `12dp`: Local PiP (`call_video_surface.dart`), ô video SFU, card thông báo; `16dp`: bong bóng chat, dialog; `999dp`: chip, nút pill gọi điện. |
| **Elevation (`AppElevation`)** | `flat` / `raised` / `overlay` | `0` / `1` / `3` | Dùng tonal surface (`elevation: 0–1`) cho các pane cố định và `elevation: 3` chỉ cho hover toolbar, context menu, dialog/sheet nổi. **Cấm** blur nền nặng. |
| **Motion (`AppDurations`)** | `instant` / `fast` / `standard` | `100ms` / `180ms` / `260ms` | Curve: `Curves.easeOutCubic`. `100ms`: hover/focus; `180ms`: đổi viền Active Speaker, bật/tắt hover toolbar; `260ms`: đóng/mở `GroupInspector` pane. **Bắt buộc** kiểm tra `MediaQuery.disableAnimationsOf(context)`: nếu `true`, đặt toàn bộ duration về `Duration.zero`. |

---

## 3. Responsive Breakpoints Cho `UI-D1` (Desktop vs Mobile)

Hệ thống chia bố cục theo **chiều rộng khung nhìn thực tế (`MediaQuery.sizeOf(context).width`)** để một cửa sổ Desktop thu hẹp tự nhiên chuyển về bố cục Mobile 1 cột mà không bị tràn chữ hay cắt nút, đồng thời giữ nguyên cấu trúc đường dẫn `AppRoutes`:

| Lớp Kích thước (`WindowSizeClass`) | Ngưỡng Rộng | Đối tượng Chính | Cấu trúc Bố cục (`AdaptiveWorkspaceShell`) | Ngăn Phải (`GroupInspector`) | Lưới Video SFU (`SfuVideoGrid`) |
| :--- | :---: | :--- | :--- | :--- | :--- |
| **`Compact`** | **`< 720px`** | Android, iOS, cửa sổ Desktop thu hẹp | **Điều hướng Stack 1 cột**: `ConversationListPage` → đẩy sang `ChatRoomPage` → đẩy sang `GroupDetailsPage` (giữ nguyên hành vi hiện tại). | Là route riêng `/conversations/:id/details` hoặc `ModalBottomSheet` cuộn dọc. | **4 ô / trang** (`2×2`), vuốt ngang `PageView` kèm chỉ báo chấm trang; khi có Screen Share hiển thị Stage trên + dải mini speaker dưới. |
| **`Medium`** | **`720..1099px`** | Desktop cửa sổ vừa, Tablet ngang | **2-Pane Master-Detail**: Thanh điều hướng hẹp trái (`72dp`) + Danh sách hội thoại (`320dp`) + Phòng chat hoạt động (`Expanded`, còn `>= 328dp`). | Mở dạng **Overlay Side Sheet (`300dp`)** trượt từ cạnh phải khi bấm nút `info_outline`; đóng ngay bằng phím `Escape` hoặc bấm ra ngoài. | **9 ô / trang** (`3×3` khi tỉ lệ ngang `>= 720px`, tự co về `2×2` nếu chiều cao `< 480px`), có nút `<` `>` chuyển trang rõ ràng. |
| **`Expanded`** | **`>= 1100px`** | Desktop Windows/macOS/Linux toàn màn hình (`P-01`, `P-02`, `P-03`) | **3-Pane Master-Detail-Context**: Thanh điều hướng hẹp trái (`72dp`) + Danh sách hội thoại (`320dp`) + Phòng chat hoạt động (`Expanded`, `>= 408dp`) + Ngăn Thông tin/Thành viên/Media bên phải (`300dp`). | Mở **cố định bên phải (`300dp`)** mặc định khi vào phòng nhóm (hoặc theo trạng thái toggle người dùng lưu trong phiên); ẩn/hiện tức thì bằng nút `info_outline` hoặc phím `Escape`. | **9 ô / trang** (`3×3`) + thanh danh sách thành viên/chat nhanh bên phải (`300dp`, ẩn/hiện qua `Escape`); khi có Screen Share dành `~75%` diện tích cho `ScreenShareStage` + dải 3–4 Active Speakers. |

### 3.1. Quy Tắc Chống Tràn Văn Bản & Đa DPI (`truncation`, `wrapping`, `Mixed DPI`)
- **Tên phòng / Tên người dùng / Tên cửa sổ chia sẻ dài**: Luôn bọc trong `Expanded` / `Flexible` với `maxLines: 1`, `overflow: TextOverflow.ellipsis` trong thanh tiêu đề, thẻ nguồn chia sẻ và nhãn ô video; trên Desktop bọc thêm `Tooltip(message: fullText)` để di chuột thấy tên đầy đủ.
- **Chuỗi tiếng Việt & Đa ngôn ngữ (`VI` / `EN`)**: Mọi nhãn nút trong `ActiveCallControlsBar` (`Wrap`) và dialog (`SingleChildScrollView`) cho phép xuống dòng tự nhiên, không khóa chiều rộng tĩnh gây `RenderFlex overflowed` khi chữ tiếng Việt dài hơn tiếng Anh.
- **Đa DPI Windows (`100%` / `150%` — `P-03`)**: Toàn bộ kích thước thiết kế dùng đơn vị logic `dp` của Flutter; cửa sổ Flutter trên Windows tự nhận tỷ lệ từ **Per-Monitor DPI Awareness v2** (`runner.exe.manifest`), còn trong `ScreenShareSourceDialog` hiển thị thêm huy hiệu tỷ lệ DPI thực tế của từng màn hình nguồn (`150% DPI`, `100% DPI`) bằng `tabularFigures`.

---

## 4. Quy Tắc Platform-Adaptive Native Feel (0 Package Ngoài `pubspec.yaml`)

Toàn bộ cảm giác bản địa trên **5 OS** đạt được bằng SDK Flutter chuẩn (`Theme.of(context).platform` / `defaultTargetPlatform`), không cài thêm package nào ngoài `client/pubspec.yaml`.

### 4.1. Bảng Điều Khiển `.adaptive` (Apple Cupertino vs Material 3)
Nhóm **Apple (`TargetPlatform.iOS`, `TargetPlatform.macOS`)** dùng biến thể Cupertino qua API `.adaptive` của Material; nhóm **Material 3 (`TargetPlatform.android`, `TargetPlatform.windows`, `TargetPlatform.linux`)** dùng Material 3 chuẩn:

| Thành phần UI | Hiện trạng Codebase | Chuẩn `UI-D1` Bắt buộc (`.adaptive`) | Hành vi iOS / macOS | Hành vi Windows / Linux / Android |
| :--- | :--- | :--- | :--- | :--- |
| **Công tắc gạt** | `SwitchListTile` (`conversation_list_page.dart`, `settings_page.dart`) | `SwitchListTile.adaptive` / `Switch.adaptive` | Kiểu `CupertinoSwitch` mượt, màu `colorScheme.primary`. | Material 3 `Switch` có icon/thumb chuẩn M3. |
| **Vòng xoay tải** | `CircularProgressIndicator` (`conversation_list_page.dart`, `chat_room_page.dart`, `call_banners.dart`) | `CircularProgressIndicator.adaptive` | `CupertinoActivityIndicator` khi không cần vòng đo tiến độ xác định; riêng `CallReconnectingBanner` trên nền tối đặt `valueColor` tương phản cao. | Material 3 `CircularProgressIndicator` (giữ `strokeWidth: 2` cho badge/button nhỏ). |
| **Hộp thoại xác nhận** | `showDialog` + `AlertDialog` (`delete_account_dialog.dart`, `group_details_dialogs.dart`, v.v.) | `showAdaptiveDialog` + `AlertDialog.adaptive` cho xác nhận ngắn/nhạy cảm (Xóa tài khoản, Rời nhóm, Hỏi quyền macOS TCC, Báo cáo đầy phòng). | Render hộp thoại kiểu macOS/iOS với hành động phá hủy (`isDestructiveAction: true`) màu đỏ, hành động mặc định đậm (`isDefaultAction: true`). | Render Material 3 `AlertDialog` với `FilledButton` / `TextButton` đặt bên phải. |
| **Thanh cuộn & Vật lý cuộn** | Mặc định theo nền tảng | Bọc `Scrollbar` tường minh cho danh sách dài trên Desktop (`thumbVisibility: isDesktop`); giữ `BouncingScrollPhysics` trên iOS/macOS và `ClampingScrollPhysics` trên Android/Desktop. | Cuộn nảy mượt tự nhiên trên trackpad/touch. | Thanh cuộn mảnh `8dp` có hover track rõ ràng cho chuột trên Windows/Linux. |
| **Thanh tiêu đề & Nút quay lại** | `AppBar` | `AppBar` với căn giữa tiêu đề trên iOS (`centerTitle: true` khi ở Compact Mobile iOS), căn trái trên Android & Desktop (`centerTitle: false`). | Nút quay lại chevron chuẩn Apple (`Icons.arrow_back_ios_new` / mặc định Flutter iOS). | Nút quay lại Material (`Icons.arrow_back`), ẩn nút back khi phòng chat hiển thị ở cột Detail `>= 720px`. |

### 4.2. Desktop Affordances (Windows / macOS / Linux)
Áp dụng khi `defaultTargetPlatform` là `windows`, `macos`, `linux` (hoặc thiết bị có chuột `PointerDeviceKind.mouse`):

1. **Hover Toolbar trên Tin nhắn (`MessageHoverToolbar`)**:
   - Khi di chuột vào một `_MessageBubbleCard` (chưa bị thu hồi và không phải `markerKind` / `systemGroup`), hiện một thanh pill nổi gọn (`elevation: 3`, `radiusSm: 8dp`, padding `4dp`) ở góc trên đối diện cạnh tin nhắn chứa tối đa 4 nút icon `32x32dp` kèm `Tooltip`:
     - **Chỉnh sửa (`Icons.edit_outlined`)**: Chỉ hiện khi `isMine && message.msgType == text && within24h && message.serverMsgId != null`.
     - **Thu hồi (`Icons.undo` / `Icons.delete_outline`)**: Chỉ hiện khi `(isMine || myRole == owner || myRole == admin) && message.serverMsgId != null`.
     - **Sao chép (`Icons.copy_outlined`)**: Luôn hiện cho tin nhắn văn bản có `bodyText` (`Clipboard.setData`).
     - **Báo cáo (`Icons.flag_outlined`)**: Hiện cho tin nhắn của người khác (`!isMine`) để mở `ReportAbuseDialog` gắn sẵn `messageId`.
   - **An toàn Accessibility**: Mọi hành động trên Hover Toolbar đều **phải kích hoạt được bằng Menu chuột phải và phím `Tab`/nút "Tùy chọn tin nhắn"** để người dùng bàn phím/cảm ứng không bao giờ bị mất chức năng.

2. **Context Menu Chuột phải (`onSecondaryTapUp` + `showMenu`)**:
   - **Trên bong bóng tin nhắn**: Nhấn chuột phải mở menu ngữ cảnh tại tọa độ con trỏ với danh sách hành động nhất quán:
     `Chỉnh sửa` *(nếu hợp lệ)* | `Thu hồi` *(nếu hợp lệ)* | `Sao chép` | `---` | `Báo cáo` *(nếu `!isMine`)*.
   - **Trên dòng danh sách hội thoại (`ConversationList`)**: `Mở hội thoại` | `Họp nhóm SFU` *(nếu `isGroup`)* hoặc `Gọi video 1-1` *(nếu `!isGroup`)* | `Xem thông tin phòng`.
   - **Trên ô video `SfuParticipantTile` trong `GroupCallPage`**: `Ghim / Bỏ ghim ô này` | `Tắt/Bật âm cục bộ` *(nếu hỗ trợ)* | `Tạm dừng/Tiếp tục video luồng này` *(trừ chính mình)* | `Báo cáo thành viên`.
   - Trên Mobile (`< 720px` cảm ứng), nhấn giữ (`onLongPress`) mở `showModalBottomSheet` với danh sách hành động tương đương (`>= 48dp`/hàng).

3. **Focus Ring Tường minh & Tổ hợp Phím tắt Toàn cục**:
   - Bật `FocusManager.instance.highlightStrategy = FocusHighlightStrategy.alwaysTraditional` trên Desktop (hoặc mặc định tự động khi bấm phím) và cấu hình `focusColor` / viền `2.0dp` màu `AppSemanticColors.focusRing` cho toàn bộ nút, `ListTile`, tin nhắn, ô video `SfuParticipantTile` và nguồn màn hình `ScreenShareSourceDialog`.
   - **Bảng Phím tắt Bắt buộc (`CallbackShortcuts` / `Shortcuts` + `Actions`)**:

| Tổ hợp Phím tắt (Win/Linux / macOS) | Ngữ cảnh Hoạt động | Hành vi Chính xác |
| :--- | :--- | :--- |
| **`Ctrl + K`** / **`Cmd + K`** | Toàn bộ `AdaptiveWorkspaceShell` | Mở hoặc đưa focus ngay vào thanh tìm kiếm FTS5 (`FtsSearchPage` / ô tìm kiếm nhanh đầu Master Pane) để gõ từ khóa tiếng Việt không dấu/có dấu. |
| **`Escape`** | Toàn cục theo tầng ưu tiên (LIFO) | Đóng theo thứ tự từ trên xuống: (1) Context Menu / Popup đang mở → (2) Dialog / Bottom Sheet (nếu có quyền hủy) → (3) Thanh tìm kiếm đang mở → (4) Thu gọn ngăn phải `GroupInspector` (`>= 720px`). |
| **`Enter`** / **`Shift + Enter`** | Trong `MessageComposerBar` | `Enter` gửi tin nhắn (giữ `TextField` sẵn sàng gõ tiếp); `Shift + Enter` xuống dòng trong khung soạn. |
| **`ArrowUp` / `ArrowDown`** | Danh sách hội thoại / Kết quả FTS5 | Di chuyển focus giữa các phòng hoặc kết quả tìm kiếm; `Enter` để mở ngay. |
| **`M`** / **`V`** / **`S`** | Trong `GroupCallPage` / `CallPage` *(khi không focus ô nhập text)* | `M`: Bật/tắt Mic; `V`: Bật/tắt Camera; `S`: Mở `ScreenShareSourceDialog` / Dừng chia sẻ màn hình (Desktop). |
| **`PageUp` / `PageDown`** *(hoặc `Alt+Left/Right`)* | Trong `SfuVideoGrid` nhiều trang | Chuyển trang lưới video SFU (`9` ô/trang Desktop) trước/sau. |

---

## 5. Chuẩn Accessibility (WCAG 2.2 AA) & UX Phòng Vệ

### 5.1. Ma Trận Kiểm Chứng Độ Tương Phản Màu (Đã tính theo công thức Luminance WCAG 2.2)

| Cặp Màu Kiểm Chứng | Chế độ | Foreground | Background | Tỷ lệ Đo Thực tế | Ngưỡng WCAG 2.2 AA | Kết luận |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| Văn bản chính trên nền ứng dụng | Light | `#1A1C1E` | `#F8F9FA` | **`16.21 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản phụ (thời gian, preview) | Light | `#44474E` | `#F8F9FA` | **`8.83 : 1`** | `>= 4.5 : 1` | Đạt |
| Nút chính / Link (`primary`) trên nền | Light | `#0B57D0` | `#F8F9FA` | **`6.06 : 1`** | `>= 4.5 : 1` | Đạt |
| Chữ trắng trên nút chính (`onPrimary`) | Light | `#FFFFFF` | `#0B57D0` | **`6.39 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản chính trên nền Dark | Dark | `#E2E2E9` | `#111318` | **`14.41 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản phụ trên nền Dark | Dark | `#C4C6D0` | `#111318` | **`10.91 : 1`** | `>= 4.5 : 1` | Đạt |
| Nút chính (`primary`) trên nền Dark | Dark | `#A8C7FA` | `#111318` | **`10.81 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản trên `tertiaryContainer` (Highlight / Audio-First) | Light / Dark | `#1F1635` / `#EADDFF` | `#EADDFF` / `#4F378B` | **`13.30 : 1` / `7.23 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản trên `errorContainer` | Light / Dark | `#410002` / `#FFDAD6` | `#FFDAD6` / `#93000A` | **`13.26 : 1` / `7.24 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản trắng trên scrim ô video | Cả hai | `#FFFFFF` | `#0B0E14` | **`19.32 : 1`** | `>= 4.5 : 1` | Đạt |
| Viền Active Speaker trên nền Call Stage | Light / Dark | `#22C55E` / `#4ADE80` | `#0F1419` | **`8.12 : 1` / `10.62 : 1`** | `>= 3.0 : 1` *(UI Component)* | Đạt |
| Cảnh báo `Audio-First` trên `warningContainer` | Light / Dark | `#4A2800` / `#FFDEA6` | `#FFDEA6` / `#613900` | **`10.19 : 1` / `7.76 : 1`** | `>= 4.5 : 1` | Đạt |
| Huy hiệu Screen Share (`screenShareAccent`) | Light / Dark | `#FFFFFF` / `#EDE9FE` | `#6D28D9` / `#5B21B6` | **`7.10 : 1` / `7.57 : 1`** | `>= 4.5 : 1` | Đạt |
| Focus Ring điều hướng bàn phím | Light / Dark | `#1A56C4` / `#9ECAFF` | `#F8F9FA` / `#111318` | **`6.28 : 1` / `10.92 : 1`** | `>= 3.0 : 1` *(WCAG 2.4.11)* | Đạt |
| Viền ô nhập liệu / Đường phân cách (`outline`) | Light / Dark | `#74777F` / `#8E9099` | `#F8F9FA` / `#111318` | **`4.25 : 1` / `5.84 : 1`** | `>= 3.0 : 1` | Đạt |

### 5.2. Kích Thước Vùng Tương Tác (Hit Targets) & Quy Tắc Không Chỉ Dùng Màu Sắc
- **Touch Target Mobile (`< 720px` / Android / iOS)**: Mọi nút hành động, icon thanh công cụ, nút trang lưới video, nút đóng/hủy dialog và hàng danh sách bắt buộc đạt tối thiểu **`>= 48×48dp`** (`ConstrainedBox(minWidth: 48, minHeight: 48)` + `MaterialTapTargetSize.padded`).
- **Desktop Click Target (`Windows` / `macOS` / `Linux`)**: Mọi nút trong hover toolbar, thanh điều khiển video, nút phóng to/thu nhỏ `ScreenShareStage` và nút chuyển trang lưới đạt tối thiểu **`>= 32×32dp`** (vượt chuẩn WCAG 2.2 `2.5.8` `24×24 CSS px`), khoảng cách giữa hai nút kề nhau tối thiểu `4dp`–`8dp`.
- **Không dùng màu sắc làm tín hiệu duy nhất (WCAG 1.4.1)**:
  - *Active Speaker*: Viền xanh `3.0dp` **+** biểu tượng sóng âm `Icons.graphic_eq` **+** chữ/tooltip `"Đang nói"`.
  - *Audio-First (Mạng yếu)*: Màu hổ phách `warningContainer` **+** biểu tượng `Icons.network_check` **+** nhãn `"Mạng yếu — Chỉ âm thanh"`.
  - *Viewport Pause*: Lớp phủ tối trung tính **+** biểu tượng `Icons.pause_circle_outline` **+** chữ `"Video tạm dừng ngoài trang"`.
  - *Mất kết nối / Cưỡng bức rời*: Màu đỏ `error` **+** biểu tượng `Icons.error_outline` / `Icons.wifi_off` **+** thông điệp hành động rõ ràng.

### 5.3. Đặc Tả `Semantics` Labels & `liveRegion` Bắt Buộc (Screen Reader VI + EN)
Mọi thành phần tương tác mới ở GĐ3 bắt buộc gắn widget `Semantics(...)` tường minh:

| Thành phần Giao diện | Thuộc tính `Semantics` Bắt buộc | Mẫu Giá trị `label` (VI / EN) |
| :--- | :--- | :--- |
| **Nút Họp nhóm SFU** *(trên header phòng Group)* | `button: true`, `enabled: !conversationRemoved` | VI: `"Bắt đầu họp nhóm video SFU"` *(hoặc `"Tham gia họp nhóm SFU, đang có N người"`)*<br>EN: `"Start SFU group video call"` / `"Join active SFU group call (N participants)"` |
| **Nút Chia sẻ Màn hình** *(thanh điều khiển cuộc gọi)* | `button: true`, `toggled: screenShareActive` | VI: `"Chia sẻ màn hình"` *(khi tắt)* / `"Dừng chia sẻ màn hình"` *(khi bật)*<br>EN: `"Share screen"` / `"Stop sharing screen"` |
| **Ô thành viên trong `SfuVideoGrid` (`SfuParticipantTile`)** | `button: true` *(chạm/Enter để ghim)*, `selected: isPinned`, `liveRegion: false` | VI: `"<Tên>, đang nói, mic bật, camera bật"` / `"<Tên>, mic đang tắt, video tạm dừng ngoài trang"` / `"<Tên>, mạng yếu chỉ âm thanh"`<br>EN: `"<Name>, active speaker, microphone on, camera on"` / `"<Name>, muted, video paused off-page"` |
| **Thẻ người trình chiếu (`ScreenShareStage`)** | `label`, `image: false`, `liveRegion: true` *(khi mới bắt đầu/kết thúc)* | VI: `"<Tên> đang chia sẻ màn hình: <Tiêu đề nguồn>. Nhấn đúp hoặc dùng nút thu phóng để phóng to."`<br>EN: `"<Name> is sharing screen: <Source title>. Use zoom controls to inspect text."` |
| **Biểu ngữ `RECONNECT_MEDIA` & `Audio-First`** | `liveRegion: true`, `header: false` | VI: `"Cảnh báo mạng: Đang khôi phục kết nối media SFU"` / `"Mạng yếu: Luồng của <Tên> đã chuyển sang chỉ âm thanh"`<br>EN: `"Network notice: Reconnecting SFU media"` / `"Weak network: <Name> switched to audio-only"` |
| **Nút chuyển trang `SfuVideoGrid`** | `button: true`, `enabled: hasPrev/hasNext` | VI: `"Trang trước, đang ở trang 1 trên 2"` / `"Trang sau, đang ở trang 1 trên 2"`<br>EN: `"Previous video page, page 1 of 2"` / `"Next video page, page 1 of 2"` |
| **Thẻ chọn nguồn trong `ScreenShareSourceDialog`** | `button: true`, `selected: isSelected`, `radio: true` | VI: `"Màn hình 1, độ phân giải 2560 nhân 1440, tỷ lệ 150 phần trăm DPI"`<br>EN: `"Display 1, 2560 by 1440, 150 percent DPI scaling"` |
| **Cảnh báo cưỡng bức (`ROOM_CAPACITY_REACHED`, `PEER_KICKED`)** | `liveRegion: true` *(trên SnackBar/Banner)* | Thông báo tức thì nguyên nhân và bước tiếp theo mà không cướp focus đột ngột khi đang gõ trừ trường hợp modal lỗi bắt buộc đóng. |

---

## 6. Ánh Xạ Thành Phần Vào Kiến Trúc FSD 6 Tầng (`client/lib/`)

Tuân thủ 100% kiểm tra tự động của [check-dependency-policy.ps1](../../scripts/check-dependency-policy.ps1) (`shared (1) < entities (2) < features (3) < widgets (4) < pages (5) < app (6)`), không import ngược tầng, không import chéo giữa các slice trong `features/`, chỉ `shared/sdk/**` được import `src/rust/**`, và mọi tệp production `<= 400` dòng:

| Tầng FSD | Thư mục / Tệp Đề xuất cho GĐ3 (`WP-27a` & `WP-27b`) | Thành phần Design System & Trách nhiệm |
| :--- | :--- | :--- |
| **`1. shared/`** | `shared/ui/{app_theme,app_semantic_colors,app_spacing,app_breakpoints,adaptive_controls}.dart`<br>`shared/platform/screen_share_bridge.dart`<br>`shared/l10n/{l10n_keys,l10n_phase3_messages}.dart` | Design tokens Light/Dark, `.adaptive` primitives, breakpoints `<720` / `720..1099` / `>=1100`, MethodChannel/EventChannel `chat.videocall/screen_share` & `chat.videocall/screen_share_events` chia sẻ màn hình 5 OS (liệt kê nguồn + Windows DPI % + macOS TCC preflight + Linux GIO `GDBus` Portal), bộ từ khóa i18n GĐ3. |
| **`2. entities/`** | `entities/call/{sfu_call_entities,screen_share_entities}.dart` | Mô hình bất biến UI cho `SfuParticipantView` (Active Speaker, Viewport Pause, Audio-First per-stream, `textureId`) và `ScreenShareSourceInfo` (`dpiScalePercent`). *(Trạng thái UI shell 1/2/3 cột giữ tại `shared/ui/` & `pages/chat/` để không chồng lấn `WP-27a`)*. |
| **`3. features/`** | `features/call/{group_call_controller,sfu_viewport_debouncer,screen_share_controller}.dart` | Quản lý trạng thái SFU 3–16 người (`SfuRouterBackend` — `ADR-009`), Make-Before-Break `call_upgrade_to_sfu`, debounce `200–300ms` gọi `sfu_update_viewport`, xử lý `RECONNECT_MEDIA`, `ROOM_CAPACITY_REACHED`, `PEER_KICKED`, và thu hồi khi cửa sổ chia sẻ bị đóng. *(Giữ `features/chat` & `features/call` độc lập tuyệt đối)*. |
| **`4. widgets/`** | `widgets/chat/{conversation_master_pane,group_inspector_panel,message_hover_toolbar,message_context_menu}.dart`<br>`widgets/call/{sfu_video_grid,sfu_participant_tile,screen_share_stage,screen_share_source_dialog,macos_tcc_preflight_dialog,linux_portal_error_dialog,invite_third_party_sheet}.dart` | Tổ hợp UI tái sử dụng; nơi hợp nhất dữ liệu từ nhiều feature (`chat` + `call` + `contacts` + `safety`) mà vẫn giữ `features/` độc lập hoàn toàn. |
| **`5. pages/`** | `pages/chat/{adaptive_workspace_shell,conversation_list_page,chat_room_page,group_details_page}.dart`, `pages/{contacts,settings}/**`<br>`pages/call/{call_page,group_call_page}.dart` | Lắp ghép shell 1/2/3 cột thích ứng, gắn `CallbackShortcuts` (`Ctrl/Cmd+K`, `Escape`, `M`/`V`/`S`), điều phối nút `"Họp nhóm SFU"` và điều hướng mượt giữa P2P `CallPage` ↔ SFU `GroupCallPage`. |
| **`6. app/`** | `app/{app,router,app_call_coordinator}.dart` | Gắn `AppTheme.light()` / `AppTheme.dark()` với `AppSemanticColors`, cấu hình `ShellRoute` hỗ trợ `AdaptiveWorkspaceShell`, và giữ `AppCallCoordinator` điều hướng liền mạch khi nhận `CallUpgradeToSfu` / `PEER_KICKED`. |

---

## 7. Đề Xuất Hạng Mục Nền Tảng UI Cho Wave 2 (`WP-27a` vs `WP-27b`)

Để tránh 100% xung đột tệp khi 2 worker Flutter chạy song song ở Wave 2:
- **Phạm vi `WP-27a` (`UI-D1` Adaptive Shell & Desktop Affordances)**: Sở hữu `client/lib/shared/ui/**`, `client/lib/widgets/chat/**`, `client/lib/pages/{chat,contacts,settings}/**` (cài đặt toàn bộ Design Tokens, Breakpoints `<720 / 720..1099 / >=1100`, `.adaptive` controls, Hover Toolbar, Context Menu chuột phải, `Ctrl/Cmd+K`, `Escape`, và nút `"Họp nhóm SFU"`).
- **Phạm vi `WP-27b` (Group Call SFU 3–16, Make-Before-Break & Screen Share 5 OS)**: Sở hữu `client/lib/shared/platform/**`, `client/lib/shared/l10n/**`, `client/lib/entities/call/**`, `client/lib/features/call/**`, `client/lib/widgets/call/**`, `client/lib/pages/call/**` (tiêu thụ các Design Tokens từ `shared/ui/` do `WP-27a` chuẩn hóa hoặc khớp đúng chữ ký token đã khóa trong tài liệu này).
- **Phạm vi `WP-28b` (Tích hợp Wave 3)**: Nối FRB v2 `client/lib/shared/sdk/**` (`call_upgrade_to_sfu`, `sfu_send_control`, `sfu_update_viewport`, `SfuEventReceived`) với `app/router.dart` & `app/app_call_coordinator.dart`.

---

## 8. Mở Rộng Hệ Thống Thiết Kế Cho Giai Đoạn 4 (`GĐ4` — E2EE/SFrame, Encrypted SQLite/LAN QR, Low Storage & QUIC/Telemetry)

Giai đoạn 4 (`US-030`..`US-033`, `US-043`..`US-045`, `ADR-010`) giữ nguyên 100% nền tảng `UI-D1`, khóa cứng `client/pubspec.yaml` (**0 package UI/QR bên thứ 3 mới**), giữ nguyên trần `<= 400` dòng/tệp & `<= 60` dòng/hàm, và bổ sung các token/nguyên tử thiết kế chuyên biệt cho bảo mật đầu-cuối, mã hóa lưu trữ cục bộ, truyền LAN qua QR, cảnh báo đầy bộ nhớ `< 50 MB`, Telemetry tự nguyện Zero-PII và chỉ báo truyền tải `QUIC`/Geo-Region siêu gọn.

### 8.1. Mở Rộng `AppSemanticColors` Cho GĐ4 (`client/lib/shared/ui/app_semantic_colors.dart`)

> [!IMPORTANT]
> **Tương thích ngược 100% với GĐ3**: Toàn bộ `14` trường hiện có trong [app_semantic_colors.dart](../../client/lib/shared/ui/app_semantic_colors.dart) giữ nguyên tên và giá trị. Bổ sung `13` trường GĐ4 (tổng `27` trường, tệp vẫn giữ `~230` dòng `<< 400` dòng trần) với sắc thái **emerald-teal** riêng cho bảo mật E2EE/SFrame để không bao giờ nhầm với màu xanh lá `activeSpeakerRing` (`#22C55E`) hay tím `screenShareAccent` (`#6D28D9`).

| Token Mới (`AppSemanticColors`) | Light Value | Dark Value | Mục đích & Tỷ lệ Tương phản WCAG 2.2 AA |
| :--- | :---: | :---: | :--- |
| `e2eeVerifiedContainer` / `onE2eeVerifiedContainer` | `#D8F5EA` / `#0D6E52` | `#0D4A38` / `#B7F4DD` | Huy hiệu E2EE bật/đã xác minh Safety Number trong `ChatRoomAppBar`, `GroupInspector`, `SafetyNumberDialog`, thẻ SQLite đã mã hóa (`5.39 : 1` Light / `8.28 : 1` Dark). |
| `e2eeStageAccent` | `#6EE7B7` | `#6EE7B7` | Biểu tượng khiên/ổ khóa **SFrame E2EE** trên nền tối `callStageSurface` (`#0F1419`) của `GroupCallPage` & `ScreenShareStage` (`12.14 : 1`, vượt xa `3.0 : 1` & `4.5 : 1`). |
| `e2eeWarningContainer` / `onE2eeWarningContainer` | `#FFE4B5` / `#5C3000` | `#5C3400` / `#FFE4B5` | `E2eeKeyChangeBanner` khi thành viên đổi khóa định danh/cài lại app (`US-033` AC#3), cảnh báo Safety Number chưa đối chiếu, banner gián đoạn LAN Transfer ở `60%` (`9.06 : 1` Light / `8.74 : 1` Dark). |
| `desyncSurface` / `onDesyncSurface` | `#E8EEF9` / `#2B3548` | `#232D3F` / `#DCE6FA` | Thẻ placeholder `E2eeDesyncMessageCard` (*"Đang đồng bộ lại khóa bảo mật..."*) dịu mắt, phân biệt rõ với tin nhắn lỗi đỏ (`errorContainer`) và bong bóng chat thường (`10.57 : 1` Light / `11.02 : 1` Dark). |
| `storageCriticalContainer` / `onStorageCriticalContainer` | `#FFDAD6` / `#680008` | `#7A000C` / `#FFDAD6` | `LowStorageBanner` khi dung lượng trống `< 50 MB` (`US-031` AC#3), nhấn mạnh khẩn cấp nhưng tách biệt với lỗi phiên đăng nhập (`10.21 : 1` Light / `8.87 : 1` Dark). |
| `transferAccent` / `onTransferAccent` | `#0369A1` / `#FFFFFF` | `#075985` / `#E0F2FE` | Thanh tiến trình chunk `64 KiB` của Backup AEAD & LAN QR Transfer, mã đối chiếu SAS 6 số và nút `"Nối lại từ 60%"` (`5.93 : 1` Light / `6.59 : 1` Dark). |
| `transportBadgeContainer` / `onTransportBadgeContainer` | `#E0ECFF` / `#1E3A5F` | `#1C3554` / `#CFE2FF` | Pill siêu gọn (`height: 20–24dp`) hiển thị `QUIC` / `WSS` và mã vùng media (`ap-southeast`, `eu-central`, ...) không làm phình bố cục (`9.65 : 1` Light / `9.47 : 1` Dark). |

> **Quy tắc Bất Biến Cho Khung Mã QR (Light & Dark Mode)**: Vùng vẽ mã QR (trong `SafetyNumberDialog` & `LanQrTransferPage`) **luôn** vẽ module tối `#0B0E14` trên nền trắng cố định `#FFFFFF` (**`19.32 : 1`**) kèm viền tĩnh (*quiet zone*) trắng tối thiểu **`16dp`** xung quanh ở **cả Light lẫn Dark Mode** để camera điện thoại luôn bắt nét và giải mã tức thì mà không bị đảo cực màu.

### 8.2. Typography & Quy Chuẩn Hiển Thị Số Bảo Mật GĐ4

| Thành phần Số / Mã GĐ4 | Cấu hình Typography Chuẩn | Quy tắc Bố cục Desktop & Mobile |
| :--- | :--- | :--- |
| **Safety Number 60 chữ số** (`US-033`) | `fontFamilyFallback: ['SF Mono', 'Consolas', 'Roboto Mono', 'monospace']`, `fontSize: 16–18dp`, `height: 1.5`, `fontWeight: w600`, `letterSpacing: 1.5`, `FontFeature.tabularFigures()` | Luôn chia đúng **12 nhóm 5 chữ số** (`4 hàng × 3 cột` trên Compact `< 720px`; `3 hàng × 4 cột` hoặc `4 × 3` căn giữa trên Medium/Expanded `>= 720px`), khoảng cách giữa các nhóm `12–16dp`, bọc `SelectionArea` / nút `Sao chép` để đối chiếu ngoài băng. |
| **Mã Đối Chiếu SAS LAN Transfer** (`US-032`) | Monospace `24dp`, `w700`, `letterSpacing: 3.0`, `FontFeature.tabularFigures()` (định dạng `XXX-XXX`, ví dụ `482-917`) | Hiển thị nổi bật ngay dưới mã QR trên Thiết bị Gửi và màn hình xác nhận trên Thiết bị Nhận để người dùng đối chiếu mắt thường chống MITM trước khi bắt đầu bơm chunk `64 KiB`. |
| **Chỉ Số Tiến Trình, Khối & Dung Lượng** | `labelMedium` / `bodySmall` kèm bắt buộc `FontFeature.tabularFigures()` | Áp dụng cho `%` tiến trình (`60.0%`), bộ đếm khối (`600 / 1.000 khối`), tốc độ truyền (`18.4 MB/s`), dung lượng trống (`42.3 MB`), số tin nhắn đã hợp nhất (`12.450 tin`), chu kỳ Smart Heartbeat (`180s`), và độ trễ vùng media (`24 ms`). |
| **Pill Truyền Tải `QUIC` / `Geo-Region`** | `labelSmall` (`11dp`, `w600`, `maxLines: 1`, `overflow: TextOverflow.ellipsis`) | Chiều cao tối đa **`22dp`**, padding ngang `6dp`, chỉ hiện icon `12dp` + nhãn ngắn (`QUIC • ap-southeast` hoặc `WSS`), đặt gọn trong dòng phụ trạng thái kết nối hoặc `GroupCallAppBar` — **tuyệt đối không tạo hàng mới làm phình AppBar hay thu hẹp `SfuVideoGrid`**. |

### 8.3. Nguyên Tắc QR `0` Package Ngoài & Platform-Adaptive Controls GĐ4

1. **Vẽ & Đọc QR Không Sửa `client/pubspec.yaml`**:
   - **Sinh mã QR**: Lõi Rust (`core-sdk`) chịu trách nhiệm mã hóa payload (Safety Number fingerprint / LAN X25519 pairing URI) thành ma trận nhị phân `QrMatrixDto { size: u8, modules: Vec<bool> }` qua FRB v2; Flutter vẽ bằng widget thuần Dart `QrMatrixPainter extends CustomPainter` (`<= 90` dòng tại `client/lib/shared/ui/qr_matrix_painter.dart`) với hiệu năng zero-allocation.
   - **Quét / Đối chiếu QR Đa Nền Tảng (5 OS)**:
     - **Android / iOS**: Mở trình quét bản địa qua platform channel mỏng (`QrScanBridge` hoặc chọn từ ảnh/camera) + luôn kèm tùy chọn dự phòng `"Nhập / Dán mã đối chiếu"` để không bị kẹt khi thiếu quyền camera.
     - **Windows / macOS / Linux**: Mặc định ưu tiên luồng `"Dán mã ghép đôi LAN"` / `"Chọn ảnh QR"` + xác nhận 2 chiều bằng mã **SAS 6 số** (không bắt buộc máy Desktop phải có webcam).
2. **Bắt Buộc Dùng `.adaptive` Controls Cho Mọi Luồng GĐ4**:
   - **`SwitchListTile.adaptive` / `Switch.adaptive`**: (a) Công tắc bật E2EE cho hội thoại trong `GroupInspector`/`GroupDetailsPage`; (b) Công tắc **Opt-in Remote Telemetry Zero-PII** trong `SettingsPage` (mặc định **`false`**); (c) Công tắc kích hoạt mã hóa SQLite cục bộ.
   - **`showAdaptiveConfirmDialog` / `AlertDialog.adaptive`**: (a) Xác nhận bật E2EE theo hội thoại; (b) Xác nhận chấp nhận khóa mới sau cảnh báo `Key Change`; (c) Xác nhận `Hủy & Khôi phục sạch (Rollback)` khi ngắt LAN Transfer ở `60%`; (d) Xác nhận dọn nhanh bộ đệm media tạm (`< 50 MB`).
   - **`LinearProgressIndicator` + Văn bản `%` song hành**: Dùng thanh tiến trình xác định cho Encrypt-in-Place SQLite, Xuất/Nhập Backup AEAD và LAN Chunk Transfer (chuyển sang `CircularProgressIndicator.adaptive` chỉ ở pha chờ khởi tạo ngắn hoặc tái lập chỉ mục FTS5).

### 8.4. Chuẩn Accessibility (WCAG 2.2 AA) & `Semantics` Labels Bắt Buộc GĐ4

#### A. Ma Trận Kiểm Chứng Độ Tương Phản GĐ4 (Công thức Luminance WCAG 2.2)

| Cặp Màu Kiểm Chứng GĐ4 | Chế độ | Foreground | Background | Tỷ lệ Đo Thực tế | Ngưỡng WCAG 2.2 AA | Kết luận |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| Huy hiệu E2EE / SFrame trên `e2eeVerifiedContainer` | Light / Dark | `#0D6E52` / `#B7F4DD` | `#D8F5EA` / `#0D4A38` | **`5.39 : 1` / `8.28 : 1`** | `>= 4.5 : 1` | Đạt |
| Icon khóa E2EE trực tiếp trên nền ứng dụng | Light / Dark | `#0D6E52` / `#6EE7B7` | `#F8F9FA` / `#111318` | **`5.91 : 1` / `12.19 : 1`** | `>= 3.0 : 1` / `4.5 : 1` | Đạt |
| Biểu tượng SFrame trên sân khấu `callStageSurface` | Cả hai | `#6EE7B7` | `#0F1419` | **`12.14 : 1`** | `>= 4.5 : 1` | Đạt |
| Banner cảnh báo `Key Change` / LAN gián đoạn `60%` | Light / Dark | `#5C3000` / `#FFE4B5` | `#FFE4B5` / `#5C3400` | **`9.06 : 1` / `8.74 : 1`** | `>= 4.5 : 1` | Đạt |
| Placeholder lệch khóa `E2eeDesyncMessageCard` | Light / Dark | `#2B3548` / `#DCE6FA` | `#E8EEF9` / `#232D3F` | **`10.57 : 1` / `11.02 : 1`** | `>= 4.5 : 1` | Đạt |
| Banner `LowStorageBanner` (`< 50 MB`) | Light / Dark | `#680008` / `#FFDAD6` | `#FFDAD6` / `#7A000C` | **`10.21 : 1` / `8.87 : 1`** | `>= 4.5 : 1` | Đạt |
| Nút/thanh tiến trình `transferAccent` (Backup/LAN) | Light / Dark | `#FFFFFF` / `#E0F2FE` | `#0369A1` / `#075985` | **`5.93 : 1` / `6.59 : 1`** | `>= 4.5 : 1` | Đạt |
| Pill truyền tải `QUIC`/`WSS` & `Geo-Region` | Light / Dark | `#1E3A5F` / `#CFE2FF` | `#E0ECFF` / `#1C3554` | **`9.65 : 1` / `9.47 : 1`** | `>= 4.5 : 1` | Đạt |
| Mã QR (`qrForeground` trên `qrBackground` cố định) | Cả hai | `#0B0E14` | `#FFFFFF` | **`19.32 : 1`** | `>= 4.5 : 1` | Đạt |

#### B. Không Dùng Màu Sắc Làm Tín Hiệu Duy Nhất (WCAG 1.4.1) & Phím Tắt
- **E2EE / SFrame**: Màu `e2eeVerifiedContainer` **+** biểu tượng `Icons.lock` / `Icons.verified_user` **+** nhãn chữ `"E2EE"` / `"SFrame"`.
- **Key Change Warning**: Màu `e2eeWarningContainer` **+** biểu tượng `Icons.gpp_maybe` **+** câu mô tả tên thành viên đã đổi khóa **+** nút hành động rõ chữ.
- **Decryption Desync**: Màu `desyncSurface` + viền nét đứt/tinh tế `1dp` **+** biểu tượng `Icons.sync_lock` **+** chữ `"Đang đồng bộ lại khóa bảo mật..."` **+** nút `"Thử đồng bộ lại"`.
- **Low Storage `< 50 MB`**: Màu `storageCriticalContainer` **+** biểu tượng `Icons.storage` **+** số MB trống + dòng khẳng định giữ nguyên 100% tin nhắn text **+** nút `"Dọn nhanh bộ đệm media"`.
- **Điều hướng bàn phím**: `Tab` đi qua đầy đủ nút trong `E2eeKeyChangeBanner`, nút `"Thử đồng bộ lại"` trên tin nhắn Desync, công tắc Telemetry Opt-in, nút `"Dọn nhanh bộ đệm media"`, và nút `"Nối lại"` / `"Hủy & Khôi phục sạch"`. Phím `Escape` đóng `SafetyNumberDialog`, `EncryptedBackupWizard`, và hộp thoại xem mẫu JSON Telemetry (riêng lúc lõi đang ghi `Encrypt-in-Place` hoặc đang commit Backup/LAN, khóa `Escape`/`BarrierDismissible: false` để tránh hỏng tiến trình).

#### C. Bảng `Semantics` Labels & `liveRegion` Bắt Buộc GĐ4 (Screen Reader VI + EN)

| Thành phần Giao diện GĐ4 | Thuộc tính `Semantics` Bắt buộc | Mẫu Giá trị `label` (VI / EN) |
| :--- | :--- | :--- |
| **Lưới Safety Number 60 chữ số** | `container: true`, đọc tách từng nhóm 5 số (`readOnly: true`) | VI: `"Mã an toàn 60 chữ số gồm 12 nhóm: Nhóm 1: 1 2 3 4 5, Nhóm 2: ..."` *(chèn khoảng trắng hoặc đọc từng nhóm để Screen Reader không đọc thành số thập phân khổng lồ)*<br>EN: `"60-digit Safety Number in 12 groups: Group 1: 1 2 3 4 5, Group 2: ..."` |
| **Mã QR Safety Number / LAN Pairing** | `image: true`, `label` mô tả ngữ cảnh | VI: `"Mã QR đối chiếu bảo mật E2EE"` / `"Mã QR ghép đôi chuyển lịch sử LAN kèm mã SAS 4 8 2 9 1 7"`<br>EN: `"E2EE verification QR code"` / `"LAN history transfer pairing QR code with SAS 4 8 2 9 1 7"` |
| **`E2eeKeyChangeBanner`** | `liveRegion: true`, `container: true` | VI: `"Cảnh báo bảo mật: Khóa định danh của <Tên> đã thay đổi. Nhấn để xem và xác minh Safety Number."`<br>EN: `"Security warning: <Name>'s identity key changed. Activate to verify Safety Number."` |
| **`E2eeDesyncMessageCard`** | `container: true`, nút con `button: true` | VI: `"Tin nhắn đang đồng bộ lại khóa bảo mật. Nhấn Thử đồng bộ lại để yêu cầu khóa phiên mới."`<br>EN: `"Message resynchronizing security keys. Activate Retry sync to request fresh session keys."` |
| **Huy hiệu SFrame (`GroupCallPage`)** | `label`, `button: true` *(mở xem chi tiết SFrame/Safety Number)* | VI: `"Cuộc gọi nhóm đang bật mã hóa đầu cuối SFrame, máy chủ SFU không giải mã media"`<br>EN: `"Group call end-to-end encrypted with SFrame; SFU cannot decrypt media"` |
| **Thanh tiến trình Backup / LAN / Encrypt-in-Place** | `liveRegion: true` *(cập nhật theo mốc 10% hoặc khi gián đoạn/hoàn tất)* | VI: `"Đang chuyển lịch sử LAN: 60 phần trăm, 600 trên 1000 khối"` / `"Kết nối LAN gián đoạn tại 60 phần trăm. Chọn Nối lại hoặc Hủy và khôi phục sạch."`<br>EN: `"Transferring LAN history: 60 percent, 600 of 1000 chunks"` / `"LAN transfer interrupted at 60 percent. Choose Resume or Cancel and clean rollback."` |
| **`LowStorageBanner` (`< 50 MB`)** | `liveRegion: true`, `container: true` | VI: `"Cảnh báo bộ nhớ thiết bị còn dưới 50 megabyte. Dọn bộ đệm media tạm sẽ giữ nguyên 100 phần trăm tin nhắn văn bản."`<br>EN: `"Low storage warning: under 50 megabytes free. Clearing temporary media cache preserves 100 percent of text messages."` |
| **Switch Opt-in Remote Telemetry** | `toggled: telemetryEnabled`, `label` rõ Zero-PII | VI: `"Chia sẻ chỉ số kỹ thuật ẩn danh Zero-PII, tự nguyện, đang tắt"` *(hoặc `"đang bật"`)<br>EN: `"Opt-in anonymous Zero-PII technical telemetry, currently off"` / `"on"` |
| **Pill `QUIC` / `WSS` & `Geo-Region`** | `label` giải nghĩa đầy đủ chữ viết tắt | VI: `"Kết nối giao thức QUIC, vùng media ap-southeast"`<br>EN: `"Connected over QUIC transport, media region ap-southeast"` |

### 8.5. Ánh Xạ Thành Phần GĐ4 Vào Kiến Trúc FSD 6 Tầng (`client/lib/` — Phạm Vi `WP-39` & `WP-40`)

Tuân thủ nghiêm ngặt thứ tự 1 chiều `shared (1) < entities (2) < features (3) < widgets (4) < pages (5) < app (6)` của [check-dependency-policy.ps1](../../scripts/check-dependency-policy.ps1), trần `<= 400` dòng/tệp, không tạo tệp `utils`/`helpers`, và chỉ `shared/sdk/**` (`WP-40`) được phép import `src/rust/**`:

| Tầng FSD | Tệp / Thư mục GĐ4 (`WP-39` Wave 2 & `WP-40` Wave 3) | Trách nhiệm Thiết kế & Ranh giới Sở hữu |
| :--- | :--- | :--- |
| **`1. shared/`** | `shared/ui/{app_semantic_colors,qr_matrix_painter}.dart`<br>`shared/l10n/{l10n_keys,l10n_phase4_messages}.dart`<br>`shared/routing/app_routes.dart`<br>`shared/sdk/**` *(riêng `WP-40`)* | `WP-39`: Mở rộng `AppSemanticColors` (+13 token GĐ4), pure-Dart `QrMatrixPainter`, khóa `L10nKeys` + `L10nPhase4Messages` (VI + EN), thêm đường dẫn `AppRoutes` GĐ4.<br>`WP-40`: Nối FRB v2 `core-sdk/src/api/**` (E2EE, Encrypted VFS, Backup, LAN Transfer, Storage Eviction, Telemetry, QUIC/Region, `sfu_close_producer`). |
| **`2. entities/`** | `entities/e2ee/e2ee_entities.dart`<br>`entities/storage/storage_backup_entities.dart`<br>`entities/transport/transport_telemetry_entities.dart` | Mô hình bất biến UI cho `SafetyNumberView` (12 nhóm 5 số + `QrMatrixView`), `E2eeKeyChangeNotice`, `BackupTransferProgress`, `LanTransferSessionState` (kèm mốc `interruptedAtPercent` & `resumable`), `StorageHealthState` (`freeBytes < 50 MiB`), `TelemetryPreferenceState`, `TransportRegionStatus` (`quic`/`wss`, `regionId`). |
| **`3. features/`** | `features/e2ee/e2ee_controller.dart`<br>`features/storage/{encrypted_db_controller,backup_transfer_controller,storage_pressure_controller}.dart`<br>`features/settings/telemetry_transport_controller.dart` | Điều phối trạng thái độc lập từng slice (không import chéo giữa các thư mục con `features/`): bật E2EE theo hội thoại, đối chiếu/xác minh Safety Number, chấp nhận Key Change, gửi yêu cầu đồng bộ lại Desync, chạy Encrypt-in-Place / Export-Import Backup / LAN Chunk Resume-Rollback, gọi `evict_media_cache_lru`, bật/tắt Telemetry Opt-in, và phát `CLOSE_PRODUCER` trong `features/call/`. |
| **`4. widgets/`** | `widgets/e2ee/{e2ee_badge,safety_number_grid,e2ee_key_change_banner,e2ee_desync_message_card}.dart`<br>`widgets/storage/{low_storage_banner,encrypted_db_status_card,backup_password_form,lan_transfer_progress_card}.dart`<br>`widgets/settings/{telemetry_opt_in_card,transport_region_chip}.dart` | Các khối giao diện tái sử dụng theo Design System GĐ4, kết hợp nhiều slice an toàn ở tầng `widgets/`; bảo đảm hit targets `>= 48dp` Mobile / `>= 32dp` Desktop, `tabularFigures`, và `Semantics` đầy đủ. |
| **`5. pages/`** | `pages/e2ee/safety_number_dialog.dart`<br>`pages/storage/{storage_security_page,encrypted_backup_wizard_page,lan_qr_transfer_page}.dart`<br>Cập nhật `pages/chat/chat_room_page.dart`, `pages/call/group_call_page.dart`, `pages/settings/settings_page.dart` | Lắp ghép luồng đầy đủ 5 trạng thái (`Loading / Empty / Populated / Partial / Error`), tích hợp `LowStorageBanner`, `E2eeKeyChangeBanner`, `E2eeDesyncMessageCard`, badge SFrame trên `GroupCallPage`, Switch Telemetry Opt-in và pill `QUIC`/`Geo-Region` không làm phình layout. |
| **`6. app/`** | `app/{router,app_call_coordinator}.dart` *(riêng `WP-40`)* | Đăng ký các tuyến đường GĐ4 (`/conversations/:conversationId/security`, `/settings/storage-security`, `/settings/lan-transfer`) và nối luồng sự kiện `StoragePressureEvent`, `E2eeKeyChangedEvent`, `TransportChangedEvent` từ `core-sdk`. |

---

## 9. Wave 4.1 UX Polish & Anti-UUID Redesign

Để nâng cấp trải nghiệm Chat & Video Call đa nền tảng theo phong cách hiện đại tối giản (Telegram/WhatsApp trên nền `UI-D1`) và triệt tiêu hoàn toàn việc lộ raw UUID/ID lên giao diện:

1. **Avatar & Time/Formatter Tokens (`client/lib/shared/ui/`)**:
   - **`app_avatar.dart` (`AppAvatar`)**: Avatar tròn tất định theo `seedId`/`displayName` với bảng màu 8 cặp Light/Dark đạt tương phản WCAG AA (`0` blur/shadow nặng), trích xuất chữ cái đầu chuẩn tiếng Việt (`"An Nguyễn"` → `"AN"`, 1 từ → ký tự đầu), biểu tượng nhóm khi `isGroup: true`, và chấm trạng thái trực tuyến tùy chọn (`showOnlineDot` + `isOnline`).
   - **`app_formatters.dart`**: Chuẩn hóa `looksLikeRawUuid`, `safeConversationTitle` (chặn tuyệt đối hiển thị UUID thô hoặc `"Phòng <uuid>"`, fallback sạch về `'Nhóm chat'` / `'Cuộc trò chuyện'`), `formatConversationTime` (`HH:mm`, `'Hôm qua'`, `dd/MM`, `dd/MM/yy`), `formatMessageClockTime` (`HH:mm`), `formatDateSeparator` (`'Hôm nay'`, `'Hôm qua'`, `dd/MM/yyyy`), `isSameCalendarDay`, `formatCallDuration` (`mm:ss` / `hh:mm:ss`), và `formatFileSize` (`B` / `KB` / `MB`).
2. **Material 3 Tonal Theme Refinements (`app_theme.dart`)**:
   - Giữ nguyên `_seedColor = Color(0xFF1A73E8)`, `_buildVietnameseTextTheme`, `scrollbarTheme` và `AppSemanticColors`; tinh chỉnh `appBarTheme` (`scrolledUnderElevation: 0`, `surfaceTintColor: Colors.transparent`), `navigationBarTheme`, `cardTheme` (`CardThemeData` phẳng `elevation: 0` với viền `outlineVariant` mảnh) và `inputDecorationTheme` (bo tròn `AppRadii.md`, filled tonal).
3. **Bổ sung L10n Cuộc gọi Kết thúc (`l10n_keys.dart` & `l10n_phase2_messages.dart`)**:
   - `callActionRedial` (`'Gọi lại'` / `'Call again'`), `callEndedDurationLabel` (`'Thời lượng: {duration}'` / `'Duration: {duration}'`), `callPhaseReturning` (`'Đang quay về phòng chat...'` / `'Returning to chat...'`).
4. **Quy tắc UX Bổ sung**:
   - **Ended Call Auto-Return (`1.5s`)**: Màn hình kết thúc cuộc gọi hiển thị avatar + tên sạch (không lộ ID), thời lượng, nút `Gọi lại` / `Đóng` và tự động quay về phòng chat sau `1.5s`.
   - **Message Grouping & `@username` Picker**: Gom nhóm tin nhắn liên tiếp cùng người gửi trong cùng ngày kèm dải phân cách ngày, và ưu tiên chọn người dùng theo `@username` / `displayName` thay vì nhập UUID thủ công.

---

## 10. Wave 5 Unified Visual Design System v2 (5-OS Production Overhaul)

Wave 5 hợp nhất toàn bộ ngôn ngữ thị giác của ứng dụng trên 5 hệ điều hành (Android, iOS, Windows, macOS, Linux) theo kết quả đối chuẩn [ux-benchmark-research.md](../01-discovery/ux-benchmark-research.md) và kiểm toán kỹ thuật của Wave 5 UX Design Council, đồng thời giữ chặt 4 bất biến: **0 package UI ngoài `client/pubspec.yaml`**, **0 `BackdropFilter` nặng**, **0 animation lặp vô hạn**, và **tương thích 100% với bộ 178 tests hiện hữu** + chuẩn **WCAG 2.2 AA**.

### 10.1. Thang Phân Tầng Bề Mặt 5 Bậc (Curated Surface Ladder — Light & Dark)

Thay vì dùng `ColorScheme.fromSeed(seedColor: Color(0xFF1A73E8))` nguyên bản khiến các cột Desktop và nền phòng chat phẳng nhạt, `AppTheme` vẫn giữ nguyên hạt giống thương hiệu `#1A73E8` (bảo toàn `primary` `#0B57D0` Light / `#A8C7FA` Dark) nhưng tinh chỉnh có chủ đích nhóm vai trò neutral/surface qua `colorScheme.copyWith(...)` thành **5 bậc độ sâu rõ rệt bằng sắc độ phẳng** (0 đổ bóng nặng, 0 blur):

| Bậc Bề Mặt | Vai trò Token (`ColorScheme` / `AppSemanticColors`) | Light Hex | Dark Hex | Khu vực Áp dụng Cụ thể |
| :--- | :--- | :---: | :---: | :--- |
| **Bậc 1 — Chrome Điều hướng** | `colorScheme.surfaceContainerLow` | `#EEF2F7` | `#10141C` | `AdaptiveWorkspaceNavRail` (`72dp`), Mobile Bottom `NavigationBar`, nền dock `MessageComposerBar`, footer `MasterConnectionFooter`. |
| **Bậc 2 — Workspace Panes** | `colorScheme.surface` | `#F8FAFC` | `#151A23` | `ConversationMasterPane` (`320dp`), `GroupInspectorPanel` (`300dp`), nền `Scaffold` cho Auth, Contacts, Search, Settings, Devices, Storage/LAN QR. |
| **Bậc 3 — Chat Reading Canvas** | `semantic.chatCanvasSurface` | `#EDF2F8` | `#0D1117` | Nền phòng chat `MessageBubbleList` & `EmptyWorkspaceDetail` — sắc xám-xanh dịu mắt tách bạch tức thì với Master List và làm nổi bật bong bóng tin nhắn. |
| **Bậc 4 — Content Surfaces & Bubbles** | `colorScheme.surfaceContainerLowest` *(Cards)*<br>`semantic.incomingBubbleSurface`<br>`semantic.outgoingBubbleSurface` | `#FFFFFF`<br>`#FFFFFF`<br>`#D4E7FF` | `#1B222E`<br>`#1E2532`<br>`#1A457A` | `SettingsSectionCard`, thẻ Auth/Contacts/Devices (`surfaceContainerLowest` + viền `outlineVariant`); bong bóng đối phương (`incoming`) và bong bóng của tôi (`outgoing`). |
| **Bậc 5 — Elevated Overlays** | `colorScheme.surfaceContainerHigh`<br>`colorScheme.surfaceContainerHighest` | `#E4EAF2`<br>`#D8E1EC` | `#222A38`<br>`#2B3445` | `Dialog`, `ModalBottomSheet`, `PopupMenu`, `MessageHoverToolbar` (`elevation: 3`), ô nhập liệu tonal, chip ngày trên timeline. |

#### Tinh chỉnh Văn bản & Đường kẻ trên Curated Surface Ladder (`ColorScheme.copyWith`)
| Token `ColorScheme` | Light Hex | Dark Hex | Vai trò |
| :--- | :---: | :---: | :--- |
| `onSurface` | `#141923` | `#E6ECF5` | Văn bản chính (`text-primary`), tiêu đề `AppBar`, nội dung danh sách. |
| `onSurfaceVariant` | `#4B5565` | `#A6B1C2` | Văn bản phụ (`text-secondary`), preview tin nhắn, timestamp, nhãn phụ đề. |
| `secondaryContainer` / `onSecondaryContainer` | `#DBE7FB` / `#132645` | `#223552` / `#D8E6FF` | Mục hội thoại đang chọn trên Master List, indicator `NavigationBar`/`NavigationRail`, chip phụ. |
| `outline` / `outlineVariant` | `#6E7A8D` / `#D5DEE9` | `#8492A6` / `#2B3445` | Đường chia cột `1dp` (`VerticalDivider`), viền thẻ phẳng, viền ô nhập liệu. |

### 10.2. Mở Rộng `AppSemanticColors` Cho Wave 5 (`client/lib/shared/ui/app_semantic_colors.dart`)

> [!IMPORTANT]
> **Bảo toàn tuyệt đối 27 trường GĐ3–GĐ4**: Toàn bộ 27 trường hiện hữu (`callStageSurface`, `activeSpeakerRing: #22C55E / #4ADE80`, E2EE/SFrame/Storage/Transport...) giữ nguyên tên và giá trị. Bổ sung **15 trường Wave 5** (tổng `42` trường, `app_semantic_colors.dart` dự kiến `~310–340` dòng `<< 400` dòng trần).

| Token Wave 5 (`AppSemanticColors`) | Light Hex | Dark Hex | Vai trò Thiết kế |
| :--- | :---: | :---: | :--- |
| `chatCanvasSurface` | `#EDF2F8` | `#0D1117` | Nền phòng chat & vùng chờ Workspace Detail. |
| `outgoingBubbleSurface` | `#D4E7FF` | `#1A457A` | Nền bong bóng tin nhắn của mình (`isMine`) — dịu mắt khi đọc lâu, hiển thị tệp/link/lỗi rõ ràng. |
| `onOutgoingBubble` | `#0B2545` | `#EAF2FF` | Văn bản chính trong bong bóng của mình (metadata dùng `#334E6F` Light / `#C2D6F2` Dark hoặc `alpha: 0.78`). |
| `incomingBubbleSurface` | `#FFFFFF` | `#1E2532` | Nền bong bóng tin nhắn đối phương (`!isMine`). |
| `onIncomingBubble` | `#141923` | `#E6ECF5` | Văn bản chính trong bong bóng đối phương. |
| `incomingBubbleBorder` | `#D5DEE9` | `#2B3445` | Viền hairline `1dp` quanh bong bóng đối phương giúp sắc nét trên nền `chatCanvasSurface`. |
| `callDockSurface` | `#18202A` | `#141A22` | Nền floating dock điều khiển cuộc gọi dùng chung cho `CallPage` & `GroupCallPage`. |
| `callControlSurface` | `#263140` | `#242E3D` | Nền nút tròn trạng thái mặc định trong `AppCallActionButton`. |
| `callControlActiveSurface` | `#F1F5F9` | `#F1F5F9` | Nền nút tròn khi kích hoạt/bật toggle (Mic muted, Cam bật, Loa ngoài) tạo tương phản tức thì. |
| `onCallControlActive` | `#0F1419` | `#0F1419` | Màu icon trên `callControlActiveSurface`. |
| `callDangerSurface` | `#DC2626` | `#DC2626` | Nền nút tròn Kết thúc / Từ chối cuộc gọi (`call_end`). |
| `onCallDanger` | `#FFFFFF` | `#FFFFFF` | Màu icon trên `callDangerSurface`. |
| `callSidebarSurface` | `#151B23` | `#12171F` | Nền tối của `GroupCallParticipantSidebar` (`Expanded >= 1100px`) hài hòa 100% với `callStageSurface`. |
| `callReturnBarSurface` | `#166534` | `#14532D` | Nền thanh gọi nổi toàn cục `ActiveCallReturnBar` — xanh lá định danh rõ ràng, độ tương phản cao. |
| `onCallReturnBar` | `#FFFFFF` | `#DCFCE7` | Văn bản, thời lượng `tabularFigures` và icon trên `ActiveCallReturnBar`. |

### 10.3. Chat Canvas, Grouped Bubbles, Media Cards & Smart Composer

1. **Nhịp đọc Bong bóng Tin nhắn (`MessageBubbleList` & `MessageBubbleCard`)**:
   - **Khoảng cách phân cụm**: Tin nhắn liên tiếp cùng người gửi trong cửa sổ `3 phút` cách nhau **`2dp`** (`top: 2`); giữa hai cụm khác người gửi hoặc khác khung giờ cách nhau **`10dp`** (`top: 10`), giúp mắt quét mạch hội thoại tự nhiên hơn.
   - **Neo Avatar nhóm trùng đuôi bong bóng**: Trên phòng nhóm (`isGroup && !isMine`), `Row(crossAxisAlignment: CrossAxisAlignment.end)` neo `AppAvatar(radius: 14)` tại **`isLastInGroup`** thẳng hàng với góc đuôi **`4dp`** (`tail`) của bong bóng cuối cụm (theo chuẩn Telegram/Signal); tên tác giả giữ nguyên ở **`isFirstInGroup`** (`labelMedium`, `w600`).
   - **Bo góc bất đối xứng**: Góc ngoài `18dp`, góc nối trong cụm `6dp`, góc đuôi tin cuối cụm `4dp`. Bong bóng đối phương luôn có viền hairline `1dp` màu `semantic.incomingBubbleBorder`.
   - **Thẻ Media Đính kèm Phân cấp**: Trong bong bóng chứa `mediaId`, tách rõ 2 sắc thái thị giác trên nền phủ nhẹ (`surfaceTint` + viền hairline `1dp`, `AppRadii.md`):
     - *Ảnh (`image/*`)*: Khung badge `36×36dp` (`primaryContainer` / `onPrimaryContainer` + `Icons.image_outlined`), tên tệp `w600`, dung lượng `tabularFigures`, nhãn mở xem ảnh.
     - *Tệp tài liệu*: Khung badge `36×36dp` (`secondaryContainer` / `onSecondaryContainer` + `Icons.description_outlined`), tên tệp `maxLines: 2`, dung lượng `tabularFigures`, dấu hiệu tệp hết hạn (`isMediaExpired`) dùng `errorContainer`/`onErrorContainer`.
   - **Welcome Card cho Phòng Chat Trống**: Khi `messages.isEmpty`, hiển thị thẻ chào mừng gọn gàng ở trung tâm `chatCanvasSurface` (`AppEmptyState` có `AppAvatar(radius: 32)`, tiêu đề phòng sạch, chip E2EE nếu bật, và giữ nguyên chuỗi hướng dẫn `'Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'` để tương thích tuyệt đối với widget tests).
2. **Smart Composer (`MessageComposerBar`)**:
   - **Tối ưu hiệu năng bằng `ValueListenableBuilder<TextEditingValue>`**: Lắng nghe cục bộ `widget.controller` ngay quanh nút Gửi (`0` `setState` lên `ChatRoomPage`).
   - **Chuyển trạng thái kích hoạt (giữ nguyên hợp đồng test)**: Widget `IconButton(icon: Icon(Icons.send))` **luôn tồn tại trong cây widget** (không ẩn khỏi cây); khi `text.trim().isEmpty` dùng nền tonal dịu (`colors.surfaceContainerHigh`, icon `colors.onSurfaceVariant`), khi có ký tự chuyển mượt trong `AppDurations.resolve(context, AppDurations.fast)` (`180ms`) sang `colors.primary` / `colors.onPrimary`.
   - **Gợi ý gọn gàng cho Desktop**: `hintText` rút gọn thành `'Nhập tin nhắn...'` trên mọi độ rộng (tránh cắt cụt ở `Medium 720px`), bổ sung `Tooltip` trên nút Gửi (`'Gửi (Enter · Shift+Enter xuống dòng)'` trên Desktop, `'Gửi'` trên Mobile). Vùng chạm nút đính kèm và nút Gửi `>= 48×48dp` trên Mobile, `>= 36×36dp` trên Desktop.

### 10.4. Hợp Nhất Sân Khấu Cuộc Gọi 1-1 & Nhóm SFU (`Unified Call Stage`)

Triệt tiêu hoàn toàn sự đứt gãy thị giác giữa `CallPage` (tối) và `GroupCallPage` (sáng): **cả 2 màn hình chia sẻ 1 ngôn ngữ sân khấu tối thống nhất**:

1. **Sân khấu Tối Toàn Phần (`callStageSurface`)**:
   - `Scaffold(backgroundColor: semantic.callStageSurface)` áp dụng bắt buộc cho **cả `CallPage` và `GroupCallPage`** ở mọi pha (`Joining / Ringing / Active / Reconnecting / EmptyWaiting / CapacityError / Ended`).
   - `GroupCallParticipantSidebar` (`Expanded >= 1100px`) dùng `semantic.callSidebarSurface` (`#151B23` / `#12171F`), đường phân cách mảnh `onCallScrim` `12% alpha`, văn bản `onCallScrim`.
   - `GroupCallEmptyWaitingView` & `GroupCallCapacityOrErrorView` dùng thẻ tối `callTileSurface` (`#1B222C` / `#171C24`, bo `20dp`, viền `onCallScrim` `12% alpha`), chữ `onCallScrim`.
   - `SfuParticipantTile` dùng **`AppAvatar`** (thay `Icon(Icons.person)`) khi tắt cam / Audio-First / Viewport Pause, viền mặc định `onCallScrim` `14% alpha`, viền Active Speaker `3dp` màu `activeSpeakerRing` (`#22C55E` / `#4ADE80`).
2. **Thanh Tiêu Đề Sân Khấu Gọn (`CallStageAppBar` & `GroupCallAppBar`)**:
   - Nền trong suốt trên `callStageSurface`, foreground `onCallScrim`, `elevation: 0`.
   - Nút trái luôn là **Thu nhỏ cuộc gọi** (`Icons.keyboard_arrow_down_rounded`, tooltip `callActionMinimize`) khi phiên còn sống.
   - Khu tiêu đề 2 tầng gọn: Hàng 1 là tên đối phương/nhóm sạch (`1` dòng ellipsis); Hàng 2 là dòng trạng thái + đồng hồ `MM:SS` (`tabularFigures`) + cụm pill tối siêu gọn (`[🔒 SFrame]`, `[12/16]`, `[ap-se]`), tránh nhồi 5 chip chen chúc trên 1 hàng ở Mobile `390px`.
3. **Local PiP Góc Phải Sạch**:
   - Mobile: `108×148dp` (`AppRadii.lg: 16dp`), Desktop landscape: `160×112dp`; đặt góc trên-phải cách mép `16dp`, viền `1.5dp` `onCallScrim` `24% alpha`, không che nhãn trạng thái đối phương ở đáy.
4. **Floating Circular Control Dock (`AppCallControlDock` + `AppCallActionButton`)**:
   - **Khung dock (`AppCallControlDock`)**: Nền `semantic.callDockSurface`, bo góc `28dp`, viền `1dp` `onCallScrim` `12% alpha`, mật độ thích ứng theo breakpoint để **đủ 5 nút gọi 1-1 nằm gọn trên đúng 1 hàng ở Mobile `390px`**:
     - **`Compact (< 720px)`**: Padding ngang ngoài quanh dock `12dp`, padding trong dock `horizontal: 12, vertical: 10`, `Wrap(alignment: WrapAlignment.center, spacing: 8, runSpacing: 10)`, mỗi nút bọc `ConstrainedBox(maxWidth: 60)` (`5 × 60 + 4 × 8 = 332dp <= 342dp` vùng khả dụng trên màn `390dp`).
     - **`Medium / Expanded (>= 720px)`**: Padding ngang ngoài `16dp`, padding trong dock `horizontal: 16, vertical: 12`, `Wrap(alignment: WrapAlignment.center, spacing: 12, runSpacing: 10)`, mỗi nút bọc `ConstrainedBox(maxWidth: 72)`.
   - **Nút tròn chuẩn (`AppCallActionButton`)**:
     - Hình tròn kích thước **`48×48dp` (Mobile)** / **`44×44dp` (Desktop)**, icon `22dp`.
     - **Nhãn ngắn L10n bắt buộc hiển thị ngay bên dưới vòng tròn** (`SizedBox(height: 4)` + `Text(label, style: labelSmall, color: onCallScrim 90%, maxLines: 1, overflow: ellipsis)` trong giới hạn `maxWidth: 60` Mobile / `72` Desktop), bảo đảm người dùng mới hiểu ngay mọi nút và giữ nguyên 100% hợp đồng `find.text(L10nKeys.resolve(...))` trong bộ test.
     - 5 biến thể vai trò (`AppCallActionRole`):
       - `standard` (mặc định): nền `callControlSurface` (`#263140`), icon `onCallScrim` (`#FFFFFF`).
       - `active` (đang bật/toggle như Mic tắt, Cam bật, Loa ngoài): nền `callControlActiveSurface` (`#F1F5F9`), icon `onCallControlActive` (`#0F1419`).
       - `accent` (đang Chia sẻ màn hình): nền `screenShareAccent` (`#6D28D9`), icon `onScreenShareAccent` (`#FFFFFF`).
       - `positive` (Nghe thoại / Nghe video cuộc gọi đến): nền `activeSpeakerRing` (`#22C55E`), icon `callStageSurface` (`#0F1419`).
       - `danger` (Kết thúc / Từ chối): nền `callDangerSurface` (`#DC2626`), icon `onCallDanger` (`#FFFFFF`).
     - Trạng thái `disabled` (ví dụ `Lật cam` khi camera đang tắt): nền `onCallScrim` `8% alpha`, icon & nhãn `onCallScrim` `38% alpha`.
     - Bắt buộc bọc `Semantics(button: true, toggled: isActive, enabled: onPressed != null, label: label)`.
5. **Đồng bộ `ActiveCallReturnBar`**:
   - Dùng `semantic.callReturnBarSurface` (`#166534` Light / `#14532D` Dark) + `semantic.onCallReturnBar` (`#FFFFFF` / `#DCFCE7`).
   - Bổ sung chấm tròn trạng thái sống tĩnh (`8dp`, màu **`#4ADE80`** kèm viền mảnh `1dp` `onCallReturnBar` đạt **`4.66 : 1`** trên Light `#166534` và **`5.23 : 1`** trên Dark `#14532D`, **0 animation lặp vô hạn**), giữ `AppAvatar`, tên sạch, thời lượng ` · MM:SS` (`tabularFigures`), gợi ý `callBannerTapToReturn`.
   - Các nút hành động nhanh (Mic, Nghe thoại/Video, Kết thúc) dùng kiểu nút tròn đồng bộ `AppCallActionButton`, kích thước vùng chạm **`>= 44–48dp`** trên Mobile (`>= 36dp` trên Desktop).
6. **Quy chuẩn Trạng thái Khôi phục Cuộc gọi (`CallPeerReconnecting` & `ActiveSfuRoomBanner`)**:
   - **Trên sân khấu 1-1 (`CallPeerReconnecting` / `ACTIVE_CALL_RECOVERY`)**: Dùng `AppNoticeBanner(tone: callStage, variant: topStrip, isLoading: true, liveRegion: true)` đặt ngay dưới `CallStageAppBar` trên nền `callStageSurface` (chữ `onCallScrim`, spinner thích ứng `AdaptiveLoadingIndicator(size: 16)`, **0** làm mờ hay che khuất `AppCallControlDock`). Nút tròn Đỏ `Kết thúc` (`callDangerSurface`) **luôn ở trạng thái `enabled`** để người dùng có thể chủ động cúp máy bất cứ lúc nào trong cửa sổ chờ `20s`.
   - **Gợi ý quay lại phòng nhóm SFU (`ActiveSfuRoomBanner`)**: Khi ứng dụng mở lại sau khi bị tắt và có phòng SFU còn sống (`ACTIVE_SFU_ROOM_AVAILABLE`), hiển thị bằng `AppNoticeBanner(tone: info, variant: topStrip, liveRegion: true)` (hoặc biến thể `callStage` nếu đặt trên vùng tối) kèm `AppAvatar(isGroup: true)`, tên phòng sạch + số người tham gia `tabularFigures`, nút chính `"Tham gia lại"` và nút phụ `"Bỏ qua"`. Cố ý tách biệt màu với `ActiveCallReturnBar` (`callReturnBarSurface` xanh lá chỉ dùng khi thiết bị đang thực sự nối media) để người dùng biết rõ **chưa bật mic/cam** cho tới khi tự bấm `"Tham gia lại"`.

### 10.5. Ngữ Pháp `ThemeData` Đầy Đủ 18 Sub-Themes (`app_theme.dart` + `app_component_themes.dart`)

Để xóa bỏ hoàn toàn style tự phát ở từng trang mà vẫn giữ mỗi tệp `<= 240` dòng (`<< 400`), `AppTheme` tách cấu hình 18 sub-themes sang `client/lib/shared/ui/app_component_themes.dart`:

| # | Sub-Theme trong `ThemeData` | Quy chuẩn Thiết kế Wave 5 (Light & Dark) |
| :-: | :--- | :--- |
| 1 | `appBarTheme` | `elevation: 0`, `scrolledUnderElevation: 0`, `surfaceTintColor: transparent`, nền `surface`, chữ `onSurface`, `titleTextStyle: titleMedium`. |
| 2 | `navigationBarTheme` | `elevation: 0`, nền `surfaceContainerLow`, indicator `secondaryContainer`, nhãn `labelMedium`, chiều cao `68dp`, không `surfaceTintColor`. |
| 3 | `navigationRailTheme` | Nền `surfaceContainerLow`, indicator `secondaryContainer` bo pill, icon selected `onSecondaryContainer`, unselected `onSurfaceVariant`, `minWidth: 72`. |
| 4 | `cardTheme` | `elevation: 0`, `surfaceTintColor: transparent`, nền `surfaceContainerLowest`, bo `AppRadii.md` (`12dp`), viền `1dp` `outlineVariant`, `margin: EdgeInsets.zero`. |
| 5 | `inputDecorationTheme` | `filled: true`, `fillColor: surfaceContainerHigh` (`60% alpha`), bo `AppRadii.md` (`12dp`), viền `outlineVariant`, focus `primary` `1.5dp`, error `error` `1.5dp`, padding `12h × 12v`. **Cấm** hardcode `OutlineInputBorder()` ở pages/widgets. |
| 6 | `filledButtonTheme` | Bo `AppRadii.md` (`12dp`), `minimumSize: Size(48, 44)` (tự mở `>= 48` với `MaterialTapTargetSize.padded` trên Mobile), chữ `labelLarge` `w600`. |
| 7 | `outlinedButtonTheme` | Bo `AppRadii.md` (`12dp`), viền `1dp` `outlineVariant`, `minimumSize: Size(48, 44)`, hover `hoverSurface`. |
| 8 | `textButtonTheme` | Bo `AppRadii.sm` (`8dp`), padding `12h × 8v`, `minimumSize: Size(44, 40)`. |
| 9 | `iconButtonTheme` | `hoverColor: hoverSurface`, `focusColor: focusRing` (`24% alpha`), giữ chuẩn hit target theo mật độ nền tảng. |
| 10 | `dialogTheme` | `elevation: 3`, `surfaceTintColor: transparent`, nền `surface`, bo `AppRadii.lg` (`16dp`), viền `1dp` `outlineVariant`, `titleTextStyle: titleMedium`. |
| 11 | `bottomSheetTheme` | `elevation: 3`, `surfaceTintColor: transparent`, nền `surface`, bo 2 góc trên `20dp`, `showDragHandle: true`, `dragHandleColor: outlineVariant`. |
| 12 | `snackBarTheme` | `behavior: SnackBarBehavior.floating`, bo `AppRadii.md` (`12dp`), `elevation: 3`, nền tương phản `inverseSurface`, chữ `onInverseSurface`, action `inversePrimary`. |
| 13 | `chipTheme` | Bo `AppRadii.pill`, nền `surfaceContainerHigh`, viền `outlineVariant`, `labelStyle: labelMedium`, padding gọn không phình chiều cao. |
| 14 | `listTileTheme` | Bo góc hover/select `AppRadii.sm`, `iconColor: onSurfaceVariant`, `subtitleTextStyle: bodySmall`, `minVerticalPadding: 8`. |
| 15 | `dividerTheme` | `thickness: 1`, `space: 1`, `color: outlineVariant` (tạo ranh giới 3 pane sắc nét kiểu Linear/Telegram). |
| 16 | `popupMenuTheme` | `elevation: 3`, `surfaceTintColor: transparent`, nền `surface`, bo `AppRadii.md` (`12dp`), viền `1dp` `outlineVariant`. |
| 17 | `tooltipTheme` | Bo `AppRadii.sm` (`8dp`), padding `10h × 6v`, nền `inverseSurface`, chữ `labelSmall` `onInverseSurface`, `waitDuration: 450ms`. |
| 18 | `scrollbarTheme` | Dày `8dp`, bo `AppRadii.xs`, thumb `onSurfaceVariant` (`35%` nghỉ / `65%` hover-drag). |

### 10.6. Danh Mục 7 Shared UI Primitives Wave 5 (`client/lib/shared/ui/` — FSD Tầng 1)

Mọi primitive đặt tại `client/lib/shared/ui/` (chỉ import `package:flutter/**` và `shared/ui/**`, không import `entities/features/widgets/pages`), giữ mỗi tệp `<= 260` dòng (`<< 400` dòng trần):

| Tệp trong `client/lib/shared/ui/` | Thành phần Xuất khẩu | Biến thể & Trạng thái Tương tác | Thay thế Code Trùng lặp Nào |
| :--- | :--- | :--- | :--- |
| `app_semantic_colors.dart` | `AppSemanticColors` (42 tokens) | `light` / `dark`, `copyWith`, `lerp`, `.of(context)`. | Hardcode/lệch màu nền Canvas, Bubble, Call Stage/Dock/Sidebar/ReturnBar. |
| `app_component_themes.dart` | `buildAppComponentThemes(...)` | Đủ 18 sub-themes đồng bộ Light/Dark. | 10 chỗ override `OutlineInputBorder()`, card/dialog/sheet/snackbar không đồng nhất. |
| `app_notice_banner.dart` | `AppNoticeBanner`, `AppNoticeTone` | 7 tone (`info`, `warning`, `error`, `success`, `e2ee`, `storageCritical`, `callStage`); 2 layout (`inlineCard` bo `12dp`, `topStrip` full-width); tùy chọn `leadingIcon`, `isLoading`, `actions`, `onDismiss`, `liveRegion`. | 7 kiểu banner rời rạc: 3 notice box trong `auth/`, 4 `MaterialBanner`, các `ColoredBox` strip trong `call_banners`, `group_call_stage_views`, `MasterDegradedBanner`, error cards trong `settings_page` & text đỏ trần. |
| `app_empty_state.dart` | `AppEmptyState`, `AppErrorState` | Icon tròn tonal (`56dp` compact / `72dp` full), `title`, `description`, `primaryAction`, `secondaryAction`, tùy chọn `customLeading` (ví dụ `AppAvatar` cho Chat Welcome Card) & `onDarkStage`. | 9+ empty/error state rời rạc (ConversationList, MasterPane, EmptyWorkspaceDetail, MessageBubbleList, Contacts, FTS5, Devices, GroupDetails, GroupCall Waiting/Error). |
| `app_search_field.dart` | `AppSearchField` | Hình pill chuẩn (`AppRadii.pill`), `prefixIcon`, tự hiện nút xóa `Icons.close` qua `ValueListenableBuilder`, tùy chọn nút submit `Icons.arrow_forward`, tùy chọn badge phím tắt OS (`⌘K` macOS / `Ctrl+K` Win-Linux). | 5 ô tìm kiếm tự lặp style (`conversation_list_page`, `conversation_master_pane`, `fts_search_page`, `contacts_page`, `invite_third_party_sheet`). |
| `app_section_header.dart` | `AppSectionHeader` | Tùy chọn `icon` (`18dp` màu `primary`), `title` (`titleSmall`/`titleMedium`), `subtitle`, `trailing` (action/badge). | Tiêu đề mục không đồng nhất ở `ContactsPage`, `SettingsPage`, `GroupDetailsPage`, `GroupInspectorPanel`, `StorageSecurityPage`. |
| `app_call_action_button.dart` | `AppCallActionButton`, `AppCallActionRole`, `AppCallControlDock` | Nút tròn `48dp` Mobile / `44dp` Desktop + nhãn L10n bên dưới + 5 vai trò (`standard`, `active`, `accent`, `positive`, `danger`) + `disabled` + `Semantics(button, toggled, label)`. | Thay toàn bộ `_ControlChipButton` pill dài ở `call_controls_bar.dart` và `_GroupControlButton` `OutlinedButton` sáng ở `group_call_controls_bar.dart`. |

### 10.7. Quy Chuẩn Thích Ứng 5 Hệ Điều Hành & Công Thái Học (Wave 5 Refinements)

1. **Nhãn Phím Tắt Bản Địa Theo OS**:
   - Helper `AppBreakpoints.shortcutLabel(context, 'K')` trả **`⌘K`** trên `TargetPlatform.macOS` và **`Ctrl+K`** trên `windows`/`linux`, ẩn trên Mobile cảm ứng trong `AppSearchField`.
   - Riêng nút CTA tại `EmptyWorkspaceDetail` giữ nguyên nhãn `'Tìm kiếm (Ctrl+K)'` theo hợp đồng widget test hiện hữu.
2. **Công Thái Học Vùng Chạm Mobile (`< 720px`) vs Mật Độ Desktop (`>= 720px`)**:
   - **Contacts (`ContactsPage`)**: Sửa vi phạm vùng chạm `34×34dp` trên Mobile. Ở `< 720px`, mỗi hàng kết quả người dùng chỉ giữ **3 nút chính** (`Gọi thoại`, `Gọi video`, `Nhắn tin`) kích thước `>= 44–48dp` + **1 nút menu `⋮`** (`Icons.more_vert`) chứa `Chặn người dùng` và `Báo cáo vi phạm` (chống bấm nhầm hành động nhạy cảm). Ở Desktop `>= 720px`, giữ hàng nút gọn `>= 32×32dp` kèm `Tooltip`.
   - **Active Call Bar (`ActiveCallReturnBar`)**: Nâng `BoxConstraints` của nút Mic / Nhận / Kết thúc lên `minWidth: 44, minHeight: 44` trên Mobile (`36×36` trên Desktop) với `MaterialTapTargetSize.padded`.
   - **Call Dock (`AppCallControlDock`)**: Đặt trong `SafeArea(top: false)` sát cạnh dưới trong tầm ngón cái Mobile; trên `Compact (< 720px)` dùng outer padding `12dp`, dock padding `12h × 10v`, `spacing: 8`, `runSpacing: 10`, `maxWidth: 60` (`48dp` nút tròn — 5 nút gọi 1-1 vừa khít đúng 1 hàng trên màn `390px`); trên `>= 720px` dùng `padding: 16`, `spacing: 12`, `maxWidth: 72`.
3. **Cảm Giác Bản Địa Apple Cupertino vs Material 3**:
   - **iOS / macOS**: `AppBar` căn giữa tiêu đề ở màn hình phụ Mobile (`centerTitle: true`), nút quay lại `Icons.arrow_back_ios_new`, `Switch.adaptive`, `CircularProgressIndicator.adaptive`, `AlertDialog.adaptive` (nút phá hủy màu đỏ `isDestructiveAction`), `BouncingScrollPhysics`.
   - **Android / Windows / Linux**: `AppBar` căn trái chuẩn Material 3, `Icons.arrow_back`, Material 3 `Switch` / `AlertDialog` / `NavigationBar`, `ClampingScrollPhysics`, và `AdaptiveScrollbar(thumbVisibility: true)` trên Desktop.
4. **Chuyển Động & Skeleton Chống Giật CLS**:
   - Toàn bộ chuyển màu nút Gửi, đổi trạng thái `AppCallActionButton`, đóng mở Inspector đi qua `AppDurations.resolve(context, ...)` (`Duration.zero` khi `MediaQuery.disableAnimationsOf(context)` bật).
   - Mọi khung Skeleton (`ConversationSkeletonList`, `DeviceManagementPage`, `GroupInspectorPanel`) dùng khối tonal tĩnh chiều cao cố định (`0` animation lặp vô hạn) để đạt `0` CLS và giữ ngân sách pin/RAM `NFR-04`.

### 10.8. Bảng Kiểm Độ Tương Phản Wave 5 (WCAG 2.2 AA — Đã Tính Theo Công Thức Luminance)

| Cặp Màu Wave 5 Kiểm Chứng | Chế độ | Foreground | Background | Tỷ lệ Thực tế | Ngưỡng WCAG 2.2 AA | Kết luận |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| Văn bản chính trên Workspace Pane (`surface`) | Light / Dark | `#141923` / `#E6ECF5` | `#F8FAFC` / `#151A23` | **`16.82 : 1` / `14.69 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản phụ (`onSurfaceVariant`) trên `surface` | Light / Dark | `#4B5565` / `#A6B1C2` | `#F8FAFC` / `#151A23` | **`7.20 : 1` / `8.05 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản phụ trên NavRail / BottomBar (`surfaceContainerLow`) | Light / Dark | `#4B5565` / `#A6B1C2` | `#EEF2F7` / `#10141C` | **`6.70 : 1` / `8.51 : 1`** | `>= 4.5 : 1` | Đạt |
| Màu `primary` trên Chat Canvas (`chatCanvasSurface`) | Light / Dark | `#0B57D0` / `#A8C7FA` | `#EDF2F8` / `#0D1117` | **`5.67 : 1` / `11.01 : 1`** | `>= 4.5 : 1` | Đạt |
| Chữ chính bong bóng Outgoing (`onOutgoingBubble`) | Light / Dark | `#0B2545` / `#EAF2FF` | `#D4E7FF` / `#1A457A` | **`12.22 : 1` / `8.57 : 1`** | `>= 4.5 : 1` | Đạt |
| Metadata giờ/tích gửi trên bong bóng Outgoing | Light / Dark | `#334E6F` / `#C2D6F2` | `#D4E7FF` / `#1A457A` | **`6.78 : 1` / `6.52 : 1`** | `>= 4.5 : 1` | Đạt |
| Link `primary` & Lỗi `error` trên bong bóng Outgoing | Light / Dark | `#0B57D0` / `#A8C7FA`<br>`#BA1A1A` / `#FFB4AB` | `#D4E7FF` / `#1A457A` | **`5.07 : 1` / `5.61 : 1`**<br>**`5.13 : 1` / `5.68 : 1`** | `>= 4.5 : 1` | Đạt |
| Chữ chính bong bóng Incoming (`onIncomingBubble`) | Light / Dark | `#141923` / `#E6ECF5` | `#FFFFFF` / `#1E2532` | **`17.60 : 1` / `12.94 : 1`** | `>= 4.5 : 1` | Đạt |
| Metadata giờ trên bong bóng Incoming | Light / Dark | `#4B5565` / `#A6B1C2` | `#FFFFFF` / `#1E2532` | **`7.54 : 1` / `7.09 : 1`** | `>= 4.5 : 1` | Đạt |
| Mục chọn Master List (`onSecondaryContainer`) | Light / Dark | `#132645` / `#D8E6FF` | `#DBE7FB` / `#223552` | **`12.10 : 1` / `9.82 : 1`** | `>= 4.5 : 1` | Đạt |
| Chữ/Icon trên `callStageSurface` & `callDockSurface` | Cả hai | `#FFFFFF` | `#0F1419` / `#18202A` | **`18.51 : 1` / `16.42 : 1`** | `>= 4.5 : 1` | Đạt |
| Icon trên nút tròn mặc định (`callControlSurface`) | Cả hai | `#FFFFFF` | `#263140` | **`13.16 : 1`** | `>= 4.5 : 1` | Đạt |
| Icon trên nút tròn kích hoạt (`callControlActiveSurface`) | Cả hai | `#0F1419` | `#F1F5F9` | **`16.90 : 1`** | `>= 4.5 : 1` | Đạt |
| Icon trên nút tròn Kết thúc (`callDangerSurface`) | Cả hai | `#FFFFFF` | `#DC2626` | **`4.83 : 1`** | `>= 4.5 : 1` | Đạt |
| Nút Kết thúc (`callDangerSurface`) so với nền Dock | Cả hai | `#DC2626` | `#18202A` | **`3.40 : 1`** | `>= 3.0 : 1` *(UI Component)* | Đạt |
| Văn bản trên `GroupCallParticipantSidebar` tối | Cả hai | `#E6ECF5` / `#A6B1C2` | `#151B23` | **`14.58 : 1` / `7.99 : 1`** | `>= 4.5 : 1` | Đạt |
| Văn bản/Icon trên `ActiveCallReturnBar` | Light / Dark | `#FFFFFF` / `#DCFCE7` | `#166534` / `#14532D` | **`7.13 : 1` / `8.30 : 1`** | `>= 4.5 : 1` | Đạt |
| Chấm Live (`8dp`) trên `ActiveCallReturnBar` | Light / Dark | `#4ADE80` | `#166534` / `#14532D` | **`4.66 : 1` / `5.23 : 1`** | `>= 4.5 : 1` | Đạt |
