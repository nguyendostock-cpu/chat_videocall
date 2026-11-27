import 'dart:io';

import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:flutter/material.dart';

const double _kMaxImageBubbleWidth = 260.0;
const double _kFallbackAspectRatio = 4.0 / 3.0;

/// Zero-CLS inline image bubble implementing all 5 states: Placeholder, Uploading/Downloading
/// scrim with `%` & Cancel, Populated `Image.file`, Failed Retry, and Expired.
class MediaImageBubble extends StatefulWidget {
  const MediaImageBubble({
    required this.media,
    required this.isExpired,
    required this.isFailed,
    required this.onTap,
    this.localImagePath,
    this.transferProgress,
    this.isPendingSend = false,
    this.transferId,
    this.onCancelTransfer,
    this.onRequestThumbnail,
    super.key,
  });

  final MediaMetadataDto media;
  final bool isExpired;
  final bool isFailed;
  final String? localImagePath;
  final MediaTransferProgressEvent? transferProgress;
  final bool isPendingSend;
  final String? transferId;
  final VoidCallback onTap;
  final VoidCallback? onCancelTransfer;
  final VoidCallback? onRequestThumbnail;

  @override
  State<MediaImageBubble> createState() => _MediaImageBubbleState();
}

class _MediaImageBubbleState extends State<MediaImageBubble> {
  bool _thumbnailRequested = false;

  @override
  void initState() {
    super.initState();
    _maybeRequestThumbnail();
  }

  @override
  void didUpdateWidget(covariant MediaImageBubble oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.media.mediaId != widget.media.mediaId ||
        (oldWidget.localImagePath != null && widget.localImagePath == null)) {
      _thumbnailRequested = false;
    }
    _maybeRequestThumbnail();
  }

  void _maybeRequestThumbnail() {
    final isBusy = widget.transferProgress?.state == MediaTransferStateDto.inProgress;
    if (_thumbnailRequested ||
        widget.isExpired ||
        widget.isFailed ||
        widget.isPendingSend ||
        widget.media.mediaId.isEmpty ||
        widget.localImagePath != null ||
        isBusy ||
        widget.onRequestThumbnail == null) {
      return;
    }
    _thumbnailRequested = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.onRequestThumbnail?.call();
    });
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final cacheWidth =
        (_kMaxImageBubbleWidth * MediaQuery.devicePixelRatioOf(context)).round().clamp(144, 1440);
    final ratio = (widget.media.width > 0 && widget.media.height > 0)
        ? (widget.media.width / widget.media.height).clamp(0.6, 2.0)
        : _kFallbackAspectRatio;

    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: _kMaxImageBubbleWidth),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(AppRadii.md),
          child: AspectRatio(
            aspectRatio: ratio,
            child: _buildBody(context, colors, semantic, cacheWidth),
          ),
        ),
      ),
    );
  }

  Widget _buildBody(
    BuildContext context,
    ColorScheme colors,
    AppSemanticColors semantic,
    int cacheWidth,
  ) {
    final locale = resolveAppLocale(context);
    if (widget.isExpired) {
      return _buildStatus(
        context,
        bg: colors.errorContainer,
        fg: colors.onErrorContainer,
        icon: Icons.broken_image_outlined,
        label: L10nKeys.resolve(L10nKeys.errorMediaExpired, locale: locale),
        onTap: widget.onTap,
      );
    }
    if (widget.transferProgress?.state == MediaTransferStateDto.inProgress) {
      return _buildTransferOverlay(context, colors, semantic, cacheWidth, locale);
    }
    final localPath = widget.localImagePath;
    if (localPath != null && localPath.isNotEmpty) {
      return _wrapPendingCancel(
        context,
        semantic,
        locale,
        Material(
          color: colors.surfaceContainerHighest,
          child: InkWell(
            onTap: widget.onTap,
            child: Image.file(
              File(localPath),
              fit: BoxFit.cover,
              cacheWidth: cacheWidth,
              gaplessPlayback: true,
              errorBuilder: (_, __, ___) => _buildPlaceholder(context, colors, locale),
            ),
          ),
        ),
      );
    }
    if (widget.isFailed || widget.transferProgress?.state == MediaTransferStateDto.failed) {
      return _buildStatus(
        context,
        bg: colors.surfaceContainerHighest,
        fg: colors.error,
        icon: Icons.refresh,
        label: L10nMediaMessages.resolve(L10nMediaMessages.bubbleDownloadFailed, locale: locale),
        actionLabel: L10nMediaMessages.resolve(L10nMediaMessages.bubbleRetry, locale: locale),
        onTap: widget.onRequestThumbnail ?? widget.onTap,
      );
    }
    return _wrapPendingCancel(
      context,
      semantic,
      locale,
      _buildPlaceholder(context, colors, locale),
    );
  }

  Widget _wrapPendingCancel(
    BuildContext context,
    AppSemanticColors semantic,
    String locale,
    Widget child,
  ) {
    if (!widget.isPendingSend || widget.onCancelTransfer == null) {
      return child;
    }
    return Stack(
      fit: StackFit.expand,
      children: <Widget>[
        child,
        Positioned(
          top: 6,
          right: 6,
          child: DecoratedBox(
            decoration: BoxDecoration(color: semantic.callTileScrim, shape: BoxShape.circle),
            child: IconButton(
              tooltip: L10nMediaMessages.resolve(
                L10nMediaMessages.bubbleCancelTransfer,
                locale: locale,
              ),
              visualDensity: VisualDensity.compact,
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
              padding: EdgeInsets.zero,
              onPressed: widget.onCancelTransfer,
              color: semantic.onCallScrim,
              icon: const Icon(Icons.close, size: 18),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildTransferOverlay(
    BuildContext context,
    ColorScheme colors,
    AppSemanticColors semantic,
    int cacheWidth,
    String locale,
  ) {
    final p = widget.transferProgress!;
    final fraction = p.totalBytes > 0 ? (p.transferredBytes / p.totalBytes).clamp(0.0, 1.0) : null;
    final pct = fraction != null ? '${(fraction * 100).round()}%' : '...';
    final path = widget.localImagePath;
    return Stack(
      fit: StackFit.expand,
      children: <Widget>[
        if (path != null && path.isNotEmpty)
          Image.file(
            File(path),
            fit: BoxFit.cover,
            cacheWidth: cacheWidth,
            errorBuilder: (_, __, ___) => ColoredBox(color: colors.surfaceContainerHighest),
          )
        else
          ColoredBox(color: colors.surfaceContainerHighest),
        ColoredBox(
          color: semantic.callTileScrim,
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              Stack(
                alignment: Alignment.center,
                children: <Widget>[
                  SizedBox.square(
                    dimension: 52,
                    child: CircularProgressIndicator(
                      value: fraction,
                      strokeWidth: 3.5,
                      color: semantic.onCallScrim,
                      backgroundColor: semantic.onCallScrim.withValues(alpha: 0.24),
                    ),
                  ),
                  IconButton(
                    tooltip: L10nMediaMessages.resolve(
                      L10nMediaMessages.bubbleCancelTransfer,
                      locale: locale,
                    ),
                    onPressed: widget.onCancelTransfer,
                    color: semantic.onCallScrim,
                    icon: const Icon(Icons.close, size: 20),
                  ),
                ],
              ),
              const SizedBox(height: 6),
              Text(
                pct,
                style: Theme.of(context).textTheme.labelMedium?.copyWith(
                  color: semantic.onCallScrim,
                  fontWeight: FontWeight.w600,
                  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildPlaceholder(BuildContext context, ColorScheme colors, String locale) {
    final size = widget.media.sizeBytes > 0 ? ' · ${formatFileSize(widget.media.sizeBytes)}' : '';
    final tapLabel = L10nMediaMessages.resolve(L10nMediaMessages.bubbleTapToLoad, locale: locale);
    return _buildStatus(
      context,
      bg: colors.surfaceContainerHighest,
      fg: colors.onSurfaceVariant,
      icon: Icons.image_outlined,
      label: '$tapLabel$size',
      onTap: widget.onTap,
    );
  }

  Widget _buildStatus(
    BuildContext context, {
    required Color bg,
    required Color fg,
    required IconData icon,
    required String label,
    required VoidCallback onTap,
    String? actionLabel,
  }) {
    final style = Theme.of(context).textTheme.labelMedium?.copyWith(
      color: fg,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );
    return Material(
      color: bg,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.md),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              Icon(icon, size: 28, color: fg),
              const SizedBox(height: AppSpacing.xs),
              Text(
                label,
                textAlign: TextAlign.center,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: style,
              ),
              if (actionLabel != null)
                Text(actionLabel, style: style?.copyWith(fontWeight: FontWeight.w600)),
            ],
          ),
        ),
      ),
    );
  }
}
