import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_section_header.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/message_media_attachment_card.dart';
import 'package:flutter/material.dart';

/// Recent media and file list rendered inside `GroupInspectorPanel` with 5 MIME icons and
/// tap callback, never leaking raw UUIDs or filesystem paths.
class GroupInspectorMediaSection extends StatelessWidget {
  const GroupInspectorMediaSection({required this.mediaItems, this.onTapMedia, super.key});

  final List<MessageDto> mediaItems;
  final ValueChanged<MessageDto>? onTapMedia;

  String _safeFileLabel(MessageDto item) {
    final name = extractCleanFileName(item.media?.fileName ?? '');
    return (name.isEmpty || looksLikeRawUuid(name)) ? 'Tệp đính kèm' : name;
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        const AppSectionHeader(icon: Icons.photo_library_outlined, title: 'Media & tệp gần đây'),
        const SizedBox(height: AppSpacing.xs),
        if (mediaItems.isEmpty)
          const AppEmptyState(
            compact: true,
            icon: Icons.photo_library_outlined,
            title: 'Chưa có ảnh hoặc tệp nào.',
          )
        else
          Card(
            margin: EdgeInsets.zero,
            clipBehavior: Clip.antiAlias,
            child: Column(
              children: <Widget>[
                for (var i = 0; i < mediaItems.take(8).length; i++) ...<Widget>[
                  if (i > 0) const Divider(height: 1),
                  _buildMediaTile(colors, mediaItems[i]),
                ],
              ],
            ),
          ),
      ],
    );
  }

  Widget _buildMediaTile(ColorScheme colors, MessageDto item) {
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
      title: Text(_safeFileLabel(item), maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: item.media != null && item.media!.sizeBytes > 0
          ? Text(
              formatFileSize(item.media!.sizeBytes),
              style: const TextStyle(fontFeatures: <FontFeature>[FontFeature.tabularFigures()]),
            )
          : null,
      trailing: onTapMedia != null ? const Icon(Icons.chevron_right, size: 18) : null,
      onTap: onTapMedia != null ? () => onTapMedia!(item) : null,
    );
  }
}
