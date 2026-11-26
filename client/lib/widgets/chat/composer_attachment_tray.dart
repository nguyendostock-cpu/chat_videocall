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
  ComposerAttachmentDraft.fromFile(this.file)
      : validation = validateAttachmentCandidate(file),
        preserveOriginalQuality = false;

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

/// Composer staging tray displaying selected attachment preview, validation, quality toggle,
/// and E2EE M1 transparency notice (zero system path disclosure, zero BackdropFilter).
class ComposerAttachmentTray extends StatelessWidget {
  const ComposerAttachmentTray({
    required this.attachment,
    required this.validation,
    required this.preserveOriginalQuality,
    required this.e2eeEnabled,
    required this.onPreserveOriginalChanged,
    required this.onRemove,
    this.isSending = false,
    super.key,
  });

  ComposerAttachmentTray.fromDraft({
    required ComposerAttachmentDraft draft,
    required this.e2eeEnabled,
    required this.onPreserveOriginalChanged,
    required this.onRemove,
    this.isSending = false,
    super.key,
  })  : attachment = draft.file,
        validation = draft.validation,
        preserveOriginalQuality = draft.preserveOriginalQuality;

  final PickedMediaFile attachment;
  final AttachmentValidationResult validation;
  final bool preserveOriginalQuality;
  final bool e2eeEnabled;
  final ValueChanged<bool> onPreserveOriginalChanged;
  final VoidCallback onRemove;
  final bool isSending;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final semantic = AppSemanticColors.of(context);
    final locale = resolveAppLocale(context);
    final cleanName = attachment.cleanFileName.isNotEmpty
        ? attachment.cleanFileName
        : L10nMediaMessages.resolve(L10nMediaMessages.bubbleDefaultFileName, locale: locale);

    return Padding(
      padding: const EdgeInsets.fromLTRB(AppSpacing.sm, AppSpacing.sm, AppSpacing.sm, 0),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: colors.surfaceContainerHigh,
          borderRadius: BorderRadius.circular(AppRadii.md),
          border: Border.all(color: validation.isValid ? colors.outlineVariant : colors.error),
        ),
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.sm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Row(
                children: <Widget>[
                  _buildThumbnail(colors),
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
                        if (attachment.sizeBytes > 0)
                          Text(
                            formatFileSize(attachment.sizeBytes),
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
                    onPressed: isSending ? null : onRemove,
                    icon: const Icon(Icons.close, size: 18),
                  ),
                ],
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
              if (!validation.isValid && validation.messageKey != null) ...<Widget>[
                const SizedBox(height: AppSpacing.xs),
                _buildNoticeChip(
                  context,
                  bg: colors.errorContainer,
                  fg: colors.onErrorContainer,
                  icon: Icons.error_outline,
                  message: L10nMediaMessages.resolve(validation.messageKey!, locale: locale),
                ),
              ],
              if (attachment.isImage && validation.isValid) ...<Widget>[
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
                      value: preserveOriginalQuality,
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

  Widget _buildThumbnail(ColorScheme colors) {
    if (attachment.isImage && validation.isValid) {
      return ClipRRect(
        borderRadius: BorderRadius.circular(AppRadii.sm),
        child: Image.file(
          File(attachment.path),
          width: 48,
          height: 48,
          fit: BoxFit.cover,
          cacheWidth: 144,
          errorBuilder: (_, __, ___) => _buildMimeBadge(colors),
        ),
      );
    }
    return _buildMimeBadge(colors);
  }

  Widget _buildMimeBadge(ColorScheme colors) {
    final bg = validation.isValid ? colors.primaryContainer : colors.errorContainer;
    final fg = validation.isValid ? colors.onPrimaryContainer : colors.onErrorContainer;
    final icon = validation.isValid ? resolveMediaMimeIcon(attachment.mimeType) : Icons.block;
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
