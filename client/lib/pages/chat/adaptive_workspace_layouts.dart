import 'package:chat_client/pages/chat/adaptive_shell_panes.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/contacts/contacts_page.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';

/// Compact `< 720px` single-column stack layout for `AdaptiveWorkspaceShell`.
class AdaptiveCompactWorkspaceLayout extends StatelessWidget {
  const AdaptiveCompactWorkspaceLayout({
    required this.navIndex,
    required this.quickSearchOpen,
    required this.selectedConversationId,
    required this.selectedAnchorRowId,
    required this.selectedIsGroup,
    required this.masterPane,
    required this.searchPane,
    required this.quickSearchPane,
    required this.onSelectNavIndex,
    required this.onBackFromRoom,
    required this.onOpenQuickSearch,
    this.onStartGroupSfuCall,
    super.key,
  });

  final int navIndex;
  final bool quickSearchOpen;
  final String? selectedConversationId;
  final int? selectedAnchorRowId;
  final bool selectedIsGroup;
  final Widget masterPane;
  final Widget searchPane;
  final Widget quickSearchPane;
  final ValueChanged<int> onSelectNavIndex;
  final VoidCallback onBackFromRoom;
  final VoidCallback onOpenQuickSearch;
  final VoidCallback? onStartGroupSfuCall;

  @override
  Widget build(BuildContext context) {
    if (quickSearchOpen) return quickSearchPane;

    if (navIndex == 0 && selectedConversationId != null) {
      return ChatRoomPage(
        key: ValueKey<String>(selectedConversationId!),
        conversationId: selectedConversationId!,
        anchorRowId: selectedAnchorRowId,
        isGroup: selectedIsGroup,
        showLowStorageBanner: false,
        onStartGroupSfuCall: onStartGroupSfuCall,
        onBackPressed: onBackFromRoom,
        onOpenSearch: onOpenQuickSearch,
      );
    }

    final body = switch (navIndex) {
      1 => const ContactsPage(embeddedMode: true),
      2 => searchPane,
      3 => const SettingsPage(embeddedMode: true),
      _ => masterPane,
    };

    return Scaffold(
      body: SafeArea(child: body),
      bottomNavigationBar: NavigationBar(
        selectedIndex: navIndex,
        onDestinationSelected: onSelectNavIndex,
        destinations: const <NavigationDestination>[
          NavigationDestination(icon: Icon(Icons.chat_bubble_outline), label: 'Chat'),
          NavigationDestination(icon: Icon(Icons.contacts_outlined), label: 'Danh bạ'),
          NavigationDestination(icon: Icon(Icons.search), label: 'Tìm FTS5'),
          NavigationDestination(icon: Icon(Icons.settings_outlined), label: 'Cài đặt'),
        ],
      ),
    );
  }
}

/// Multi-pane (`Medium` 2-pane + overlay, `Expanded` 3-pane) layout for `AdaptiveWorkspaceShell`.
class AdaptiveMultiPaneWorkspaceLayout extends StatelessWidget {
  const AdaptiveMultiPaneWorkspaceLayout({
    required this.sizeClass,
    required this.navIndex,
    required this.quickSearchOpen,
    required this.inspectorOpen,
    required this.selectedConversationId,
    required this.selectedAnchorRowId,
    required this.selectedIsGroup,
    required this.recentMediaMessages,
    required this.masterPane,
    required this.searchPane,
    required this.quickSearchPane,
    required this.onSelectNavIndex,
    required this.onToggleInspector,
    required this.onCloseInspector,
    required this.onLeaveGroupCompleted,
    required this.onOpenQuickSearch,
    this.onStartGroupSfuCall,
    super.key,
  });

  final WindowSizeClass sizeClass;
  final int navIndex;
  final bool quickSearchOpen;
  final bool inspectorOpen;
  final String? selectedConversationId;
  final int? selectedAnchorRowId;
  final bool selectedIsGroup;
  final List<MessageDto> recentMediaMessages;
  final Widget masterPane;
  final Widget searchPane;
  final Widget quickSearchPane;
  final ValueChanged<int> onSelectNavIndex;
  final VoidCallback onToggleInspector;
  final VoidCallback onCloseInspector;
  final VoidCallback onLeaveGroupCompleted;
  final VoidCallback onOpenQuickSearch;
  final VoidCallback? onStartGroupSfuCall;

  @override
  Widget build(BuildContext context) {
    final showChatView = navIndex == 0 && !quickSearchOpen;

    final detailPane = switch (navIndex) {
      1 => const ContactsPage(embeddedMode: true),
      2 => searchPane,
      3 => const SettingsPage(embeddedMode: true),
      _ when quickSearchOpen => quickSearchPane,
      _ when selectedConversationId != null => ChatRoomPage(
          key: ValueKey<String>('${selectedConversationId!}_${selectedAnchorRowId ?? 0}'),
          conversationId: selectedConversationId!,
          anchorRowId: selectedAnchorRowId,
          isGroup: selectedIsGroup,
          embeddedMode: true,
          showLowStorageBanner: false,
          onStartGroupSfuCall: onStartGroupSfuCall,
          onToggleInspector: onToggleInspector,
          onOpenSearch: onOpenQuickSearch,
        ),
      _ => const EmptyWorkspaceDetail(),
    };

    final hasRoom = showChatView && inspectorOpen && selectedConversationId != null;
    final showInlineInspector = sizeClass == WindowSizeClass.expanded && hasRoom;
    final showOverlayInspector = sizeClass == WindowSizeClass.medium && hasRoom;

    return Scaffold(
      body: Stack(
        children: <Widget>[
          Row(
            children: <Widget>[
              AdaptiveWorkspaceNavRail(
                selectedIndex: navIndex,
                onDestinationSelected: onSelectNavIndex,
              ),
              const VerticalDivider(width: 1),
              if (navIndex == 0) ...<Widget>[
                SizedBox(
                  width: AppSpacing.masterPaneWidth,
                  child: masterPane,
                ),
                const VerticalDivider(width: 1),
              ],
              Expanded(child: detailPane),
              if (showInlineInspector) ...<Widget>[
                const VerticalDivider(width: 1),
                GroupInspectorPanel(
                  conversationId: selectedConversationId!,
                  recentMediaMessages: recentMediaMessages,
                  onClose: onCloseInspector,
                  onLeaveGroupCompleted: onLeaveGroupCompleted,
                ),
              ],
            ],
          ),
          if (showOverlayInspector)
            MediumOverlayInspector(
              conversationId: selectedConversationId!,
              recentMediaMessages: recentMediaMessages,
              onClose: onCloseInspector,
              onLeaveGroupCompleted: onLeaveGroupCompleted,
            ),
        ],
      ),
    );
  }
}
