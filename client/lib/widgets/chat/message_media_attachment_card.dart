import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/media_image_bubble.dart';
import 'package:flutter/material.dart';

/// Maps a MIME type to one of the 5 canonical attachment icons (image, video, audio, pdf, file).
IconData resolveMediaMimeIcon(String? mimeType) {
  final lower = mimeType?.trim().toLowerCase() ?? '';
  if (lower.startsWith('image/')) return Icons.image_outlined;
  if (lower.startsWith('video/')) return Icons.videocam_outlined;
  if (lower.startsWith('audio/')) return Icons.audiotrack_outlined;
  if (lower == 'application/pdf') return Icons.picture_as_pdf_outlined;
  return Icons.insert_drive_file_outlined;
}

/// Hierarchical media/document attachment card rendered inside `MessageBubbleCard`.
/// Delegates `image/*` attachments to [MediaImageBubble] for 0-CLS inline rendering.
class MessageMediaAttachmentCard extends StatelessWidget {
  const MessageMediaAttachmentCard({
    required this.message,
    required this.isMine,
    required this.isMediaExpired,
    required this.textColor,
    required this.onTap,
    this.localFilePath,
    this.thumbnailPath,
    this.transferProgress,
    this.isMediaFailed = false,
    this.isPendingSend = false,
    this.transferId,
    this.onCancelTransfer,
    this.onRequestThumbnail,
    super.key,
  });

  final MessageDto message;
  final bool isMine;
  final bool isMediaExpired;
  final Color textColor;
  final VoidCallback onTap;
  final String? localFilePath;
  final String? thumbnailPath;
  final MediaTransferProgressEvent? transferProgress;
  final bool isMediaFailed;
  final bool isPendingSend;
  final String? transferId;
  final VoidCallback? onCancelTransfer;
  final VoidCallback? onRequestThumbnail;

  String _resolveLabel(MediaMetadataDto? media, String locale) {
    final name = extractCleanFileName(media?.fileName ?? '');
    return name.isNotEmpty && !looksLikeRawUuid(name)
        ? name
        : L10nMediaMessages.resolve(L10nMediaMessages.bubbleDefaultFileName, locale: locale);
  }

  String? _resolveSubtitle(
    MediaMetadataDto? media,
    bool isTransferring,
    bool isDownloaded,
    String locale,
  ) {
    if (isMediaExpired) return null;
    final sizeLabel = media != null && media.sizeBytes > 0 ? formatFileSize(media.sizeBytes) : null;
    if (isTransferring) {
      final p = transferProgress!;
      final pct = p.totalBytes > 0 ? '${((p.transferredBytes / p.totalBytes) * 100).round()}%' : '';
      return [if (sizeLabel != null) sizeLabel, if (pct.isNotEmpty) pct].join(' · ');
    }
    if (isMediaFailed || transferProgress?.state == MediaTransferStateDto.failed) {
      return L10nMediaMessages.resolve(L10nMediaMessages.bubbleRetry, locale: locale);
    }
    if (isDownloaded) {
      final downloaded = L10nMediaMessages.resolve(
        L10nMediaMessages.bubbleDownloaded,
        locale: locale,
      );
      return sizeLabel != null ? '$sizeLabel · $downloaded' : downloaded;
    }
    return sizeLabel;
  }

  _AttachmentPalette _resolvePalette(ColorScheme colors, String? mimeType) {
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
    final isVisual = (mimeType?.toLowerCase().startsWith('image/') ?? false) ||
        (mimeType?.toLowerCase().startsWith('video/') ?? false);
    return _AttachmentPalette(
      cardBg: isMine ? colors.surface.withValues(alpha: 0.38) : colors.surfaceContainerLow,
      borderColor: colors.outlineVariant.withValues(alpha: 0.8),
      badgeBg: isVisual ? colors.primaryContainer : colors.secondaryContainer,
      badgeFg: isVisual ? colors.onPrimaryContainer : colors.onSecondaryContainer,
      titleColor: textColor,
      icon: resolveMediaMimeIcon(mimeType),
    );
  }

  @override
  Widget build(BuildContext context) {
    final media = message.media;
    final isImage = media?.mimeType.toLowerCase().startsWith('image/') ?? false;
    if (isImage && media != null) {
      return MediaImageBubble(
        media: media,
        isExpired: isMediaExpired,
        isFailed: isMediaFailed,
        isPendingSend: isPendingSend,
        transferId: transferId,
        localImagePath: localFilePath ?? thumbnailPath,
        transferProgress: transferProgress,
        onTap: onTap,
        onCancelTransfer: onCancelTransfer,
        onRequestThumbnail: onRequestThumbnail,
      );
    }

    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    final locale = resolveAppLocale(context);
    final isTransferring = transferProgress?.state == MediaTransferStateDto.inProgress;
    final showCancel = isTransferring || (isPendingSend && onCancelTransfer != null);
    final isDownloaded = localFilePath != null && localFilePath!.isNotEmpty && !isMediaExpired;
    final label = isMediaExpired
        ? L10nKeys.resolve(L10nKeys.errorMediaExpired, locale: locale)
        : _resolveLabel(media, locale);
    final subtitle = _resolveSubtitle(media, isTransferring, isDownloaded, locale);
    final palette = _resolvePalette(colors, media?.mimeType);
    final fraction = isTransferring && transferProgress!.totalBytes > 0
        ? (transferProgress!.transferredBytes / transferProgress!.totalBytes).clamp(0.0, 1.0)
        : null;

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
          onTap: isTransferring ? null : onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Row(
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
                          if (subtitle != null && subtitle.isNotEmpty)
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
                    if (showCancel && onCancelTransfer != null) ...<Widget>[
                      const SizedBox(width: AppSpacing.xs),
                      IconButton(
                        tooltip: L10nMediaMessages.resolve(
                          L10nMediaMessages.bubbleCancelTransfer,
                          locale: locale,
                        ),
                        visualDensity: VisualDensity.compact,
                        onPressed: onCancelTransfer,
                        icon: Icon(Icons.close, size: 18, color: palette.titleColor),
                      ),
                    ] else if (isDownloaded) ...<Widget>[
                      const SizedBox(width: AppSpacing.xs),
                      Icon(Icons.check_circle_outline, size: 18, color: colors.primary),
                    ],
                  ],
                ),
                if (isTransferring) ...<Widget>[
                  const SizedBox(height: 6),
                  LinearProgressIndicator(value: fraction, minHeight: 3),
                ],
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
