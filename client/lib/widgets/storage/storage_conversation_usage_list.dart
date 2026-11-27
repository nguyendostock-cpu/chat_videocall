import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Displays per-conversation media storage breakdown and `"Dọn phòng..."` action.
class StorageConversationUsageList extends StatelessWidget {
  const StorageConversationUsageList({
    required this.conversations,
    required this.onCleanRoom,
    this.isBusy = false,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final List<ConversationStorageUsage> conversations;
  final ValueChanged<ConversationStorageUsage> onCleanRoom;
  final bool isBusy;
  final String locale;

  String _t(String key) => L10nKeys.resolve(key, locale: locale);

  String _tp(String key, Map<String, String> params) =>
      L10nKeys.resolveParams(key, params, locale: locale);

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final minTarget = AppBreakpoints.isDesktopContext(context)
        ? AppSpacing.minDesktopTarget
        : AppSpacing.minTouchTarget;

    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                Icon(Icons.forum_outlined, size: 20, color: colors.primary),
                const SizedBox(width: AppSpacing.sm),
                Expanded(
                  child: Text(
                    _t(L10nStorageMessages.perRoomTitle),
                    style: theme.textTheme.titleMedium,
                  ),
                ),
              ],
            ),
            const SizedBox(height: AppSpacing.md),
            if (conversations.isEmpty)
              Text(
                _t(L10nStorageMessages.perRoomEmpty),
                style: theme.textTheme.bodyMedium?.copyWith(color: colors.onSurfaceVariant),
              )
            else
              Column(
                children: <Widget>[
                  for (var i = 0; i < conversations.length; i++) ...<Widget>[
                    if (i > 0) const Divider(height: AppSpacing.md),
                    _RoomRow(
                      item: conversations[i],
                      locale: locale,
                      cleanLabel: _t(L10nStorageMessages.perRoomCleanAction),
                      metaText: _tp(L10nStorageMessages.perRoomItemMeta, <String, String>{
                        'count': '${conversations[i].itemCount}',
                        'rec': formatFileSize(conversations[i].recoverableUnder14dBytes),
                        'local': formatFileSize(conversations[i].localOnlyOver14dBytes),
                      }),
                      minTarget: minTarget,
                      onClean: isBusy ? null : () => onCleanRoom(conversations[i]),
                    ),
                  ],
                ],
              ),
          ],
        ),
      ),
    );
  }
}

class _RoomRow extends StatelessWidget {
  const _RoomRow({
    required this.item,
    required this.locale,
    required this.cleanLabel,
    required this.metaText,
    required this.minTarget,
    required this.onClean,
  });

  final ConversationStorageUsage item;
  final String locale;
  final String cleanLabel;
  final String metaText;
  final double minTarget;
  final VoidCallback? onClean;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final cleanTitle = safeConversationTitle(
      title: item.title,
      isGroup: false,
      fallbackIfEmpty: locale == L10nKeys.localeEn ? 'Conversation' : 'Cuộc trò chuyện',
    );

    return Row(
      children: <Widget>[
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      cleanTitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.titleSmall,
                    ),
                  ),
                  const SizedBox(width: AppSpacing.sm),
                  Text(
                    formatFileSize(item.totalBytes),
                    style: theme.textTheme.labelMedium?.copyWith(
                      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                    ),
                  ),
                ],
              ),
              const SizedBox(height: AppSpacing.xs),
              Text(
                metaText,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: colors.onSurfaceVariant,
                  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
            ],
          ),
        ),
        const SizedBox(width: AppSpacing.sm),
        ConstrainedBox(
          constraints: BoxConstraints(minHeight: minTarget),
          child: OutlinedButton(
            key: Key('storage_clean_room_${item.conversationId}'),
            onPressed: onClean,
            child: Text(cleanLabel),
          ),
        ),
      ],
    );
  }
}
