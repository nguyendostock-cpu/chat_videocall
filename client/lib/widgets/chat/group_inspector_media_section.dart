import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_section_header.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/message_media_attachment_card.dart';
import 'package:flutter/material.dart';

/// Returns `true` when [msg] is an active, non-revoked, non-desynced media attachment.
bool isActiveMediaMessage(
  MessageDto msg, {
  Set<String> desyncMessageIds = const <String>{},
}) {
  final effectiveMediaId = msg.mediaId ?? msg.media?.mediaId;
  if (effectiveMediaId == null || effectiveMediaId.isEmpty) return false;
  if (msg.revokedAtMs != null) return false;
  if (msg.sendStatus == 'E2EE_DESYNC' || msg.sendStatus == 'DECRYPTION_DESYNC') {
    return false;
  }
  if (desyncMessageIds.isNotEmpty) {
    if (msg.serverMsgId != null && desyncMessageIds.contains(msg.serverMsgId)) return false;
    if (msg.clientMsgId != null && desyncMessageIds.contains(msg.clientMsgId)) return false;
    if (desyncMessageIds.contains('${msg.localRowId}')) return false;
  }
  return true;
}

/// Recent media and file list rendered inside `GroupInspectorPanel` and `GroupDetailsPage`
/// with 5 MIME icons and tap callback, never leaking raw UUIDs or filesystem paths.
class GroupInspectorMediaSection extends StatelessWidget {
  const GroupInspectorMediaSection({
    required this.mediaItems,
    this.desyncMessageIds = const <String>{},
    this.onTapMedia,
    super.key,
  });

  final List<MessageDto> mediaItems;
  final Set<String> desyncMessageIds;
  final ValueChanged<MessageDto>? onTapMedia;

  String _safeFileLabel(MessageDto item, String locale) {
    final name = extractCleanFileName(item.media?.fileName ?? '');
    return (name.isEmpty || looksLikeRawUuid(name))
        ? L10nMediaMessages.resolve(L10nMediaMessages.bubbleDefaultFileName, locale: locale)
        : name;
  }

  String _resolveMediaTypeLabel(String? mimeType, String locale) {
    final lower = mimeType?.trim().toLowerCase() ?? '';
    final key = lower.startsWith('image/')
        ? L10nMediaMessages.inspectorTypeImage
        : lower.startsWith('video/')
            ? L10nMediaMessages.inspectorTypeVideo
            : lower.startsWith('audio/')
                ? L10nMediaMessages.inspectorTypeAudio
                : lower == 'application/pdf'
                    ? L10nMediaMessages.inspectorTypeDocument
                    : L10nMediaMessages.inspectorTypeFile;
    return L10nMediaMessages.resolve(key, locale: locale);
  }

  String _resolveMetaSubtitle(MessageDto item, String locale) {
    final parts = <String>[_resolveMediaTypeLabel(item.media?.mimeType, locale)];
    final sizeBytes = item.media?.sizeBytes ?? 0;
    if (sizeBytes > 0) parts.add(formatFileSize(sizeBytes));
    final clockTime = formatMessageClockTime(item.createdAtMs);
    if (clockTime.isNotEmpty) parts.add(clockTime);
    return parts.join(' · ');
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final locale = resolveAppLocale(context);
    final visibleItems = mediaItems
        .where((m) => isActiveMediaMessage(m, desyncMessageIds: desyncMessageIds))
        .toList();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        AppSectionHeader(
          icon: Icons.photo_library_outlined,
          title: L10nMediaMessages.resolve(L10nMediaMessages.inspectorSectionTitle, locale: locale),
        ),
        const SizedBox(height: AppSpacing.xs),
        if (visibleItems.isEmpty)
          AppEmptyState(
            compact: true,
            icon: Icons.photo_library_outlined,
            title: L10nMediaMessages.resolve(L10nMediaMessages.inspectorEmptyTitle, locale: locale),
          )
        else
          Card(
            margin: EdgeInsets.zero,
            clipBehavior: Clip.antiAlias,
            child: Column(
              children: <Widget>[
                for (var i = 0; i < visibleItems.take(8).length; i++) ...<Widget>[
                  if (i > 0) const Divider(height: 1),
                  _buildMediaTile(colors, visibleItems[i], locale),
                ],
              ],
            ),
          ),
      ],
    );
  }

  Widget _buildMediaTile(ColorScheme colors, MessageDto item, String locale) {
    final mime = item.media?.mimeType;
    final isImage = mime?.toLowerCase().startsWith('image/') ?? false;
    return ListTile(
      dense: true,
      contentPadding: const EdgeInsets.symmetric(horizontal: AppSpacing.md),
      leading: SizedBox(
        width: 32,
        height: 32,
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: isImage ? colors.primaryContainer : colors.secondaryContainer,
            borderRadius: BorderRadius.circular(AppRadii.sm),
          ),
          child: Icon(
            resolveMediaMimeIcon(mime),
            size: 18,
            color: isImage ? colors.onPrimaryContainer : colors.onSecondaryContainer,
          ),
        ),
      ),
      title: Text(_safeFileLabel(item, locale), maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Text(
        _resolveMetaSubtitle(item, locale),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: const TextStyle(fontFeatures: <FontFeature>[FontFeature.tabularFigures()]),
      ),
      trailing: onTapMedia != null ? const Icon(Icons.chevron_right, size: 18) : null,
      onTap: onTapMedia != null ? () => onTapMedia!(item) : null,
    );
  }
}
