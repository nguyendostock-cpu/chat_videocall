import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Hierarchical media/document attachment card rendered inside `MessageBubbleCard`.
class MessageMediaAttachmentCard extends StatelessWidget {
  const MessageMediaAttachmentCard({
    required this.message,
    required this.isMine,
    required this.isMediaExpired,
    required this.textColor,
    required this.onTap,
    super.key,
  });

  final MessageDto message;
  final bool isMine;
  final bool isMediaExpired;
  final Color textColor;
  final VoidCallback onTap;

  String _resolveLabel(MediaMetadataDto? media) {
    final name = media?.fileName.trim() ?? '';
    return name.isNotEmpty && !looksLikeRawUuid(name) ? name : 'Tệp đính kèm';
  }

  String? _resolveSubtitle(MediaMetadataDto? media, bool isImage) {
    if (isMediaExpired) return null;
    final sizeLabel = media != null && media.sizeBytes > 0 ? formatFileSize(media.sizeBytes) : null;
    if (!isImage) return sizeLabel;
    return sizeLabel != null ? '$sizeLabel · Xem ảnh' : 'Xem ảnh';
  }

  _AttachmentPalette _resolvePalette(ColorScheme colors, bool isImage) {
    if (isMediaExpired) {
      return _AttachmentPalette(
        cardBg: colors.errorContainer,
        borderColor: colors.error.withValues(alpha: 0.35),
        badgeBg: colors.error.withValues(alpha: 0.14),
        badgeFg: colors.onErrorContainer,
        titleColor: colors.onErrorContainer,
        icon: Icons.broken_image_outlined,
      );
    }
    return _AttachmentPalette(
      cardBg: isMine ? colors.surface.withValues(alpha: 0.38) : colors.surfaceContainerLow,
      borderColor: colors.outlineVariant.withValues(alpha: 0.8),
      badgeBg: isImage ? colors.primaryContainer : colors.secondaryContainer,
      badgeFg: isImage ? colors.onPrimaryContainer : colors.onSecondaryContainer,
      titleColor: textColor,
      icon: isImage ? Icons.image_outlined : Icons.description_outlined,
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    final media = message.media;
    final isImage = media?.mimeType.startsWith('image/') ?? false;
    final label =
        isMediaExpired ? L10nKeys.resolve(L10nKeys.errorMediaExpired) : _resolveLabel(media);
    final subtitle = _resolveSubtitle(media, isImage);
    final palette = _resolvePalette(colors, isImage);

    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Material(
        color: palette.cardBg,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(AppRadii.md),
          side: BorderSide(color: palette.borderColor),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                SizedBox(
                  width: 36,
                  height: 36,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: palette.badgeBg,
                      borderRadius: BorderRadius.circular(AppRadii.sm),
                    ),
                    child: Icon(palette.icon, size: 20, color: palette.badgeFg),
                  ),
                ),
                const SizedBox(width: AppSpacing.sm),
                Flexible(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(
                        label,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: textTheme.bodyMedium?.copyWith(
                          color: palette.titleColor,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      if (subtitle != null)
                        Text(
                          subtitle,
                          style: textTheme.labelSmall?.copyWith(
                            color: palette.titleColor.withValues(alpha: 0.78),
                            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                          ),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _AttachmentPalette {
  const _AttachmentPalette({
    required this.cardBg,
    required this.borderColor,
    required this.badgeBg,
    required this.badgeFg,
    required this.titleColor,
    required this.icon,
  });

  final Color cardBg;
  final Color borderColor;
  final Color badgeBg;
  final Color badgeFg;
  final Color titleColor;
  final IconData icon;
}
