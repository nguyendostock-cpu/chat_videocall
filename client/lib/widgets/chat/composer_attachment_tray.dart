import 'dart:async';
import 'dart:io';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/message_media_attachment_card.dart';
import 'package:flutter/material.dart';

/// Immutable composer staging draft pairing a picked file with validation & quality state.
class ComposerAttachmentDraft {
  ComposerAttachmentDraft.fromFile(this.file, {this.preserveOriginalQuality = false})
      : validation = validateAttachmentCandidate(file);

  const ComposerAttachmentDraft._({
    required this.file,
    required this.validation,
    required this.preserveOriginalQuality,
  });

  final PickedMediaFile file;
  final AttachmentValidationResult validation;
  final bool preserveOriginalQuality;

  bool get canSend => validation.isValid;

  ComposerAttachmentDraft withPreserveOriginal(bool value) =>
      ComposerAttachmentDraft._(file: file, validation: validation, preserveOriginalQuality: value);

  void cleanupStagingIfNeeded(MediaPickerBridge bridge) {
    if (file.isStaging) unawaited(bridge.cleanupStagingFile(file.path));
  }

  Future<bool> dispatchSend({
    required Future<bool> Function(String, {String? caption, bool preserveOriginalQuality}) send,
    required MediaPickerBridge bridge,
    required String rawCaption,
  }) async {
    final trimmed = rawCaption.trim();
    final sent = await send(
      file.path,
      caption: trimmed.isEmpty ? null : trimmed,
      preserveOriginalQuality: preserveOriginalQuality,
    );
    if (sent) {
      cleanupStagingIfNeeded(bridge);
    }
    return sent;
  }
}

/// Composer staging tray supporting 1..5 staged attachments with total size (`tabularFigures`),
/// per-item validation & removal (`×`), quality toggle, and E2EE notice (zero path disclosure).
class ComposerAttachmentTray extends StatelessWidget {
  ComposerAttachmentTray({
    required PickedMediaFile attachment,
    required AttachmentValidationResult validation,
    required bool preserveOriginalQuality,
    required this.e2eeEnabled,
    required this.onPreserveOriginalChanged,
    required VoidCallback onRemove,
    this.isSending = false,
    super.key,
  })  : drafts = <ComposerAttachmentDraft>[
          ComposerAttachmentDraft._(
            file: attachment,
            validation: validation,
            preserveOriginalQuality: preserveOriginalQuality,
          ),
        ],
        onRemoveAt = ((_) => onRemove());

  ComposerAttachmentTray.fromDraft({
    required ComposerAttachmentDraft draft,
    required this.e2eeEnabled,
    required this.onPreserveOriginalChanged,
    required VoidCallback onRemove,
    this.isSending = false,
    super.key,
  })  : drafts = <ComposerAttachmentDraft>[draft],
        onRemoveAt = ((_) => onRemove());

  const ComposerAttachmentTray.fromDrafts({
    required this.drafts,
    required this.e2eeEnabled,
    required this.onPreserveOriginalChanged,
    required this.onRemoveAt,
    this.isSending = false,
    super.key,
  });

  final List<ComposerAttachmentDraft> drafts;
  final bool e2eeEnabled;
  final ValueChanged<bool> onPreserveOriginalChanged;
  final ValueChanged<int> onRemoveAt;
  final bool isSending;

  int get _totalBytes => drafts.fold<int>(0, (sum, item) => sum + item.file.sizeBytes);
  bool get _allValid => drafts.isNotEmpty && drafts.every((d) => d.validation.isValid);
  bool get _hasValidImage => drafts.any((d) => d.file.isImage && d.validation.isValid);
  bool get _preserveOriginal =>
      drafts.any((d) => d.file.isImage && d.validation.isValid && d.preserveOriginalQuality);

  @override
  Widget build(BuildContext context) {
    if (drafts.isEmpty) return const SizedBox.shrink();
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final semantic = AppSemanticColors.of(context);
    final locale = resolveAppLocale(context);

    return Padding(
      padding: const EdgeInsets.fromLTRB(AppSpacing.sm, AppSpacing.sm, AppSpacing.sm, 0),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: colors.surfaceContainerHigh,
          borderRadius: BorderRadius.circular(AppRadii.md),
          border: Border.all(color: _allValid ? colors.outlineVariant : colors.error),
        ),
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.sm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              if (drafts.length > 1) _buildBatchSummaryHeader(theme, colors, locale),
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 220),
                child: SingleChildScrollView(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      for (var i = 0; i < drafts.length; i++) ...<Widget>[
                        if (i > 0) const SizedBox(height: AppSpacing.xs),
                        _buildItemRow(context, theme, colors, locale, drafts[i], i),
                      ],
                    ],
                  ),
                ),
              ),
              if (isSending) ...<Widget>[
                const SizedBox(height: AppSpacing.xs),
                const LinearProgressIndicator(minHeight: 2),
                const SizedBox(height: AppSpacing.xs),
                Text(
                  L10nMediaMessages.resolve(L10nMediaMessages.stagingUploading, locale: locale),
                  style: theme.textTheme.labelSmall?.copyWith(color: colors.onSurfaceVariant),
                ),
              ],
              if (_hasValidImage) ...<Widget>[
                const SizedBox(height: AppSpacing.xs),
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        L10nMediaMessages.resolve(
                          L10nMediaMessages.stagingOriginalQuality,
                          locale: locale,
                        ),
                        style: theme.textTheme.labelMedium,
                      ),
                    ),
                    Switch.adaptive(
                      value: _preserveOriginal,
                      onChanged: isSending ? null : onPreserveOriginalChanged,
                    ),
                  ],
                ),
              ],
              if (e2eeEnabled) ...<Widget>[
                const SizedBox(height: AppSpacing.xs),
                _buildNoticeChip(
                  context,
                  bg: semantic.e2eeWarningContainer,
                  fg: semantic.onE2eeWarningContainer,
                  icon: Icons.lock_outline,
                  message: L10nMediaMessages.resolve(
                    L10nMediaMessages.stagingE2eeM1Note,
                    locale: locale,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildBatchSummaryHeader(ThemeData theme, ColorScheme colors, String locale) {
    final unit = L10nMediaMessages.resolve(L10nMediaMessages.stagingFilesUnit, locale: locale);
    final totalLabel =
        L10nMediaMessages.resolve(L10nMediaMessages.stagingTotalSizeLabel, locale: locale);
    final sizeText = _totalBytes > 0 ? ' · $totalLabel: ${formatFileSize(_totalBytes)}' : '';
    return Padding(
      padding: const EdgeInsets.only(bottom: AppSpacing.xs),
      child: Text(
        '${drafts.length}/$kMaxBatchAttachmentCount $unit$sizeText',
        style: theme.textTheme.labelSmall?.copyWith(
          color: colors.onSurfaceVariant,
          fontWeight: FontWeight.w600,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
    );
  }

  Widget _buildItemRow(
    BuildContext context,
    ThemeData theme,
    ColorScheme colors,
    String locale,
    ComposerAttachmentDraft item,
    int index,
  ) {
    final cleanName = item.file.cleanFileName.isNotEmpty
        ? item.file.cleanFileName
        : L10nMediaMessages.resolve(L10nMediaMessages.bubbleDefaultFileName, locale: locale);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        Row(
          children: <Widget>[
            _buildThumbnail(colors, item),
            const SizedBox(width: AppSpacing.md),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Text(
                    cleanName,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                  ),
                  if (item.file.sizeBytes > 0)
                    Text(
                      formatFileSize(item.file.sizeBytes),
                      style: theme.textTheme.labelSmall?.copyWith(
                        color: colors.onSurfaceVariant,
                        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                      ),
                    ),
                ],
              ),
            ),
            IconButton(
              tooltip: L10nMediaMessages.resolve(
                L10nMediaMessages.stagingRemoveTooltip,
                locale: locale,
              ),
              onPressed: isSending ? null : () => onRemoveAt(index),
              icon: const Icon(Icons.close, size: 18),
            ),
          ],
        ),
        if (!item.validation.isValid && item.validation.messageKey != null) ...<Widget>[
          const SizedBox(height: AppSpacing.xs),
          _buildNoticeChip(
            context,
            bg: colors.errorContainer,
            fg: colors.onErrorContainer,
            icon: Icons.error_outline,
            message: L10nMediaMessages.resolve(item.validation.messageKey!, locale: locale),
          ),
        ],
      ],
    );
  }

  Widget _buildThumbnail(ColorScheme colors, ComposerAttachmentDraft item) {
    if (item.file.isImage && item.validation.isValid) {
      return ClipRRect(
        borderRadius: BorderRadius.circular(AppRadii.sm),
        child: Image.file(
          File(item.file.path),
          width: 48,
          height: 48,
          fit: BoxFit.cover,
          cacheWidth: 144,
          errorBuilder: (_, __, ___) => _buildMimeBadge(colors, item),
        ),
      );
    }
    return _buildMimeBadge(colors, item);
  }

  Widget _buildMimeBadge(ColorScheme colors, ComposerAttachmentDraft item) {
    final bg = item.validation.isValid ? colors.primaryContainer : colors.errorContainer;
    final fg = item.validation.isValid ? colors.onPrimaryContainer : colors.onErrorContainer;
    final icon = item.validation.isValid ? resolveMediaMimeIcon(item.file.mimeType) : Icons.block;
    return SizedBox(
      width: 48,
      height: 48,
      child: DecoratedBox(
        decoration: BoxDecoration(color: bg, borderRadius: BorderRadius.circular(AppRadii.sm)),
        child: Icon(icon, size: 22, color: fg),
      ),
    );
  }

  Widget _buildNoticeChip(
    BuildContext context, {
    required Color bg,
    required Color fg,
    required IconData icon,
    required String message,
  }) {
    return DecoratedBox(
      decoration: BoxDecoration(color: bg, borderRadius: BorderRadius.circular(AppRadii.sm)),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: 6),
        child: Row(
          children: <Widget>[
            Icon(icon, size: 15, color: fg),
            const SizedBox(width: 6),
            Expanded(
              child: Text(
                message,
                style: Theme.of(context).textTheme.labelSmall?.copyWith(color: fg),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
