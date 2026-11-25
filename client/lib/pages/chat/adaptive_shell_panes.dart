import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';

/// Empty detail placeholder displayed on desktop `>= 720px` before selecting a room.
class EmptyWorkspaceDetail extends StatelessWidget {
  const EmptyWorkspaceDetail({
    this.onCreateConversation,
    this.onOpenQuickSearch,
    super.key,
  });

  final VoidCallback? onCreateConversation;
  final VoidCallback? onOpenQuickSearch;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    return ColoredBox(
      color: colors.surfaceContainerLowest,
      child: Center(
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.xxl),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Container(
                  width: 72,
                  height: 72,
                  decoration: BoxDecoration(
                    color: colors.secondaryContainer,
                    shape: BoxShape.circle,
                  ),
                  child: Icon(
                    Icons.forum_outlined,
                    size: 36,
                    color: colors.onSecondaryContainer,
                  ),
                ),
                const SizedBox(height: AppSpacing.lg),
                Text(
                  'Bắt đầu trò chuyện',
                  style: textTheme.titleMedium,
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: AppSpacing.xs),
                Text(
                  'Chọn một cuộc trò chuyện hoặc nhấn Ctrl/Cmd+K để tìm kiếm.',
                  textAlign: TextAlign.center,
                  style: textTheme.bodyMedium?.copyWith(color: colors.onSurfaceVariant),
                ),
                if (onCreateConversation != null || onOpenQuickSearch != null) ...<Widget>[
                  const SizedBox(height: AppSpacing.xl),
                  Wrap(
                    spacing: AppSpacing.sm,
                    runSpacing: AppSpacing.sm,
                    alignment: WrapAlignment.center,
                    children: <Widget>[
                      if (onCreateConversation != null)
                        FilledButton.icon(
                          onPressed: onCreateConversation,
                          icon: const Icon(Icons.add_comment_outlined, size: 18),
                          label: const Text('Tạo hội thoại'),
                        ),
                      if (onOpenQuickSearch != null)
                        OutlinedButton.icon(
                          onPressed: onOpenQuickSearch,
                          icon: const Icon(Icons.search, size: 18),
                          label: const Text('Tìm kiếm (Ctrl+K)'),
                        ),
                    ],
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// `72dp` left navigation rail for `Medium` (`720..1099px`) and `Expanded` (`>= 1100px`) layouts.
class AdaptiveWorkspaceNavRail extends StatelessWidget {
  const AdaptiveWorkspaceNavRail({
    required this.selectedIndex,
    required this.onDestinationSelected,
    this.unreadCount = 0,
    super.key,
  });

  final int selectedIndex;
  final ValueChanged<int> onDestinationSelected;
  final int unreadCount;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final badgeLabel = unreadCount > 99 ? '99+' : '$unreadCount';
    return SizedBox(
      width: AppSpacing.navRailWidth,
      child: NavigationRail(
        backgroundColor: colors.surfaceContainerLow,
        selectedIndex: selectedIndex,
        labelType: NavigationRailLabelType.all,
        onDestinationSelected: onDestinationSelected,
        destinations: <NavigationRailDestination>[
          NavigationRailDestination(
            icon: Badge(
              isLabelVisible: unreadCount > 0,
              label: Text(
                badgeLabel,
                style: const TextStyle(
                  fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
              child: const Icon(Icons.chat_bubble_outline),
            ),
            selectedIcon: Badge(
              isLabelVisible: unreadCount > 0,
              label: Text(
                badgeLabel,
                style: const TextStyle(
                  fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
              child: const Icon(Icons.chat_bubble),
            ),
            label: const Text('Chat'),
          ),
          const NavigationRailDestination(
            icon: Icon(Icons.contacts_outlined),
            selectedIcon: Icon(Icons.contacts),
            label: Text('Danh bạ'),
          ),
          const NavigationRailDestination(
            icon: Icon(Icons.search),
            label: Text('Tìm kiếm'),
          ),
          const NavigationRailDestination(
            icon: Icon(Icons.settings_outlined),
            selectedIcon: Icon(Icons.settings),
            label: Text('Cài đặt'),
          ),
        ],
      ),
    );
  }
}

/// Right-side overlay sheet wrapping [GroupInspectorPanel] at `Medium` (`720..1099px`) width.
class MediumOverlayInspector extends StatelessWidget {
  const MediumOverlayInspector({
    required this.conversationId,
    required this.recentMediaMessages,
    required this.onClose,
    required this.onLeaveGroupCompleted,
    super.key,
  });

  final String conversationId;
  final List<MessageDto> recentMediaMessages;
  final VoidCallback onClose;
  final VoidCallback onLeaveGroupCompleted;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Stack(
      children: <Widget>[
        Positioned.fill(
          child: GestureDetector(
            onTap: onClose,
            child: ColoredBox(color: colors.scrim.withValues(alpha: 0.35)),
          ),
        ),
        Positioned(
          top: 0,
          bottom: 0,
          right: 0,
          child: Material(
            elevation: AppElevation.overlay,
            child: GroupInspectorPanel(
              conversationId: conversationId,
              recentMediaMessages: recentMediaMessages,
              onClose: onClose,
              onLeaveGroupCompleted: onLeaveGroupCompleted,
            ),
          ),
        ),
      ],
    );
  }
}
