import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/settings/transport_region_chip.dart';
import 'package:flutter/material.dart';

/// Individual conversation item tile inside [ConversationMasterPane] with hover,
/// `tabularFigures` unread badge, desktop tooltip, and context menu triggers.
class ConversationMasterTile extends StatelessWidget {
  const ConversationMasterTile({
    required this.conversation,
    required this.isSelected,
    required this.onTap,
    required this.onSecondaryTapUp,
    required this.onLongPress,
    super.key,
  });

  final ConversationSummaryDto conversation;
  final bool isSelected;
  final VoidCallback onTap;
  final GestureTapUpCallback onSecondaryTapUp;
  final VoidCallback onLongPress;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final titleWidget = Text(
      conversation.title,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: Theme.of(context).textTheme.titleSmall,
    );

    return GestureDetector(
      onSecondaryTapUp: onSecondaryTapUp,
      child: Material(
        color: isSelected ? colors.secondaryContainer : Colors.transparent,
        child: ListTile(
          hoverColor: semantic.hoverSurface,
          selected: isSelected,
          selectedColor: colors.onSecondaryContainer,
          leading: CircleAvatar(
            child: Icon(conversation.isGroup ? Icons.group : Icons.person),
          ),
          title: isDesktop ? Tooltip(message: conversation.title, child: titleWidget) : titleWidget,
          subtitle: Text(
            conversation.lastMessagePreview ??
                (conversation.isGroup ? 'Nhóm chat' : 'Trò chuyện 1-1'),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          trailing: conversation.unreadCount > 0
              ? CircleAvatar(
                  radius: 12,
                  backgroundColor: colors.primary,
                  foregroundColor: colors.onPrimary,
                  child: Text(
                    conversation.unreadCount > 99 ? '99+' : '${conversation.unreadCount}',
                    style: const TextStyle(
                      fontSize: 11,
                      fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                    ),
                  ),
                )
              : null,
          onTap: onTap,
          onLongPress: onLongPress,
        ),
      ),
    );
  }
}

/// Fixed `72dp` skeleton loading placeholders preventing layout shift during initial load.
class ConversationSkeletonList extends StatelessWidget {
  const ConversationSkeletonList({super.key});

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return ListView.builder(
      itemCount: 6,
      itemBuilder: (_, __) {
        return SizedBox(
          height: 72,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.md),
            child: Row(
              children: <Widget>[
                CircleAvatar(backgroundColor: colors.surfaceContainerHigh),
                const SizedBox(width: AppSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: <Widget>[
                      Container(
                        height: 14,
                        width: 140,
                        decoration: BoxDecoration(
                          color: colors.surfaceContainerHigh,
                          borderRadius: BorderRadius.circular(AppRadii.xs),
                        ),
                      ),
                      const SizedBox(height: AppSpacing.sm),
                      Container(
                        height: 12,
                        width: 200,
                        decoration: BoxDecoration(
                          color: colors.surfaceContainerLow,
                          borderRadius: BorderRadius.circular(AppRadii.xs),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// Degraded connection notice shown when offline or draining while local SQLite remains readable.
class MasterDegradedBanner extends StatelessWidget {
  const MasterDegradedBanner({required this.status, super.key});

  final ConnectionStateDto status;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final isDraining = status == ConnectionStateDto.draining;
    return Container(
      margin: const EdgeInsets.fromLTRB(AppSpacing.md, 0, AppSpacing.md, AppSpacing.sm),
      padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.sm),
      decoration: BoxDecoration(
        color: semantic.warningContainer,
        borderRadius: BorderRadius.circular(AppRadii.sm),
      ),
      child: Row(
        children: <Widget>[
          Icon(
            isDraining ? Icons.engineering_outlined : Icons.wifi_off,
            size: 16,
            color: semantic.onWarningContainer,
          ),
          const SizedBox(width: AppSpacing.sm),
          Expanded(
            child: Text(
              isDraining
                  ? 'Đang bảo trì — vẫn đọc lịch sử cục bộ.'
                  : 'Ngoại tuyến — vẫn đọc & tìm FTS5 cục bộ.',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: semantic.onWarningContainer,
                  ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Bottom connection state indicator with icon + color (never color alone) and optional transport pill.
class MasterConnectionFooter extends StatelessWidget {
  const MasterConnectionFooter({
    required this.status,
    this.transportStatus,
    super.key,
  });

  final ConnectionStateDto status;
  final TransportRegionStatus? transportStatus;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final (label, icon, fg) = switch (status) {
      ConnectionStateDto.connected => ('Trực tuyến', Icons.circle, semantic.activeSpeakerText),
      ConnectionStateDto.connecting => ('Đang kết nối', Icons.sync, colors.primary),
      ConnectionStateDto.offline => ('Ngoại tuyến', Icons.wifi_off, colors.error),
      ConnectionStateDto.draining => (
          'Đang bảo trì',
          Icons.warning_amber,
          semantic.onWarningContainer,
        ),
    };

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.sm),
      decoration: BoxDecoration(
        color: colors.surfaceContainerLow,
        border: Border(top: BorderSide(color: colors.outlineVariant)),
      ),
      child: Row(
        children: <Widget>[
          Icon(icon, size: 12, color: fg),
          const SizedBox(width: AppSpacing.sm),
          Expanded(
            child: Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.labelSmall?.copyWith(color: fg),
            ),
          ),
          if (transportStatus != null && status != ConnectionStateDto.offline)
            TransportRegionChip(status: transportStatus!),
        ],
      ),
    );
  }
}
