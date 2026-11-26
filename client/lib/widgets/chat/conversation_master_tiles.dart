import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/settings/transport_region_chip.dart';
import 'package:flutter/material.dart';

/// Telegram/WhatsApp-inspired conversation tile with [AppAvatar], formatted timestamp,
/// safe title (zero raw UUIDs), bold unread state, hover highlight, and context menus.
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
    final textTheme = Theme.of(context).textTheme;
    final semantic = AppSemanticColors.of(context);
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final hasUnread = conversation.unreadCount > 0;
    final displayTitle = safeConversationTitle(
      title: conversation.title,
      isGroup: conversation.isGroup,
    );
    final timeLabel = formatConversationTime(conversation.lastMessageAtMs);
    final preview = formatConversationPreview(
      rawPreview: conversation.lastMessagePreview,
      isGroup: conversation.isGroup,
      locale: resolveAppLocale(context),
    );
    final normalTextColor = hasUnread
        ? (isSelected ? colors.onSecondaryContainer : colors.onSurface)
        : (isSelected
            ? colors.onSecondaryContainer.withValues(alpha: 0.85)
            : colors.onSurfaceVariant);
    final mutedColor =
        isSelected ? colors.onSecondaryContainer.withValues(alpha: 0.85) : colors.onSurfaceVariant;
    final (Color previewTextColor, Color previewIconColor, FontWeight previewWeight) =
        switch (preview.tone) {
      ConversationPreviewTone.normal => (
          normalTextColor,
          normalTextColor,
          hasUnread ? FontWeight.w600 : FontWeight.w400,
        ),
      ConversationPreviewTone.muted => (mutedColor, mutedColor, FontWeight.w400),
      ConversationPreviewTone.alert => (
          colors.error,
          colors.error,
          hasUnread ? FontWeight.w600 : FontWeight.w500,
        ),
      ConversationPreviewTone.e2ee => (
          normalTextColor,
          semantic.onE2eeVerifiedContainer,
          hasUnread ? FontWeight.w600 : FontWeight.w400,
        ),
    };

    final titleStyle = textTheme.titleSmall?.copyWith(
      fontWeight: hasUnread ? FontWeight.w700 : FontWeight.w600,
      color: isSelected ? colors.onSecondaryContainer : colors.onSurface,
    );
    final titleWidget = Text(
      displayTitle,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: titleStyle,
    );

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: 2),
      child: GestureDetector(
        onSecondaryTapUp: onSecondaryTapUp,
        child: Material(
          color: isSelected ? colors.secondaryContainer : Colors.transparent,
          borderRadius: BorderRadius.circular(AppRadii.md),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            hoverColor: semantic.hoverSurface,
            onTap: onTap,
            onLongPress: onLongPress,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppSpacing.md,
                vertical: 10,
              ),
              child: Row(
                children: <Widget>[
                  AppAvatar(
                    displayName: displayTitle,
                    seedId: conversation.id,
                    radius: 22,
                    isGroup: conversation.isGroup,
                  ),
                  const SizedBox(width: AppSpacing.md),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: isDesktop
                                  ? Tooltip(message: displayTitle, child: titleWidget)
                                  : titleWidget,
                            ),
                            if (timeLabel.isNotEmpty) ...<Widget>[
                              const SizedBox(width: AppSpacing.sm),
                              Text(
                                timeLabel,
                                style: textTheme.labelSmall?.copyWith(
                                  color: hasUnread ? colors.primary : colors.onSurfaceVariant,
                                  fontWeight: hasUnread ? FontWeight.w600 : FontWeight.w500,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ],
                          ],
                        ),
                        const SizedBox(height: 3),
                        Row(
                          children: <Widget>[
                            if (preview.icon != null) ...<Widget>[
                              ExcludeSemantics(
                                child: Icon(preview.icon, size: 14, color: previewIconColor),
                              ),
                              const SizedBox(width: 4),
                            ],
                            Expanded(
                              child: Text(
                                preview.text,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                softWrap: false,
                                style: textTheme.bodySmall?.copyWith(
                                  color: previewTextColor,
                                  fontWeight: previewWeight,
                                  fontStyle: preview.isItalic ? FontStyle.italic : FontStyle.normal,
                                  fontFeatures: preview.useTabularFigures
                                      ? const <FontFeature>[FontFeature.tabularFigures()]
                                      : null,
                                ),
                              ),
                            ),
                            if (hasUnread) ...<Widget>[
                              const SizedBox(width: AppSpacing.sm),
                              _UnreadCountPill(count: conversation.unreadCount),
                            ],
                          ],
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _UnreadCountPill extends StatelessWidget {
  const _UnreadCountPill({required this.count});

  final int count;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final label = count > 99 ? '99+' : '$count';
    return Container(
      constraints: const BoxConstraints(minWidth: 20, minHeight: 20),
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: colors.primary,
        borderRadius: BorderRadius.circular(AppRadii.pill),
      ),
      child: Text(
        label,
        style: TextStyle(
          color: colors.onPrimary,
          fontSize: 11,
          fontWeight: FontWeight.w600,
          height: 1.1,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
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
                CircleAvatar(radius: 22, backgroundColor: colors.surfaceContainerHigh),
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
    final isDraining = status == ConnectionStateDto.draining;
    return Padding(
      padding: const EdgeInsets.fromLTRB(AppSpacing.md, 0, AppSpacing.md, AppSpacing.sm),
      child: AppNoticeBanner(
        message: isDraining
            ? 'Đang bảo trì — vẫn đọc lịch sử cục bộ.'
            : 'Ngoại tuyến — vẫn đọc & tìm FTS5 cục bộ.',
        tone: AppNoticeTone.warning,
        icon: isDraining ? Icons.engineering_outlined : Icons.wifi_off,
        liveRegion: true,
      ),
    );
  }
}

/// Bottom connection state indicator with icon + color and optional transport pill.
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
