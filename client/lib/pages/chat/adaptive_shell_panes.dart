import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';

/// Empty detail placeholder displayed on desktop `>= 720px` before selecting a room.
class EmptyWorkspaceDetail extends StatelessWidget {
  const EmptyWorkspaceDetail({super.key});

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return ColoredBox(
      color: colors.surfaceContainerLowest,
      child: Center(
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.xxl),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(Icons.forum_outlined, size: 48, color: colors.onSurfaceVariant),
              const SizedBox(height: AppSpacing.md),
              Text(
                'Chọn một cuộc trò chuyện hoặc nhấn Ctrl/Cmd+K để tìm kiếm.',
                textAlign: TextAlign.center,
                style: Theme.of(context).textTheme.bodyLarge,
              ),
            ],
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
    super.key,
  });

  final int selectedIndex;
  final ValueChanged<int> onDestinationSelected;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return SizedBox(
      width: AppSpacing.navRailWidth,
      child: NavigationRail(
        backgroundColor: colors.surfaceContainerLow,
        selectedIndex: selectedIndex,
        labelType: NavigationRailLabelType.all,
        onDestinationSelected: onDestinationSelected,
        destinations: const <NavigationRailDestination>[
          NavigationRailDestination(
            icon: Icon(Icons.chat_bubble_outline),
            selectedIcon: Icon(Icons.chat_bubble),
            label: Text('Chat'),
          ),
          NavigationRailDestination(
            icon: Icon(Icons.contacts_outlined),
            selectedIcon: Icon(Icons.contacts),
            label: Text('Danh bạ'),
          ),
          NavigationRailDestination(
            icon: Icon(Icons.search),
            label: Text('Tìm FTS5'),
          ),
          NavigationRailDestination(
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
