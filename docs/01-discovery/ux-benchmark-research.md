# Nghiên Cứu Đối Chuẩn UX 5 Hệ Điều Hành & Kiểm Toán Hiện Trạng Wave 5 (`ux-benchmark-research.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Đa nền tảng (Android, iOS, Windows, macOS, Linux)
- **Hội đồng**: Wave 5 UX Design Council (`agile-researcher` / `researcher-ux`)
- **Ngày lập**: `2026-11-25`
- **Tài liệu & Mã nguồn Đối chiếu**:
  - [ui-ux-design-system.md](../03-system-design/ui-ux-design-system.md), [screen-specs.md](../03-system-design/screen-specs.md)
  - Hiện trạng Flutter (`client/lib/`): `shared/ui/**`, `pages/{auth,chat,call,contacts,settings,storage,e2ee}/**`, `widgets/{chat,call,settings,storage,e2ee}/**`
- **Ràng buộc Bất biến**: **0 package UI ngoài `client/pubspec.yaml`** (chỉ dùng Material 3 + Cupertino + Services có sẵn của Flutter SDK), **0 `BackdropFilter` nặng** trên lưới video (`NFR-04`: RAM Idle `<= 120 MB` Desktop / `<= 90 MB` Mobile, Group Call `<= 320 MB` / `<= 220 MB`, 60fps), chuẩn **WCAG 2.2 AA** (`>= 4.5:1` chữ, `>= 3.0:1` UI component), trần `<= 400` dòng/tệp.

---

## 1. Đối Chuẩn Sản Phẩm Đầu Ngành Trên 5 Hệ Điều Hành

Khảo sát 5 nhóm sản phẩm chuẩn công nghiệp đang vận hành ổn định trên Android, iOS, Windows, macOS và Linux để chắt lọc các mẫu thiết kế có tác động thị giác & công thái học cao nhất mà không làm phình bộ nhớ:

| Sản phẩm Tham chiếu | Hệ OS Mạnh nhất | Tinh hoa UX Cần Áp Dụng Ngay (Wave 5) | Cạm bẫy / Thứ KHÔNG Sao Chép |
| :--- | :--- | :--- | :--- |
| **Telegram** (Desktop & Mobile) | 5 OS (Win/Mac/Linux/iOS/Android) | Phân tầng 3 cột sắc nét bằng sắc độ phẳng (không đổ bóng nặng); nền phòng chat phủ sắc nhẹ tách bạch khỏi bong bóng; nút Gửi chỉ nổi màu chính khi có chữ; welcome card thân thiện khi phòng trống; menu chuột phải & phím tắt gọn. | Hình nền wallpaper ảnh động tốn RAM/GPU; sticker/emoji pack nặng làm tăng dung lượng cài đặt. |
| **WhatsApp** (Mobile & Desktop) | iOS, Android, Win, macOS | Tương phản rõ ràng giữa nền phòng chat tinted, bong bóng đối phương sáng sạch và bong bóng của mình có sắc thái thương hiệu; thẻ đính kèm media/file có phân cấp tên + dung lượng rõ ràng; trải nghiệm gọi 1-1 và gọi nhóm thống nhất trên cùng một sân khấu tối. | Tách biệt hoàn toàn hai codebase UI khác nhau giữa Windows UWP và macOS Catalyst. |
| **Signal** (Mobile & Desktop) | 5 OS (trọng tâm E2EE) | Ngôn ngữ bảo mật E2EE & Safety Number điềm tĩnh (xanh ngọc/emerald), không gây hoảng loạn như lỗi đỏ; banner cảnh báo đồng nhất chiều cao & hành động; độ tương phản chữ cao ở cả Light/Dark mode. | Ẩn quá sâu cài đặt chẩn đoán mạng khiến người dùng kỹ thuật khó kiểm tra QUIC/Region. |
| **FaceTime & Google Meet** | iOS/macOS & Web/5 OS | **Sân khấu cuộc gọi tối thống nhất (`#0F1419`)** cho cả 1-1 lẫn nhóm; thanh trạng thái gọn trên đỉnh (thu nhỏ + tiêu đề + đồng hồ `tabularFigures` + pill bảo mật); local PiP góc gọn bo tròn; **floating dock nút tròn icon + nhãn ngắn bên dưới** (Mic, Cam, Lật cam, Loa/Chia sẻ, Kết thúc đỏ) vừa 1 hàng dễ quét. | Hiệu ứng `BackdropFilter` kính mờ đa lớp trên 9–16 luồng video (gây tụt FPS & tăng RAM GPU trên Android/Linux). |
| **Slack & Linear** (Desktop) | Windows, macOS, Linux | **Thang phân tầng bề mặt 5 bậc** (`NavRail` → `MasterList` → `Canvas` → `SurfaceCard` → `Overlay/Modal`) với đường kẻ mảnh `1dp`; phím tắt hiển thị đúng hệ điều hành (`⌘K` trên macOS, `Ctrl+K` trên Win/Linux); Empty/Error state có cấu trúc nhất quán (icon tròn + tiêu đề + hướng dẫn + CTA). | Thanh sidebar đa tầng quá nhiều tab/workspace không phù hợp phạm vi chat & họp gọn nhẹ. |

---

## 2. Kiểm Toán Thực Trạng Mã Nguồn Flutter — 4 Nhóm Đứt Gãy UX Cốt Lõi

### 2.1. Gap 1 — Bảng Màu `ColorScheme.fromSeed` Nhạt Nhòa & Thiếu Phân Tầng Bề Mặt
- **Hiện trạng mã nguồn**:
  - `client/lib/shared/ui/app_theme.dart` (dòng 9–20) tạo `ColorScheme.fromSeed(seedColor: Color(0xFF1A73E8))` hoàn toàn mặc định mà không tinh chỉnh thang bề mặt (`surfaceContainerLowest`..`Highest`). Kết quả: `AdaptiveWorkspaceNavRail` (`surfaceContainerLow`), `ConversationMasterPane` (`surface`), `MessageBubbleList` (`surfaceContainerLowest`) và `GroupInspectorPanel` (`surfaceContainerLow`) trông gần như cùng một mảng trắng xám nhạt nhòa trong Light Mode và xám bẹt trong Dark Mode.
  - `MessageBubbleCard` (`message_bubble_card.dart:97–106`) dùng `primaryContainer` (xanh nhạt bợt) cho tin của mình và `surfaceContainerHigh` (xám đục) cho tin đối phương trên nền trắng `surfaceContainerLowest` — thiếu chiều sâu đọc và cảm giác sơ sài.
  - `AppTheme._buildTheme` chỉ cấu hình 5 component theme (`appBarTheme`, `navigationBarTheme`, `cardTheme`, `inputDecorationTheme`, `scrollbarTheme`), bỏ trống `navigationRailTheme`, `filledButtonTheme`, `outlinedButtonTheme`, `dialogTheme`, `bottomSheetTheme`, `snackBarTheme`, `dividerTheme`, `chipTheme`, `popupMenuTheme`, `listTileTheme` khiến các trang tự style tay không đồng bộ.
- **Định hướng đối chuẩn Wave 5**:
  - Khóa **Thang Bề Mặt Có Chủ Đích (Curated Surface Ladder — Light & Dark)** giữ nguyên seed thương hiệu `#1A73E8` (không phá vỡ contrast `primary` `#0B57D0` Light / `#A8C7FA` Dark):
    - **Bậc 1 (Nav Rail / Bottom Bar)**: Light `#EEF2F7` / Dark `#10141C`.
    - **Bậc 2 (Master List / Inspector)**: Light `#F8FAFC` / Dark `#151A23`.
    - **Bậc 3 (Chat Canvas Tinted — mới trong `AppSemanticColors`)**: Light `#EDF2F8` (xám-xanh rất dịu mắt) / Dark `#0D1117`.
    - **Bậc 4 (Bong bóng & Card nổi trên Canvas)**: Incoming bubble Light `#FFFFFF` (viền hairline `#DCE3EE`) / Dark `#1E2532`; Outgoing bubble Light `#D6E7FF` (hoặc accent đậm đạt `>= 4.5:1` với chữ tối `#0A2540`) / Dark `#1B437A` (chữ `#EAF2FF`).
    - **Bậc 5 (Composer / Modal / Hover Toolbar)**: Nền sạch tách rõ bằng đường viền `1dp` sắc nét (`outlineVariant`) và `elevation: 0..3`, tuyệt đối không dùng blur nặng.

### 2.2. Gap 2 — Trải Nghiệm Phòng Chat & Smart Composer Còn Thô
- **Hiện trạng mã nguồn**:
  - **Phòng chat trống sơ sài** (`message_bubble_list.dart:169–179`): Chỉ render đúng 1 dòng chữ trơn `Text('Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.')` giữa nền trắng trống trải — thiếu welcome card với avatar, tên phòng, trạng thái E2EE/nhóm và gợi ý bắt đầu trò chuyện.
  - **Nút Gửi luôn sáng rực khi ô nhập rỗng** (`message_composer_bar.dart:118–127`): `IconButton.filled` giữ cố định `backgroundColor: colors.primary` kể cả khi chưa gõ ký tự nào, không có phản hồi trạng thái (trái ngược hoàn toàn với Telegram/WhatsApp/Signal). Ngoài ra placeholder Desktop (`'Nhập tin nhắn... (Enter gửi, Shift+Enter xuống dòng)'`) dài và dễ bị cắt trên khung `Medium`.
  - **Thẻ Media đính kèm đơn điệu** (`message_bubble_card.dart:238–298`): Dùng 1 khối mờ `textColor.withValues(alpha: 0.08)` với icon `20dp` phẳng, chưa phân biệt trực quan giữa ảnh (khung preview/icon nổi bật, tỉ lệ gọn) và tài liệu (huy hiệu loại tệp + tên tệp + dung lượng `tabularFigures` + chỉ dẫn mở).
  - **Nhịp đọc tin nhắn nhóm**: Avatar nhóm hiện neo ở tin đầu cụm (`isFirstInGroup`, `message_bubble_list.dart:313`) trong khi đuôi bong bóng (`tail: 4dp`) lại nằm ở tin cuối cụm (`isLastInGroup`, `message_bubble_card.dart:73`), tạo sự lệch nhịp thị giác giữa avatar và đuôi bong bóng. Khoảng cách giữa các cụm tin nhắn (`8dp`) nên nới nhẹ (`10–12dp`) so với khoảng cách nội cụm (`2–3dp`) để mắt quét mạch hội thoại mượt hơn.

### 2.3. Gap 3 — Đứt Gãy Nghiêm Trọng Giữa Gọi 1-1 (`CallPage`) Và Gọi Nhóm SFU (`GroupCallPage`)
Đây là **lỗi nhất quán thị giác nghiêm trọng nhất** trong toàn bộ ứng dụng — hiện hai màn gọi trông như thuộc về hai phần mềm khác nhau:

| Khía cạnh UI | Hiện trạng `CallPage` (1-1 P2P) | Hiện trạng `GroupCallPage` (SFU 3–16) | Chuẩn Hợp Nhất Wave 5 (FaceTime / Meet / WhatsApp) |
| :--- | :--- | :--- | :--- |
| **Nền sân khấu (`Scaffold`)** | Tối (`semantic.callStageSurface`, `call_page.dart:248`). | **Nền Scaffold sáng mặc định** (`group_call_page.dart:191`) — lóe sáng chói xung quanh lưới video tối! | **100% sân khấu tối thống nhất** (`callStageSurface: #0F1419` / `#0B0E14`) cho cả 1-1, SFU Grid, Screen Share, Loading, Empty, Error. |
| **Thanh tiêu đề (Top Bar)** | `CallStageAppBar` trong suốt trên nền tối, tiêu đề + phụ đề + đồng hồ gọn (`call_controls_bar.dart:61`). | `GroupCallAppBar` sáng mặc định, nhồi `Text` + `SframeStageChip` + `TransportRegionChip` + `Chip(N/16)` + đồng hồ trên cùng 1 hàng chật chội (`group_call_stage_views.dart:50–98`). | **Cùng 1 ngôn ngữ Top Stage Bar tối trong suốt**: Nút thu nhỏ (`keyboard_arrow_down`), tiêu đề 1 dòng + phụ đề trạng thái/đồng hồ `tabularFigures`, cụm pill tối gọn (`🔒 SFrame`, `N/16`), nút Mời / Sidebar. |
| **Thanh điều khiển (Controls Dock)** | `_CallControlsDock` chứa 5 nút **text-pill dài (`FilledButton.icon`)** trong `Wrap` → trên Mobile vỡ thành 2–3 hàng dày cộp (`call_controls_bar.dart:251–299`). | `GroupCallControlsBar` đặt thẳng trên nền sáng dùng **`OutlinedButton.icon` & `FilledButton.tonalIcon` thô** (`group_call_controls_bar.dart:143–153`), hoàn toàn không có dock nổi! | **Chung 1 Floating Dock tối (`callDockSurface`)** chứa **các nút tròn icon đồng nhất (`52dp` Mobile / `44dp` Desktop) + nhãn ngắn `labelSmall` bên dưới (`AppCallActionButton`)**: Mic, Cam, Lật cam, Loa/Chia sẻ, Mời thêm, Kết thúc đỏ (`#E53935`). |
| **Trạng thái Waiting / Error / Sidebar** | `CallEndedSummaryCard` tối gọn gàng (`call_video_surface.dart:258`). | `GroupCallEmptyWaitingView` & `GroupCallCapacityOrErrorView` dùng `Card` sáng; `GroupCallParticipantSidebar` dùng `surfaceContainerLow` sáng tương phản gắt với lưới tối (`group_call_stage_views.dart:193–375`). | Mọi trạng thái Waiting/Error/Sidebar trong `GroupCallPage` dùng bề mặt tối đồng bộ (`callTileSurface` `#1B222C` / sidebar `#151B23`, chữ `onCallScrim`). |
| **Avatar trên Ô Video & PiP** | `CallVideoSurface` dùng `AppAvatar` có chữ cái đầu + màu định danh, PiP `112×156` bo `16dp`. | `SfuParticipantTile` dùng `CircleAvatar(Icon(Icons.person))` vô hồn (`sfu_participant_tile.dart:149–157`) và viền `outlineVariant` sáng. | Dùng thống nhất `AppAvatar` trên cả 1-1 lẫn `SfuParticipantTile`; viền mặc định tối tinh tế (`onCallScrim` 12% alpha), Active Speaker viền `3dp` xanh `#22C55E`/`#4ADE80`. |
| **Thanh gọi nổi toàn cục (`ActiveCallReturnBar`)** | Dải xanh lá cứng cạnh sắc, nút hành động `36×36dp` (`active_call_return_bar.dart:337`) — nhỏ hơn chuẩn `48dp` trên Mobile. | Dùng chung `ActiveCallReturnBar` nhưng chưa khớp cảm giác bo tròn/pill của sân khấu gọi. | Giữ màu xanh lá định danh dễ nhận diện kèm chấm live gọn, tăng hit target Mobile lên `>= 44–48dp` (padding vùng chạm) và đồng bộ hình khối nút tròn mic/kết thúc với dock gọi. |

### 2.4. Gap 4 — Ngôn Ngữ Hệ Thống Rời Rạc Trên Các Màn Hình Phụ Trợ
Kiểm toán mã nguồn cho thấy sự phân mảnh rõ rệt ở 4 nhóm thành phần lặp lại khắp Auth, Contacts, Search, Inspector, Settings, Devices, Storage/LAN QR và E2EE:

1. **7 kiểu Banner/Thông báo xung đột nhau**:
   - 3 bản sao private gần giống hệt nhau trong Auth: `_TonalNoticeBox` (`login_page.dart:185`), `_RegisterNoticeBox` (`register_page.dart:248`), `_buildNotice` (`password_pages.dart:267`).
   - `MaterialBanner` nặng nề có viền dưới cứng trong `chat_room_page.dart:320`, `call_page.dart:270`, `call_banners.dart:16`, `group_call_stage_views.dart:185`.
   - `ColoredBox` không bo góc trong `call_banners.dart:40`, `group_call_stage_views.dart:122,154`, `e2ee_key_change_banner.dart:41`, `low_storage_banner.dart:49`.
   - `Card(color: colors.errorContainer)` trong `settings_page.dart:133,154` và `Text` đỏ trần không khung trong `call_page.dart:283`, `chat_room_page.dart:335`, `fts_search_page.dart:180`, `contacts_page.dart:223`.
   - → **Giải pháp**: Hợp nhất thành 1 primitive `AppNoticeBanner` hỗ trợ 5 tone ngữ nghĩa (`info`, `warning`, `error`, `success`, `e2ee`) + 2 biến thể bề mặt (`inlineCard` bo `12dp` cho trang/form, `topStrip` gọn cho đỉnh phòng chat/sân khấu gọi).
2. **4 ô Tìm kiếm tự lặp style & thiếu nhất quán**:
   - `conversation_list_page.dart:253`, `conversation_master_pane.dart:187`, `fts_search_page.dart:131` đều lặp lại thủ công 25 dòng `OutlineInputBorder(borderRadius: AppRadii.pill)`, trong khi `contacts_page.dart:275` dùng ô chữ nhật khác hẳn và **thiếu nút xóa nhanh `Icons.close`**.
   - `conversation_master_pane.dart:175` & `adaptive_shell_panes.dart:73` **hardcode `'Ctrl+K'`** kể cả khi chạy trên **macOS** (phải là `⌘K`).
   - → **Giải pháp**: Tạo primitive `AppSearchField` dùng chung toàn app (bo pill/rounded nhất quán, icon tìm kiếm, nút xóa tự động, badge phím tắt thích ứng OS `⌘K` / `Ctrl+K`).
3. **Empty State, Error State & Section Header mỗi nơi một kiểu**:
   - `conversation_list_page.dart:324`, `conversation_master_pane.dart:270`, `message_bubble_list.dart:175`, `contacts_page.dart:379`, `group_inspector_sections.dart:302`, `safety_number_dialog.dart:181` chỉ hiện dòng `Text` trơn; trong khi `EmptyWorkspaceDetail`, `fts_search_page.dart:193` và `device_management_page.dart:136` có icon nhưng kích cỡ/màu/padding lệch nhau.
   - `SettingsPage` dùng `SettingsSectionCard`, còn `ContactsPage` đặt `Text(titleMedium)` trần trên `Card`, `StorageSecurityPage` xếp `Card` rời rạc không có header nhóm, `SafetyNumberViewPage` (`safety_number_dialog.dart:311`) vẫn hardcode `border: const OutlineInputBorder()` ghi đè theme chung.
   - → **Giải pháp**: Chuẩn hóa `AppEmptyState`, `AppErrorState` và `AppSectionHeader` cho toàn bộ màn hình.
4. **Vi phạm vùng chạm Mobile (`< 48dp`)**:
   - `ContactsPage._asyncAction` (`contacts_page.dart:215`) ép `minWidth: 34, minHeight: 34` trên cả Mobile (`5` nút hành động dính sát nhau trên 1 dòng `ListTile` gây bấm nhầm Gọi/Chặn/Báo cáo!). Trên Mobile nên gom Chặn/Báo cáo vào nút `more_vert` (`PopupMenuButton` / bottom sheet) để giữ lại 3 nút chính (Gọi thoại, Video, Nhắn tin) đủ thoáng `>= 44–48dp`.

---

## 3. Ma Trận Cảm Giác Bản Địa 5 Hệ Điều Hành (5-OS Native Feel — 0 Package Ngoài)

| Trục Trải nghiệm | iOS (`< 720px`) | macOS (`>= 720px`) | Android (`< 720px`) | Windows (`>= 720px`) | Ubuntu / Linux (`>= 720px`) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Điều hướng & Tiêu đề** | Bottom `NavigationBar` gọn + hairline top divider; nút Back chevron `arrow_back_ios_new`; tiêu đề căn giữa ở màn phụ. | 3-Pane `NavRail` (`72dp`) + `Master` (`320dp`) + `Detail` + `Inspector` (`300dp`); nút Back ẩn ở Detail. | Bottom `NavigationBar` M3 pill indicator; nút Back `arrow_back`; tiêu đề căn trái chuẩn M3. | 3-Pane Workspace; hỗ trợ Per-Monitor DPI v2 (`100%–200%`), nhãn DPI `%` dạng `tabularFigures`. | 3-Pane Workspace; tôn trọng Wayland Portal async không treo UI, cảnh báo Keyring qua `AppNoticeBanner`. |
| **Controls & Dialogs** | `Switch.adaptive`, `CircularProgressIndicator.adaptive`, `AlertDialog.adaptive` (nút đỏ `isDestructiveAction`), `showModalBottomSheet` có drag handle. | `AlertDialog.adaptive` kiểu macOS, `Switch.adaptive`, menu chuột phải tại con trỏ (`showMenu`), preflight quyền TCC rõ 2 bước. | Material 3 `Switch`, `AlertDialog`, `ModalBottomSheet`, `SnackBar` nổi (`floating`), `PermissionHealthWizardCard`. | Material 3 chuẩn Desktop, hover surface rõ (`6–8%`), `FocusRing` `2dp` khi bấm `Tab`. | Material 3 chuẩn Desktop, tương phản sắc nét cho font `Noto Sans`/`Ubuntu`, `FocusRing` `2dp`. |
| **Cuộn & Thanh cuộn** | `BouncingScrollPhysics`, ẩn scrollbar tĩnh. | `BouncingScrollPhysics` mượt với trackpad, `AdaptiveScrollbar` gọn. | `ClampingScrollPhysics` / stretching overscroll chuẩn Android. | `ClampingScrollPhysics`, `AdaptiveScrollbar(thumbVisibility: true)` mảnh `8dp` có hover đậm. | `ClampingScrollPhysics`, `AdaptiveScrollbar(thumbVisibility: true)` mảnh `8dp`. |
| **Phím tắt & Thao tác** | Thao tác 1 tay, nhấn giữ (`onLongPress`) mở sheet `>= 48dp`/hàng. | Hiển thị nhãn **`⌘K`**, `Esc`, `M`/`V`/`S`, `Enter` gửi / `Shift+Enter` xuống dòng, hover toolbar trên tin nhắn. | Thao tác 1 tay vùng ngón cái dưới màn hình (Composer + Call Dock). | Hiển thị nhãn **`Ctrl+K`**, `Esc`, `M`/`V`/`S`, `Enter` / `Shift+Enter`, hover toolbar + right-click. | Hiển thị nhãn **`Ctrl+K`**, `Esc`, `M`/`V`/`S`, `Enter` / `Shift+Enter`, hover toolbar + right-click. |
| **Vùng chạm & Font Việt** | Touch target `>= 48×48dp`; `.SF Pro` + `line-height >= 1.35x`. | Click target `>= 32×32dp`; `.SF Pro` + `line-height >= 1.35x`. | Touch target `>= 48×48dp`; `Roboto` + `line-height >= 1.35x`. | Click target `>= 32×32dp`; `Segoe UI` + `line-height >= 1.35x`. | Click target `>= 32×32dp`; `Noto Sans`/`Ubuntu` + `line-height >= 1.35x`. |

---

## 4. Top 8 Nâng Cấp UX Tác Động Cao Nhất Cho Wave 5

Bảng xếp hạng ưu tiên theo **Tác động cảm nhận người dùng / Chi phí kỹ thuật** (mọi hạng mục đều giữ 0 package ngoài, 0 `BackdropFilter`, `<= 400` dòng/tệp):

| # | Ưu tiên | Hạng mục Nâng cấp UX | Đối chuẩn & Phạm vi Tệp Chính | Giá trị Thực tế & Guardrail Kiểm định |
| :---: | :---: | :--- | :--- | :--- |
| **1** | **P0** | **Hợp nhất Sân khấu Gọi 1-1 & Gọi Nhóm SFU trên nền tối + Floating Circular Dock** | FaceTime / Meet / WhatsApp → `call_page.dart`, `call_controls_bar.dart`, `group_call_page.dart`, `group_call_controls_bar.dart`, `group_call_stage_views.dart`, `sfu_participant_tile.dart` | Xóa bỏ hoàn toàn sự đứt gãy "2 app khác nhau": cả 1-1 & SFU dùng chung `callStageSurface` tối, Top Bar tối gọn, nút tròn `AppCallActionButton` (`52dp` Mobile / `44dp` Desktop) + nhãn ngắn bên dưới, `AppAvatar` đồng bộ trên ô SFU. |
| **2** | **P0** | **Curated 5-Level Surface Ladder & Full `ThemeData` Component Grammar (Light & Dark)** | Linear / Telegram / Slack → `app_theme.dart`, `app_semantic_colors.dart`, `app_spacing.dart` | Tạo độ sâu thị giác lập tức giữa NavRail, Master List, **Chat Canvas tinted (`chatCanvasSurface`)**, Bong bóng Incoming/Outgoing, và Card/Modal; hoàn thiện toàn bộ component themes (`Dialog`, `BottomSheet`, `SnackBar`, `Chip`, `Divider`, `Button`, `NavRail`) đạt WCAG 2.2 AA. |
| **3** | **P0** | **Phòng Chat Tinh Tế: Welcome Card, Smart Composer & Media Bubble Card** | Telegram / WhatsApp → `message_bubble_list.dart`, `message_bubble_card.dart`, `message_composer_bar.dart` | Nền canvas tinted + bong bóng tương phản sắc nét; **Smart Composer** đổi màu/trạng thái nút Gửi theo nội dung nhập (`ValueListenableBuilder`); Welcome Card thân thiện khi phòng trống; thẻ đính kèm ảnh/file phân cấp rõ + neo avatar đồng nhất với đuôi bong bóng nhóm. |
| **4** | **P0** | **Hợp nhất 5 Shared UI Primitives (`AppNoticeBanner`, `AppSearchField`, `AppEmptyState`, `AppSectionHeader`, `AppCallActionButton`)** | Signal / Linear → `shared/ui/` (hoặc `widgets/common/` theo FSD) | Loại bỏ 7 kiểu banner rời rạc, 4 ô tìm kiếm lặp code, và các empty/error state sơ sài trên toàn bộ Auth, Chat, Search, Contacts, Settings, Devices, Storage/LAN QR, E2EE. |
| **5** | **P1** | **Chuẩn hóa 5-OS Native Affordances & Hit Targets (`⌘K` vs `Ctrl+K`, Contacts Mobile Overflow)** | Apple HIG & M3 → `conversation_master_pane.dart`, `adaptive_shell_panes.dart`, `contacts_page.dart`, `active_call_return_bar.dart`, `safety_number_dialog.dart` | Tự động hiển thị `⌘K` trên macOS / `Ctrl+K` trên Win-Linux; sửa vùng chạm `34dp` trên `ContactsPage` (gom Chặn/Báo cáo vào menu `⋮` trên Mobile) & nâng chạm `ActiveCallReturnBar` đạt chuẩn `>= 44–48dp`; bỏ `OutlineInputBorder()` hardcode ở `SafetyNumberViewPage`. |
| **6** | **P1** | **Đồng bộ `ActiveCallReturnBar` & Trải nghiệm Re-entry Cuộc gọi** | FaceTime / WhatsApp → `active_call_return_bar.dart`, `chat_room_app_bar.dart` | Đồng bộ thẩm mỹ nút tròn + chấm live + bộ đếm `tabularFigures` giữa thanh gọi nổi toàn cục và sân khấu gọi; hiển thị rõ trạng thái đang trong cuộc gọi trên `ChatRoomAppBar`. |
| **7** | **P1** | **Tối ưu Mật độ & Phân cấp Thông tin trên Auth Suite, Contacts, Settings, Devices, Storage/E2EE** | Signal / Telegram Desktop → `login_page.dart`, `register_page.dart`, `password_pages.dart`, `contacts_page.dart`, `settings_page.dart`, `device_management_page.dart`, `storage_security_page.dart` | Thống nhất `AppSectionHeader` + tonal `Card`, dùng `AppNoticeBanner` thay 3 notice box trùng lặp trong Auth & error cards trong Settings, tăng khả năng quét nhanh nhóm cài đặt & trạng thái mã hóa/sao lưu. |
| **8** | **P2** | **Hoàn thiện Micro-interactions Tôn Trọng `disableAnimations` & Skeleton Chống Giật CLS** | Linear / Telegram → `message_bubble_list.dart`, `message_composer_bar.dart`, `group_inspector_panel.dart`, `device_management_page.dart` | Chuyển trạng thái nút Gửi (`100–180ms`), nút cuộn `"Mới nhất"` dạng pill nổi gọn, skeleton cố định chiều cao không giật khung, mọi chuyển động đều đi qua `AppDurations.resolve(context, ...)` (`Duration.zero` khi tắt hoạt ảnh). |

---

## 5. Tiêu Chí Kiểm Chứng Production & Điểm Cần Hội Đồng Chốt

Để chuyển hóa nghiên cứu này sang thiết kế chốt (`@ui-ux-lead`) và kiến trúc triển khai song song (`@tech-lead-ux`), hội đồng thống nhất các cổng kiểm định sau:

1. **Tương phản & Tiếp cận (WCAG 2.2 AA)**: Mọi cặp màu mới (đặc biệt `chatCanvasSurface` ↔ Incoming/Outgoing bubbles ở cả Light & Dark, và nút tròn trên `callDockSurface`) bắt buộc đạt `>= 4.5:1` cho văn bản và `>= 3.0:1` cho viền/icon tương tác; giữ `FontFeature.tabularFigures()` cho mọi số biến thiên.
2. **Hiệu năng & Tài nguyên (`NFR-04`)**: `0` `BackdropFilter`, `0` animation lặp vô hạn (pulse/shimmer chạy liên tục gây tốn CPU/pin), `0` package ngoài `client/pubspec.yaml`, chỉ dùng `ValueListenableBuilder` cục bộ cho Smart Composer (không `setState` toàn trang `ChatRoomPage` mỗi lần gõ phím).
3. **Kỷ luật Kiến trúc & Kiểm thử**: Mọi Shared UI Primitive đặt đúng tầng FSD (`shared/ui/` không import `entities/features/widgets/pages`), giữ toàn bộ text/semantics/key đang được bộ `160+` widget test hiện hữu kiểm tra (hoặc cập nhật có chủ đích theo kế hoạch của `@tech-lead-ux`), mọi tệp `.dart` và `.md` dùng kết thúc dòng LF (`CR = 0`) và `<= 400` dòng/tệp `.dart`.
4. **3 Điểm Chốt Nhanh Với `@ui-ux-lead` & `@tech-lead-ux`**:
   - **Điểm A (Bong bóng Outgoing trên Light Mode)**: Chọn sắc độ xanh nhạt sâu (`#D4E7FF` + chữ `#0B2545`, dễ đọc dài lâu như Telegram/WhatsApp) hay xanh đậm (`#0B57D0` + chữ `#FFFFFF`, nổi bật như Signal/iMessage)? Đề xuất ưu tiên **`#D4E7FF` / `#0B2545` (Light)** và **`#1A457A` / `#EAF2FF` (Dark)** vì hiển thị tên tệp, link, dấu tích gửi và cảnh báo lỗi mượt mà hơn, không chói mắt khi chat nhiều giờ.
   - **Điểm B (Bố cục Dock Gọi 1-1 vs SFU trên Mobile `< 720px`)**: `CallPage` 1-1 có 5 nút tròn (Mic, Cam, Lật cam, Loa, Kết thúc) vừa khít 1 hàng; `GroupCallPage` có 7 hành động (Mic, Cam, Lật cam, Loa, Chia sẻ, Mời thêm, Rời phòng). Do bộ test gọi trực tiếp `find.text(...)` trên từng nút, giữ đủ toàn bộ nút tròn (`48dp` Mobile / `44dp` Desktop) kèm nhãn L10n bên dưới trong `AppCallControlDock` (`Wrap` căn giữa gọn `spacing: 12`, `runSpacing: 8`, không ẩn vào `⋯`).
   - **Điểm C (Smart Composer & Avatar Cụm Tin Nhắn Nhóm)**: Dùng `ValueListenableBuilder<TextEditingValue>` đổi màu nút Gửi (tonal mờ khi rỗng → `colors.primary` khi có chữ) mà vẫn giữ `IconButton(Icons.send)` trong cây widget để bảo toàn test; đồng thời căn đáy avatar đối phương trong nhóm tại `isLastInGroup` khớp đuôi bong bóng `4dp` như Telegram/Signal.
