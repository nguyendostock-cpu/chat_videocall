# Kiến Trúc UI Flutter & Kế Hoạch Triển Khai Wave 5 (`ux-architecture-and-plan.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Đa nền tảng (5 OS: Android, iOS, Windows, macOS, Linux)
- **Hội đồng**: Wave 5 UX Design Council (`agile-tech-lead` / `tech-lead-ux`)
- **Ngày lập**: `2026-11-25`
- **Tài liệu Đồng thuận**:
  - [ux-benchmark-research.md](../01-discovery/ux-benchmark-research.md) (`@researcher-ux` — Đối chuẩn 5 OS & Top 8 nâng cấp)
  - [ui-ux-design-system.md](./ui-ux-design-system.md) §10 (`@ui-ux-lead` — Visual Design System v2, Surface Ladder, 18 Sub-themes, WCAG 2.2 AA)
  - [screen-specs.md](./screen-specs.md) §9 (`@ui-ux-lead` — Screen Redesign Blueprint & 5 trạng thái UI)
  - [coding-standards.md](./coding-standards.md) (§1.2 Trần `<= 400` dòng/tệp, `<= 60` dòng/hàm, §3.3 FSD 6 tầng) & [check-dependency-policy.ps1](../../scripts/check-dependency-policy.ps1)

---

## 1. Bất Biến Kiến Trúc & Ngân Sách Hiệu Năng Wave 5

Mọi tệp được tạo mới hoặc chỉnh sửa trong Wave 5 phải tuân thủ tuyệt đối 6 bất biến khóa cứng bởi CI:

1. **0 Package Mới trong `client/pubspec.yaml`**: Chỉ sử dụng `flutter/material.dart`, `flutter/cupertino.dart`, `flutter/services.dart` và các dependency đã khóa (`flutter_riverpod`, `go_router`, `connectivity_plus`, `flutter_local_notifications`, `flutter_rust_bridge`, `flutter_secure_storage`).
2. **0 `BackdropFilter` & 0 Animation Lặp Vô Hạn**: Toàn bộ phân tầng chiều sâu dùng Curated Tonal Surface + viền `1dp`–`3dp` (`AppElevation.flat/raised/overlay`), giữ nguyên ngân sách `NFR-04` (**RAM Idle `<= 90 MB` Mobile / `<= 120 MB` Desktop**; **Group Call `<= 220 MB` Mobile / `<= 320 MB` Desktop**). Mọi transition đi qua `AppDurations.resolve(context, ...)`.
3. **FSD 6 Tầng 1 Chiều Nghiêm Ngặt**: `app (6) -> pages (5) -> widgets (4) -> features (3) -> entities (2) -> shared (1)`. Mọi Shared UI Primitive nằm tại `client/lib/shared/ui/` (**Tầng 1**) chỉ được phép import `dart:*`, `package:flutter/*` và `package:chat_client/shared/ui/*` — **tuyệt đối không import** `entities/`, `features/`, `widgets/`, `pages/`, `app/` hay `src/rust/`.
4. **Trần Kích Thước & Anti-Junk-Drawer**: Mọi tệp `.dart` production `<= 400` dòng (mục tiêu `150–340` dòng), mỗi hàm `<= 60` dòng, không đặt tên tệp rác (`utils/helpers/util/helper.dart`), kết thúc dòng **LF (`CR = 0`)**.
5. **Tương Thích Ngược 100% Với Bộ `178` Tests**: Không phá vỡ bất kỳ hợp đồng text, icon, widget type hay `Semantics` nào đang được assert; chỉ bổ sung thêm unit/widget tests mới cho Wave 5.
6. **Tối Ưu Rebuild**: `MessageComposerBar` và `AppSearchField` dùng `ValueListenableBuilder<TextEditingValue>` cục bộ thay vì `setState` lên toàn trang; giữ nguyên `ref.select(...)` và `.autoDispose`.

---

## 2. Kết Quả Kiểm Toán Kỹ Thuật Hiện Trạng (`client/lib/`)

### 2.1. Lỗ Hổng `ThemeData` (`client/lib/shared/ui/app_theme.dart` — 157 dòng)
Hiện tại `AppTheme._buildTheme` chỉ cấu hình **5/18** sub-theme (`appBarTheme`, `navigationBarTheme`, `cardTheme`, `inputDecorationTheme`, `scrollbarTheme`) và dùng `ColorScheme.fromSeed(seedColor: Color(0xFF1A73E8))` nguyên bản không tinh chỉnh thang bề mặt. **13 sub-theme đang bỏ trống**:

| Nhóm | Sub-themes đang thiếu trong `app_theme.dart` | Hậu quả thực tế quan sát trong codebase |
| :--- | :--- | :--- |
| **Overlay & Feedback** | `dialogTheme`, `bottomSheetTheme`, `snackBarTheme`, `popupMenuTheme`, `tooltipTheme` | Bo góc, nền và `surfaceTintColor` lệch nhau giữa `AlertDialog`, `ModalBottomSheet`, `SnackBar` (banner dính đáy thay vì floating) và `PopupMenu`. |
| **Action Buttons** | `filledButtonTheme`, `outlinedButtonTheme`, `textButtonTheme`, `iconButtonTheme` | Nhiều trang phải lặp `styleFrom(shape: ...)` hoặc thiếu đồng nhất chiều cao/bo góc/hover. |
| **Navigation & Structure** | `navigationRailTheme`, `listTileTheme`, `dividerTheme`, `chipTheme` | `AdaptiveWorkspaceNavRail` phải set tay `backgroundColor`; `VerticalDivider`/`Divider` màu nhạt; `Chip` lệch độ dày trên `GroupCallAppBar`, `ContactsPage`, `DeviceManagementPage`. |

> **Giải pháp kiến trúc**: Tách cấu hình 18 sub-themes sang `client/lib/shared/ui/app_component_themes.dart` (`~200` dòng) được gọi từ `app_theme.dart` (`~160` dòng). Cả hai tệp đều gọn `<< 400` dòng và dễ bảo trì.

### 2.2. Danh Mục Hardcode, Phân Mảnh & Điểm Nóng Sát Trần 400 Dòng
Kiểm toán toàn bộ 20 tệp `pages/**` và 48 tệp `widgets/**` ghi nhận **0 `BackdropFilter`**, **0 `Color(0x...)` ngoài `shared/ui/`**, nhưng phát hiện 6 điểm đứt gãy kỹ thuật:

1. **Đứt gãy Call 1-1 vs Group Call SFU**: `CallPage` (`392`d) dùng nền tối `semantic.callStageSurface`, `CallStageAppBar` trong suốt và dock tối (`_CallControlsDock`), trong khi `GroupCallPage` (`381`d) dùng `Scaffold` sáng mặc định, `GroupCallAppBar` sáng, `GroupCallControlsBar` (`157`d) dùng `OutlinedButton.icon`/`FilledButton.tonalIcon` trực tiếp không có dock, và `GroupCallParticipantSidebar` / `GroupCallEmptyWaitingView` / `GroupCallCapacityOrErrorView` sáng; `SfuParticipantTile` dùng `Icon(Icons.person)` thay vì `AppAvatar`.
2. **7+ kiểu Banner rời rạc**:
   - 4 `MaterialBanner`: `call_page.dart:270`, `chat_room_page.dart:320`, `call_banners.dart:16`, `group_call_stage_views.dart:185`.
   - 5 `ColoredBox` strip: `call_banners.dart:40`, `group_call_stage_views.dart:122,154`, `e2ee_key_change_banner.dart:41`, `low_storage_banner.dart:49`.
   - 3 bản sao private trong Auth: `_TonalNoticeBox` (`login_page.dart:185`), `_RegisterNoticeBox` (`register_page.dart:248`), `_buildNotice` (`password_pages.dart:267`).
   - `Container` (`conversation_master_tiles.dart:241`), `Card(color: errorContainer)` (`settings_page.dart:133,154`), và `Text` đỏ trần (`call_page.dart:283`, `chat_room_page.dart:335`, `fts_search_page.dart:180`, `contacts_page.dart:223`).
3. **5 ô Search lặp style**: `conversation_list_page.dart:243`, `conversation_master_pane.dart:187`, `fts_search_page.dart:131` (lặp ~25 dòng `OutlineInputBorder(pill)`), `contacts_page.dart:275` (khung vuông thiếu nút xóa), `invite_third_party_sheet.dart:100`.
4. **10 tệp override `OutlineInputBorder()` thủ công** phá vỡ `inputDecorationTheme`: `safety_number_dialog.dart:311`, `invite_third_party_sheet.dart:108`, `chat_room_dialogs.dart:214`, `delete_account_dialog.dart:92`, `report_abuse_dialog.dart:101,126`, `transport_diagnostics_card.dart:101`, `backup_password_form.dart:128,140,165`, `encrypted_db_status_card.dart:183`, `lan_transfer_progress_card.dart:99`.
5. **Vi phạm vùng chạm Mobile (`< 48dp`) & phím tắt cứng**: `contacts_page.dart:215` ép `minWidth/minHeight: 34` cho 5 nút trên 1 hàng; `active_call_return_bar.dart:337` khóa `36×36dp`; `conversation_master_pane.dart:175` hardcode `'Ctrl+K'` trên macOS.
6. **Điểm nóng sát trần 400 dòng (kế hoạch giảm tải bằng Primitives)**:

| Tệp hiện tại (`client/lib/`) | Dòng hiện tại | Khoảng thở | Mục tiêu sau Wave 5 | Cách giữ gọn `<= 360` dòng |
| :--- | :---: | :---: | :---: | :--- |
| `pages/contacts/contacts_page.dart` | `399` | `1` | `~300–340` | Dùng `AppSearchField`, `AppSectionHeader`, `AppNoticeBanner`, `AppEmptyState`; nếu cần tách `ContactSearchCard` sang `widgets/contacts/contact_search_card.dart`. |
| `pages/call/call_page.dart` | `392` | `8` | `~350` | Thay `MaterialBanner` & error `Padding` bằng `AppNoticeBanner(tone: callStage)`. |
| `pages/chat/conversation_list_page.dart` | `389` | `11` | `~320` | Thay pill `TextField` bằng `AppSearchField`; thay empty/error blocks bằng `AppEmptyState`/`AppErrorState`. |
| `widgets/call/active_call_return_bar.dart` | `389` | `11` | `~355` | Tái dùng token `callReturnBarSurface`/`onCallReturnBar`, tối gọn helper nút tròn thích ứng Mobile/Desktop. |
| `widgets/chat/message_bubble_list.dart` | `384` | `16` | `~355` | Thay empty block bằng `AppEmptyState(customLeading: AppAvatar(...))`; giữ helper gọn. |
| `pages/call/group_call_page.dart` | `381` | `19` | `~350` | Bỏ boilerplate joining view (`AppEmptyState(onDarkStage: true)`), thống nhất nền `callStageSurface`. |
| `pages/chat/chat_room_page.dart` | `380` | `20` | `~345` | Thay `MaterialBanner` & error text bằng `AppNoticeBanner`. |
| `widgets/call/group_call_stage_views.dart` | `375` | `25` | `~310` | Thay 3 banner & 2 empty/error views bằng `AppNoticeBanner` + `AppEmptyState`/`AppErrorState(onDarkStage: true)`. |

---

## 3. Kiến Trúc Shared UI Primitives (`client/lib/shared/ui/` — FSD Tầng 1)

Tất cả primitive đặt tại `client/lib/shared/ui/`, **chỉ import `dart:*`, `package:flutter/*`, `package:chat_client/shared/ui/*`** (100% pure presentation, nhận chuỗi đã resolve từ caller để không phụ thuộc `entities/` hay `features/`).

### 3.1. Nâng Cấp Mô-đun Hiện Hữu
- **`app_semantic_colors.dart`** *(~340 dòng `<= 400`)*: Giữ nguyên tuyệt đối **27 trường** GĐ3–GĐ4 (bao gồm `activeSpeakerRing: #22C55E / #4ADE80`) và bổ sung đúng **15 trường Wave 5** khớp `ui-ux-design-system.md §10.2`:
  - Chat Canvas & Bubbles (6): `chatCanvasSurface`, `outgoingBubbleSurface`, `onOutgoingBubble`, `incomingBubbleSurface`, `onIncomingBubble`, `incomingBubbleBorder`.
  - Unified Call Stage & Return Bar (9): `callDockSurface`, `callControlSurface`, `callControlActiveSurface`, `onCallControlActive`, `callDangerSurface`, `onCallDanger`, `callSidebarSurface`, `callReturnBarSurface`, `onCallReturnBar`.
  - Cập nhật đầy đủ `light`, `dark`, `copyWith(...)`, `lerp(...)`.
- **`app_theme.dart`** *(~160 dòng)* + **`app_component_themes.dart`** *(TẠO MỚI, ~210 dòng)*:
  - Tạo Curated 5-Level Surface Ladder từ `ColorScheme.fromSeed(seedColor: _seedColor, brightness: ...).copyWith(...)` với đúng các mã hex ở `ui-ux-design-system.md §10.1` (`surface`, `surfaceContainerLow/Lowest/High/Highest`, `onSurface`, `onSurfaceVariant`, `secondaryContainer`/`onSecondaryContainer`, `outline`, `outlineVariant`).
  - `buildAppComponentThemes(colorScheme, semanticColors, textTheme)` áp dụng đồng bộ toàn bộ **18 sub-themes** (`ui-ux-design-system.md §10.5`).
- **`app_breakpoints.dart`** *(~80 dòng)*: Thêm `static String shortcutLabel(BuildContext context, String key)` trả `'⌘$key'` khi `Theme.of(context).platform == TargetPlatform.macOS` và `'Ctrl+$key'` trên Windows/Linux.

### 3.2. Danh Mục 5 Primitive Mới (FSD Tầng 1)

| Tệp (`client/lib/shared/ui/`) | Public API & Thuộc tính Cốt lõi | Hành vi Bắt buộc & Bảo toàn Test |
| :--- | :--- | :--- |
| **`app_notice_banner.dart`** *(~190 dòng)* | `enum AppNoticeTone { info, warning, error, success, e2ee, storageCritical, callStage }`<br>`enum AppNoticeVariant { inlineCard, topStrip }`<br>`class AppNoticeBanner`: `message`, `title?`, `tone`, `variant`, `icon?`, `isLoading`, `actions`, `onDismiss?`, `dismissTooltip?`, `liveRegion` | - Tự chọn nền/chữ từ `ColorScheme` & `AppSemanticColors` đạt WCAG 2.2 AA.<br>- `topStrip`: dải ngang sắc nét không viền cứng kiểu `MaterialBanner`; `inlineCard`: hộp bo `AppRadii.md` (`12dp`) cho form/card.<br>- Khi `liveRegion == true`, bọc `Semantics(liveRegion: true, container: true)`. |
| **`app_empty_state.dart`** *(~175 dòng)* | `class AppEmptyState`: `icon?`, `customLeading?`, `title`, `description?`, `primaryAction?`, `secondaryAction?`, `compact`, `onDarkStage`<br>`class AppErrorState`: `message`, `title?`, `retryLabel`, `onRetry`, `secondaryAction?`, `compact`, `onDarkStage` | - Vòng tròn tonal (`56dp` compact / `72dp` full) hoặc `customLeading` (dùng `AppAvatar` cho Chat Welcome Card).<br>- Khi `onDarkStage == true`: render trong khung `callTileSurface` + chữ `onCallScrim` cho `GroupCallPage`. |
| **`app_search_field.dart`** *(~140 dòng)* | `class AppSearchField`: `controller`, `hintText`, `focusNode?`, `onChanged?`, `onSubmitted?`, `onClear?`, `showSubmitButton`, `submitTooltip?`, `clearTooltip`, `shortcutHint?` | - Bo pill `AppRadii.pill`, nền `surfaceContainerHigh`, focus viền `primary 1.5dp`.<br>- Dùng `ValueListenableBuilder<TextEditingValue>` chỉ hiện `IconButton(Icons.close)` khi `text.isNotEmpty` (giữ nguyên `find.descendant(of: find.byType(TextField), matching: find.byIcon(Icons.close))`). |
| **`app_section_header.dart`** *(~75 dòng)* | `class AppSectionHeader`: `title`, `icon?`, `subtitle?`, `trailing?`, `padding` | - Chuẩn hóa tiêu đề section `titleMedium`/`titleSmall` + icon `primary` `18–20dp` + phụ đề `onSurfaceVariant` trên Contacts, Group Details/Inspector, Storage, Settings. |
| **`app_call_action_button.dart`** *(~185 dòng)* | `enum AppCallActionRole { standard, active, accent, positive, danger }`<br>`class AppCallActionButton`: `icon`, `label`, `role`, `onPressed?`, `toggled`, `isDesktop`, `tooltip?`<br>`class AppCallControlDock`: `child`, `padding` | - Nút tròn `48×48dp` (Mobile) / `44×44dp` (Desktop) + `Text(label)` **`maxLines: 1`** hiển thị trực tiếp bên dưới (`Compact < 720px`: `maxWidth: 60`, `spacing: 8`, dock `padding: 12h × 10v` giữ trọn 5 nút 1-1 trên 1 hàng tại `390px` `332 <= 342dp`; `>= 720px`: `maxWidth: 72`, `spacing: 12`, `padding: 16h × 12v`).<br>- Bọc `Semantics(button: true, toggled: toggled, enabled: onPressed != null, label: label)`.<br>- `AppCallControlDock`: khung tối `callDockSurface`, bo `28dp`, viền `onCallScrim 12%`, `Wrap` căn giữa. |

---

## 4. Hợp Đồng Bảo Toàn 178 Tests (`client/test/**`)

Kiểm toán toàn bộ 45 tệp test xác định các bất biến **KHÔNG ĐƯỢC PHÁ VỠ** khi refactor Wave 5 (mục tiêu: **0/178 tests bị gãy**):

| Nhóm Kiểm thử & Tệp đại diện | Hợp đồng Bắt buộc Giữ Nguyên | Quy tắc An toàn Khi Triển khai Wave 5 |
| :--- | :--- | :--- |
| **Theme & Adaptive** (`adaptive_controls_and_theme_test.dart`, `phase4_breakpoints_and_settings_test.dart`) | `AppSemanticColors.light.activeSpeakerRing == Color(0xFF22C55E)`, `dark == Color(0xFF4ADE80)`; `bodyLarge.height >= 1.35`, `headlineSmall.height >= 1.35`; `CupertinoActivityIndicator` & `CupertinoAlertDialog` trên iOS vs `CircularProgressIndicator` & `Dialog` trên Android; `ContactsPage`/`SettingsPage` 0 overflow tại `390×844` & `1280×800`. | Không đổi giá trị 27 trường cũ trong `AppSemanticColors`; giữ nguyên `.adaptive` trong `adaptive_controls.dart`. |
| **Call 1-1 & Group SFU** (`call_page_test.dart`, `group_call_page_test.dart`, `phase2_p2p_call_e2e_test.dart`, `phase3_sfu_adaptive_and_screenshare_e2e_test.dart`) | Test bấm trực tiếp `find.text(L10nKeys.resolve(...))` cho: `callActionAcceptAudio`, `callActionAcceptVideo`, `callActionDecline`, `callActionMute`, `callActionCameraOff`, `callActionFlipCamera`, `callActionRouteEarpiece`, `callActionHangup`, `callActionClose`, `callActionRedial`, `screenShareActionStart`, `callGroupInviteMore`, `callGroupCapacityBackToChat`. Giữ `Icons.keyboard_arrow_down_rounded` (minimize), `Icons.person_add_alt_1_outlined` (invite 1-1), `Icons.graphic_eq`, `Texture`, `InteractiveViewer`, `Thành viên (12)`, `1 / 3`, `1 / 2`, `00:00`/`01:05`, `150% DPI`, `0 / 1  •  15/16`. | **`AppCallActionButton` luôn hiển thị đúng text L10n bên dưới vòng tròn** (không ẩn nhãn, không giấu nút vào menu `⋯`); giữ nguyên chuỗi `callAudioFirstBanner`, `callReconnectingBanner`, `callGroupSfuReconnecting`, `callRemote*`. |
| **Global Call Bar** (`active_call_return_bar_test.dart`) | `ActiveCallReturnBar`, tiêu đề sạch (`'Cuộc gọi'`), `callBannerTapToReturn`, thời lượng tiền tố `' · 00:05'`, icons `Icons.mic`, `Icons.mic_off`, `Icons.call`, `Icons.videocam`, `Icons.call_end`, `callBannerOtherCallActive`, `callActionReturnToCall`. | Khi đồng bộ thẩm mỹ nút tròn & nâng hit target Mobile, giữ nguyên `prefix: ' · '` và đủ 5 `IconData` trên. |
| **Chat & 3-Pane Shell** (`chat_conversation_and_room_test.dart`, `adaptive_workspace_shell_test.dart`, `message_hover_and_context_menu_test.dart`, `phase1_e2e_flow_test.dart`) | `NavigationBar` & `NavigationRail` + badge unread (`'3'`), `ConversationMasterTile`, `'Chưa có cuộc trò chuyện nào.'`, `'Tạo hội thoại'`, `'Tìm kiếm (Ctrl+K)'`, `'Họp nhóm SFU'` + `Semantics('Bắt đầu họp nhóm video SFU')`, `Icons.video_call`, `Icons.info_outline`, `Icons.send`, `'Tin nhắn đã được thu hồi'`, `'Thử lại'`, `'Hôm nay'`, `'Tệp đính kèm'`, `MessageHoverToolbar` (`Icons.edit_outlined`, `Icons.undo`, `Icons.copy_outlined`, `Icons.flag_outlined`), `GroupInspectorPanel`, `TextField.first` focus bởi `Ctrl+K`. | Giữ `IconButton(icon: Icon(Icons.send))` **luôn có mặt trong cây** của `MessageComposerBar` (chỉ đổi màu theo `ValueListenableBuilder`); giữ nguyên `'Tìm kiếm (Ctrl+K)'` ở `EmptyWorkspaceDetail`; giữ chuỗi empty phòng chat `'Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'`. |
| **Auth, Contacts, Search, Settings, Devices** (`auth_test.dart`, `auth_and_settings_ux_test.dart`, `contacts_test.dart`, `settings_test.dart`, `group_details_and_fts_search_test.dart`) | `FilledButton('Đăng nhập')`, `'Tạo tài khoản'`, `'Quên mật khẩu?'`, `'Đăng ký tài khoản'`, `Icons.visibility`/`Icons.visibility_off`; `DeviceManagementPage` giữ danh sách cũ + `LinearProgressIndicator` khi refresh; `SettingsPage` có đúng **4 `SettingsSectionCard`** đúng tên & đúng **2 `SwitchListTile`**; `FtsSearchPage` có `'Tìm kiếm tin nhắn'` + `Icons.close` bên trong `TextField`; `ContactsPage` có `Icons.call_outlined`, `Icons.videocam_outlined`, `'Tạo mã mời 1-1'`, `'Bỏ chặn'`, `'Danh sách chặn đang trống.'`. | Trên `ContactsPage`, gom `Chặn`/`Báo cáo` vào menu `⋮` **chỉ khi `< 720px`**, vẫn giữ `call_outlined`/`videocam_outlined`/`chat_bubble_outline` hiển thị trực tiếp (bộ test chạy `800×600` & mobile đều xanh 100%). |
| **E2EE, Storage & Safety** (`e2ee_widgets_and_dialog_test.dart`, `storage_low_disk_and_lan_test.dart`, `store_safety_dialogs_test.dart`, `permission_health_wizard_test.dart`) | `SafetyNumberGrid`, `QrMatrixSurface` nền `#FFFFFF` + quiet zone `16dp` ở Dark Mode, `E2eeDesyncMessageCard`, `LowStorageBanner` + `Icons.cleaning_services`, `TextField` trong dialog báo cáo/xóa tài khoản/mở khóa DB/backup. | Gỡ `OutlineInputBorder()` hardcode nhưng giữ nguyên cấu trúc `TextField` & tất cả nhãn L10n; tuyệt đối giữ nền trắng `#FFFFFF` cho `QrMatrixSurface`. |

---

## 5. Kế Hoạch Chia Worker Wave 5 Song Song (0 Xung Đột Tệp)

Triển khai theo mô hình **2 Pha (5A Tuần tự Nền tảng -> 5B Song song 3 Worker độc lập)** để tránh hoàn toàn lỗi biên dịch thiếu primitive và 0% xung đột file:

```text
Phase 5A (Foundation — 1 worker)                 Phase 5B (3 Parallel Workers — 100% Disjoint)
┌──────────────────────────────────┐            ┌──────────────────────────────────────────────┐
│ dev-ui-foundation                │            │ W1: dev-call-unify                           │
│ - shared/ui/** (tokens, 18 sub-  │─── merge ──┼──> pages/call/** + widgets/call/**           │
│   themes, 5 primitives)          │   & gate   ├──────────────────────────────────────────────┤
│ - test/ui/wave5_primitives_...   │   PASSED   │ W2: dev-chat-shell                           │
└──────────────────────────────────┘            ├──> pages/chat/** + widgets/chat/**           │
                                                ├──────────────────────────────────────────────┤
                                                │ W3: dev-services-polish                      │
                                                └──> pages/{auth,contacts,e2ee,settings,       │
                                                     storage}/** + widgets/{e2ee,platform,     │
                                                     safety,settings,storage}/**               │
                                                └──────────────────────────────────────────────┘
```

### 5.1. Phase 5A — `dev-ui-foundation` (Điều kiện tiên quyết)
- **Phạm vi sở hữu ĐỘC QUYỀN**:
  - Sửa: `client/lib/shared/ui/{app_semantic_colors,app_theme,app_breakpoints}.dart`, **`client/lib/entities/call/call_entities.dart`** (khóa sẵn `CallSessionView.peerReconnecting = false`, `graceTimeoutSecs: int?` & `ActiveSfuRoomPrompt` để `W1` và `W5` biên dịch song song 100% độc lập — `HRK-W5-01`), `client/lib/shared/l10n/{l10n_keys,l10n_phase2_messages}.dart` (khóa đủ **6 khóa L10n Track C**: `callPeerReconnectingBanner`, `callRecoveringLocalBanner`, `callEndedPeerDisconnected`, `callSfuRejoinBanner`, `callSfuRejoinAction`, `callSfuRejoinDismiss`).
  - Tạo mới: `client/lib/shared/ui/{app_component_themes,app_notice_banner,app_empty_state,app_search_field,app_section_header,app_call_action_button}.dart`
  - Test mới: `client/test/ui/wave5_primitives_and_theme_test.dart` (kiểm chứng đủ 18 sub-themes Light/Dark, 42 tokens `AppSemanticColors`, 7 tones `AppNoticeBanner`, `AppSearchField` clear button + `⌘K`/`Ctrl+K`, `AppEmptyState`/`AppErrorState` onDarkStage, `AppCallActionButton` circular + L10n label + Semantics + vừa 1 hàng trên `390px`).
- **Cổng bàn giao 5A**: `check-dependency-policy.ps1` `0` vi phạm + `dart format` + `flutter analyze` + `178 + N` tests PASS.

### 5.2. Phase 5B — 3 Worker UX Chạy Song Song (`W1`..`W3`) + 2 Worker Track C (`W4`..`W5`, 0 File Trùng)
> **Ghi chú**: `W1/W2/W3` chỉ sửa tầng `pages/**` và `widgets/**` (không sửa `app/**`, `entities/**`, `features/**`, `shared/ui/**`). Toàn bộ `proto/**`, `server/**`, `core-sdk/**` thuộc **`W4`**, và `features/call/**`, `app/**`, `shared/platform/**`, `shared/sdk/**`, `android/**` cùng `widgets/call/active_sfu_room_banner.dart` thuộc **`W5`** — **0 file trùng** giữa tất cả 6 lát cắt `5A`, `W1`, `W2`, `W3`, `W4`, `W5`.

| Worker | Phạm vi Tệp Sở hữu Độc quyền | Hạng mục Triển khai Chính & Test Bổ sung |
| :--- | :--- | :--- |
| **W1: `dev-call-unify`** *(Unified Call Stage)* | `client/lib/pages/call/{call_page,group_call_page}.dart`<br>`client/lib/widgets/call/{active_call_return_bar,call_banners,call_controls_bar,call_stage_colors,call_video_surface,group_call_controls_bar,group_call_stage_views,invite_third_party_sheet,screen_share_stage,sfu_participant_tile,sfu_video_grid}.dart`<br>Test: `client/test/pages/call/**`, `client/test/ui/active_call_return_bar_test.dart` | - Đưa 100% `GroupCallPage` (Scaffold, AppBar, Waiting/Error, Sidebar `callSidebarSurface`) sang sân khấu tối `callStageSurface`.<br>- Thay `ActiveCallControlsBar` & `GroupCallControlsBar` bằng `AppCallControlDock` + `AppCallActionButton` (`48dp` Mobile / `44dp` Desktop + nhãn L10n, `CallPage` 5 nút 1 hàng trên `390px`).<br>- Dùng `session.peerReconnecting` (`5A`) hiển thị `AppNoticeBanner(tone: callStage, isLoading: true, liveRegion: true)` với `callPeerReconnectingBanner`/`callRecoveringLocalBanner`; map `PEER_DISCONNECTED` trên `CallEndedSummaryCard` sang `callEndedPeerDisconnected`.<br>- Thay `Icon(Icons.person)` trên `SfuParticipantTile` bằng `AppAvatar`; bỏ `MaterialBanner` & `OutlineInputBorder()` ở `call_page`, `call_banners`, `group_call_stage_views`, `invite_third_party_sheet`.<br>- Đồng bộ `ActiveCallReturnBar` (`callReturnBarSurface`, chấm live tĩnh `#4ADE80` đạt `4.66:1`, nút tròn `>= 44dp` Mobile). |
| **W2: `dev-chat-shell`** *(Chat Canvas & Shell)* | `client/lib/pages/chat/{adaptive_shell_panes,adaptive_workspace_layouts,adaptive_workspace_shell,chat_room_page,conversation_list_page,fts_search_page,group_details_page}.dart`<br>`client/lib/widgets/chat/{chat_room_app_bar,chat_room_dialogs,conversation_master_pane,conversation_master_tiles,group_details_dialogs,group_inspector_panel,group_inspector_sections,message_bubble_card,message_bubble_list,message_composer_bar,message_hover_toolbar}.dart`<br>Test: `client/test/ui/{adaptive_workspace_shell_test,message_hover_and_context_menu_test}.dart` | - Áp `chatCanvasSurface` cho `MessageBubbleList` & `EmptyWorkspaceDetail`; bong bóng `outgoingBubbleSurface`/`incomingBubbleSurface` + viền `incomingBubbleBorder`.<br>- Nhịp cụm `2dp/10dp`, neo `AppAvatar` nhóm ở `isLastInGroup` (`CrossAxisAlignment.end`), thẻ media ảnh/tệp phân cấp, Welcome Card phòng trống bằng `AppEmptyState`.<br>- Nâng `MessageComposerBar` với `ValueListenableBuilder<TextEditingValue>` đổi màu nút Gửi (giữ `IconButton(Icons.send)` luôn trong cây).<br>- Thay 3 ô search bằng `AppSearchField` (`⌘K`/`Ctrl+K`), thay `MaterialBanner`/`MasterDegradedBanner` bằng `AppNoticeBanner`, gỡ `OutlineInputBorder()` ở `chat_room_dialogs`. |
| **W3: `dev-services-polish`** *(Auth, Contacts, Settings, Storage, E2EE)* | `client/lib/pages/{auth,contacts,e2ee,settings,storage}/**`<br>`client/lib/widgets/{e2ee,platform,safety,settings,storage}/**`<br>*(nếu tách card tìm kiếm Contacts, tạo `client/lib/widgets/contacts/contact_search_card.dart`)*<br>Test: `client/test/ui/{auth_and_settings_ux_test,adaptive_controls_and_theme_test}.dart` | - Thay 3 notice box trùng lặp trong `auth/`, error cards trong `settings_page`, và error text trần bằng `AppNoticeBanner`; dùng `AppEmptyState`/`AppErrorState`/`AppSectionHeader` đồng bộ.<br>- `ContactsPage`: dùng `AppSearchField`, sửa hit target Mobile `< 720px` (3 nút chính `>= 48dp` + menu `⋮` cho Chặn/Báo cáo), giữ inline trên Desktop `>= 720px`.<br>- Gỡ toàn bộ 8 chỗ override `OutlineInputBorder()` trong `safety_number_dialog`, `delete_account_dialog`, `report_abuse_dialog`, `transport_diagnostics_card`, `backup_password_form`, `encrypted_db_status_card`, `lan_transfer_progress_card`.<br>- Chuẩn hóa `E2eeKeyChangeBanner` & `LowStorageBanner` dùng `AppNoticeBanner` (giữ nguyên `liveRegion`, `Icons.cleaning_services` và QR `#FFFFFF` + quiet zone `16dp`). |

### 5.3. Track C — Active Call Recovery & Rejoin (`20s` Grace Window) + Android Logcat Reliability Fixes

Track C xử lý triệt để kịch bản **tắt/mở lại app giữa cuộc gọi 1-1 P2P & SFU trên 5 OS** và **3 lỗi logcat Android**, với **0 thay đổi chữ ký FRB v2 (`client/lib/src/rust/**`)** theo hợp đồng đã khóa tại [api-design.md](./api-design.md) (§2.2, §2.3, §3.2.F, §4.2.1) và [screen-specs.md](./screen-specs.md) (§9.4.5).

#### A. Bất Biến & Máy Trạng Thái Chống Race Condition / Zombie Call (`BLK-W5-02`, `BLK-W5-03`, `HRK-W5-03`)
1. **Tách cửa sổ chờ `20s` vs `3s` trên Server (`GatewayWsDispatcher` + `CallSignalingManager`)**:
   - **`ACTIVE_CALL_DISCONNECT_GRACE_DELAY = Duration::from_secs(20)`** áp dụng riêng cho phiên 1-1 `CallPhase::Active`; giữ `DEFAULT_DISCONNECT_CALL_GRACE_DELAY = Duration::from_secs(3)` cho `CallPhase::Ringing` và `SFU` room eviction.
   - Khi `on_disconnected` nhận thấy `(user_id, device_id)` sở hữu phiên `Active` ngắt WS: đánh dấu `reconnecting_device = Some((user_id, device_id))`, tăng đơn điệu **`disconnect_epoch: u64`**, đặt **`resumed_since_disconnect = false`**, và gửi **`CallPeerReconnecting` (`tag = 68`)** đích danh tới `RelayTarget` của peer còn lại.
2. **Timer Key 4-Tuple & Chống Zombie (`BLK-W5-03`)**:
   - **`GET /api/v1/calls/active` thuần chỉ-đọc** (`0` ghi `CallRegistry`); **chỉ** khung **`CallIceRestart`** hợp lệ trên WSS từ đúng `(session.user_id, session.device_id)` khớp `caller_device_id`/`callee_winning_device_id` trong `resolve_media_relay_target` mới đặt `resumed_since_disconnect = true`, tăng `activity_seq` và xóa `reconnecting_device`.
   - Timer `20s` lưu bộ 4 **`(call_id, user_id, device_id, captured_epoch)`** và gọi **`evict_orphaned_call_by_epoch`** tra trực tiếp **`by_call_id.get(&call_id)`** (tuyệt đối không tra `by_user` để không bao giờ ngắt nhầm cuộc gọi `call_2` mới!). Chỉ bỏ qua eviction khi `session.disconnect_epoch != captured_epoch` HOẶC (`hub.is_device_online(user_id, device_id)` VÀ `session.resumed_since_disconnect == true`). Nếu quá `20s` chưa `CallIceRestart` hoặc peer B bấm `CallHangup` → xóa session sạch, phát `CallHangup("PEER_DISCONNECTED")`, ghi `CALL_EVENT` (`active_p2p_call: null`).
3. **2-Way `CallIceRestart` (Đủ Audio/Video/TURN) & Chống N+1 SQL (`BLK-W5-02`, `HRK-W5-03`)**:
   - `GET /api/v1/calls/active` lọc trên RAM trước (`participant_count > 0`, thiết bị chưa join, `!is_kicked` & `!is_member_revoked` → `0` SQL nếu rỗng) rồi gom duy nhất **1 câu SQL batch `ANY($2)`** xác thực `conversation_members`, `room_title`, `sframe_required`.
   - `finish_ws_connected` gọi `GET /api/v1/calls/active` (qua `core-sdk/src/api/call_recovery.rs`): phát `ACTIVE_CALL_RECOVERY` (`CallCommand::ResumeActiveCall`), `WS_RECONNECTED_DURING_CALL`, `ACTIVE_SFU_ROOM_AVAILABLE`, `PEER_RECONNECTING` trên `watchCallEvents()` (`0` đổi chữ ký FRB v2).
   - Bên A cold-start (`ACTIVE_CALL_RECOVERY`) tải `getIceServers()` + `webRtc.createOffer(videoEnabled, iceServers)` (cấp phát lại textures + TURN) → gửi `callSendIceRestart(isAnswer: false)`; Bên B áp Offer + gọi `createIceRestartAnswer` (giữ nguyên textures cũ) → gửi `callSendIceRestart(isAnswer: true)` & về `Active`; Bên A áp Answer → `CallFsm` (`media_ops.rs` `&mut self`, reset `ice_recovery`) & Flutter cùng về `Active` + `MEDIA_CONNECTED`.

#### B. Đóng Gói 3 Lỗi Logcat Android Trong Track C (`HRK-W5-02`, `HRK-W5-04`, `MED-W5-02`)
1. **Zombie FGS Notification `41001` & Mở Lại Cuộc Gọi 1-1/SFU (`ACTION_OPEN_ACTIVE_CALL`)**:
   - `CallForegroundService.kt`: override `onTaskRemoved(rootIntent: Intent?)` gọi `stopForegroundSafely()`, `NotificationManager.cancel(ONGOING_NOTIFICATION_ID)` và `stopSelf()`; `openIntent` gắn `action = ACTION_OPEN_ACTIVE_CALL`, `EXTRA_CALL_ID ("extra_call_id")` và `EXTRA_IS_GROUP`.
   - `MainActivity.kt` (`dispatchCallIntent`): đọc `CallForegroundService.EXTRA_CALL_ID` (`"extra_call_id"`) trước rồi mới fallback sang `IncomingCallPushService.EXTRA_CALL_ID` (`"call_id"`), kèm `EXTRA_IS_GROUP`; đẩy sự kiện `active_call_opened` qua `AndroidCallChannel.kt` → `android_call_bridge.dart` → `call_os_event_router.dart` mở thẳng `/calls/<callId>` hoặc `/calls/<roomId>?group=1`. `group_call_session_coordinator.dart` gọi `startCallForegroundService(isGroup: true)` khi kích hoạt SFU.
2. **`MissingPluginException(chat.videocall/callkit_events)` trên Android/Desktop (`HRK-W5-04`)**:
   - `callkit_bridge.dart`: guard `!(isIosOverride ?? (defaultTargetPlatform == TargetPlatform.iOS))`. Cập nhật 2 test hiện hữu tại `client/test/shared/callkit_and_webrtc_bridges_test.dart:37,71` sang `CallKitBridge(isIosOverride: true)` + thêm test default non-iOS no-op.
3. **`GeneralSecurityException: decryption failed` trên Android Keystore (`MED-W5-02`)**:
   - `mobile_secret_token_vault.dart`: cấu hình `const FlutterSecureStorage(aOptions: AndroidOptions(resetOnError: true))` và bọc `try / on PlatformException` trong `FlutterKeyValueSecretStorage.read()` để chủ động xóa key hỏng và trả `null`.

#### C. Phân Chia File & Giao Điểm Worker 100% Disjoint (`W4` & `W5` — Đã Kiểm Chứng 0 Trùng File Với `5A`, `W1..W3`)

| Worker Track C | Phạm vi Tệp Sở hữu Độc quyền (Giữ `<= 400` dòng/tệp) | Giao điểm Contract & Kiểm soát Trần 400 Dòng |
| :--- | :--- | :--- |
| **W4: `dev-call-recovery-rust`** *(Proto + Gateway + Core SDK — song song `5A` & `W1..W3`)* | - `proto/v1/{wire,signaling}.proto`, **đồng bộ bản fallback** `proto/src/generated/chat.v1.rs` *(cơ chế kép `OUT_DIR` + fallback sandbox Windows của `proto/build.rs`)*, `proto/src/lib_tests.rs`<br>- `server/gateway/src/state/{wiring,calls_wiring}.rs` *(nối `calls.with_active_calls(...)` sau `build_push_and_signaling`, helper ở `calls_wiring.rs` giữ `wiring.rs <= 385`d)*<br>- `server/gateway/src/signaling/{types,domain/mod,manager,relay,redacted,sfu_events,p2p_lifecycle,sfu_room_registry}.rs` + **tạo mới** `signaling/active_calls.rs`<br>- `server/gateway/src/ws_dispatch/mod.rs` *(384d → tách logic grace sang `ws_dispatch/disconnect_grace.rs`)*<br>- `server/gateway/src/modules/calls/{handlers,types,domain,repo,mod}.rs` + **tạo mới** `modules/calls/active_calls_handler.rs` *(giữ `handlers.rs <= 380`d)*<br>- `core-sdk/src/call_fsm/**` *(gồm `media_ops.rs`: `&mut self`, `Reconnecting -> Active`, reset `ice_recovery`)*, `core-sdk/src/transport/http_client/**`, `core-sdk/src/api/{ws_connector,call_events,call_state}.rs` + **tạo mới** `core-sdk/src/api/call_recovery.rs` + **`core-sdk/src/api/mod.rs`** *(chỉ thêm `/// flutter_rust_bridge:ignore\nmod call_recovery;`, **0 đổi** `pub mod`/`pub use`/FRB v2)*<br>- Tests trong `server/gateway` & `core-sdk`. | - **0 chạm** `.dart`/`.kt` và **0 drift** `client/lib/src/rust/**`.<br>- `signaling/redacted.rs` có nhánh `CallPeerReconnecting` Zero-PII.<br>- `GET /api/v1/calls/active` thuần chỉ-đọc, `0` SQL khi không có ứng viên SFU, `1` batch SQL `ANY($2)` khi có ứng viên. |
| **W5: `dev-call-recovery-client`** *(Flutter Features/App/Platform + Android Kotlin — chạy sau `5A`, song song `W1..W3`)* | - `client/lib/features/call/{call_controller,call_signal_handler,call_signal_parser,call_os_event_router,call_session_actions,group_call_session_coordinator}.dart` + **tạo mới** `features/call/{call_recovery_coordinator,active_sfu_rooms_provider,pending_call_navigation_provider}.dart` *(tách khỏi `call_controller.dart` **398d** hạ xuống `<= 360`d)*<br>- `client/lib/widgets/call/active_sfu_room_banner.dart` *(TẠO MỚI, 0 đụng file `W1`)*<br>- `client/lib/app/{app_call_coordinator,router}.dart` + **tạo mới** `client/lib/app/app_theme_shell.dart` *(tách `_LocalThemeShell` khỏi `router.dart` 358d để cả 2 `<= 260`d)*<br>- `client/lib/shared/platform/{callkit_bridge,android_call_bridge,android_call_models,webrtc_media_bridge}.dart`, `client/lib/shared/sdk/mobile_secret_token_vault.dart`<br>- `client/android/app/src/main/kotlin/com/chatvideocall/client/{CallForegroundService,MainActivity,AndroidCallChannel,WebRtcMediaChannel}.kt`<br>- Tests: `client/test/features/call/call_recovery_test.dart`, `client/test/shared/{callkit_and_webrtc_bridges,android_and_desktop_bridges,sdk_bridge_storage_and_vault}_test.dart`. | - **Contract `W5 ↔ W1`**: `call_entities.dart` & 6 khóa L10n đã chốt ở **Phase 5A** → `W1` & `W5` biên dịch song song 0 phụ thuộc.<br>- **Contract `W5 ↔ W2`**: `ActiveSfuRoomBanner` gắn toàn cục tại `app_theme_shell.dart` dùng `AppNoticeBanner(tone: info, variant: topStrip, liveRegion: true)` → **0 sửa `pages/chat/**`**. |

---

## 6. Bộ Lệnh Kiểm Định & Tiêu Chí Nghiệm Thu Wave 5

Sau khi hợp nhất Phase 5A, `W1`–`W3` (UX) và `W4`–`W5` (Track C), chạy xanh **100%** cổng kiểm định chuẩn (`coding-standards.md §8`):

```powershell
# 1. Chính sách phụ thuộc, FSD 6 tầng, trần <= 400 dòng/file, Anti-Junk-Drawer
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-dependency-policy.ps1

# 2. Kiểm tra 0 BackdropFilter & 0 drift FRB v2 trên client/lib
Select-String -Path (Get-ChildItem -Recurse -File client\lib -Filter *.dart).FullName -Pattern 'BackdropFilter\s*\('
git diff --exit-code client/lib/src/rust/

# 3. Kiểm định Rust Track C (Proto + Gateway + Core SDK)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -W clippy::cognitive_complexity -W clippy::too_many_lines -D warnings
cargo test -p chat-proto --lib
cargo test -p chat-gateway --lib
cargo test -p core-sdk --lib

# 4. Format, Static Analyzer & Full Flutter Test Suite (chạy từ client/ hoặc Docker chat-flutter-sdk:local)
dart format --line-length=100 --output=none --set-exit-if-changed lib test
flutter analyze --fatal-infos --fatal-warnings
flutter test --reporter expanded
```

**Tiêu chí Chấp nhận Bắt buộc (Definition of Done Wave 5 + Track C)**:
- [ ] `check-dependency-policy.ps1`: **PASSED (`0 violations`)**, mọi tệp production `.rs`/`.dart` `<= 400` dòng, `0` package mới trong `client/pubspec.yaml`, `0` drift `client/lib/src/rust/`.
- [ ] **Rust Track C Tests (`chat-proto`, `chat-gateway`, `core-sdk`) PASS 100%**, bao phủ đủ 6 kịch bản bắt buộc: (1) kill & reopen `< 20s` phục hồi sạch + `ICE_RESTART` 2 chiều, (2) quá `20s` evict sạch + ghi `CALL_EVENT` + `active_p2p_call: null`, (3) double-disconnect race (`disconnect_epoch` không bị timer cũ bắn nhầm), (4) peer hangup giữa cửa sổ `20s` hủy ngay timer và không zombie, (5) `GET /api/v1/calls/active` Zero-PII (0 SDP/ICE) & chống IDOR/BOLA + lọc `is_kicked` trên `active_sfu_rooms`, (6) `CallPeerReconnecting` (`tag = 68`) roundtrip Proto3.
- [ ] **Flutter & Android Logcat Tests PASS 100%**: toàn bộ `178` tests hiện hữu + tối thiểu `15` test UX Wave 5 + tests Track C (`ACTIVE_CALL_RECOVERY`, `PEER_RECONNECTING`, `ACTIVE_SFU_ROOM_AVAILABLE` không auto-join, `active_call_opened` notif `41001`, `CallKitBridge` tắt trên non-iOS, `MobileSecretTokenVault` `resetOnError: true`).
- [ ] `dart format -l 100` (`0 changed`), `flutter analyze --fatal-infos --fatal-warnings` (`No issues found!`), `0` `BackdropFilter(`, `0` `OutlineInputBorder()` hardcode ngoài `shared/ui/`, `0` `MaterialBanner(` trong `pages/` & `widgets/`, và 100% tệp dùng LF (`CR = 0`).
