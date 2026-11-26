import 'dart:async';
import 'dart:io';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Full-screen high-contrast image lightbox with pinch-to-zoom (`1.0..4.0`) and native
/// Save / Share / Open-externally actions. Never discloses local filesystem paths.
class MediaLightboxPage extends ConsumerStatefulWidget {
  const MediaLightboxPage({
    required this.localFilePath,
    required this.fileName,
    this.mimeType,
    this.caption,
    this.bridge,
    super.key,
  });

  final String localFilePath;
  final String fileName;
  final String? mimeType;
  final String? caption;
  final MediaPickerBridge? bridge;

  @override
  ConsumerState<MediaLightboxPage> createState() => _MediaLightboxPageState();
}

class _MediaLightboxPageState extends ConsumerState<MediaLightboxPage> {
  bool _busy = false;

  String _resolveCleanFileName(String locale) {
    final cleaned = extractCleanFileName(widget.fileName);
    return cleaned.isNotEmpty
        ? cleaned
        : L10nMediaMessages.resolve(L10nMediaMessages.bubbleDefaultFileName, locale: locale);
  }

  MediaPickerBridge get _effectiveBridge => widget.bridge ?? ref.read(mediaPickerBridgeProvider);

  Future<void> _saveFile() async {
    if (_busy) return;
    final locale = resolveAppLocale(context);
    final fileName = _resolveCleanFileName(locale);
    setState(() => _busy = true);
    try {
      final saved = await _effectiveBridge.saveAsFile(
        sourcePath: widget.localFilePath,
        suggestedFileName: fileName,
        mimeType: widget.mimeType,
      );
      if (!mounted || saved == null) return;
      _showFeedback(L10nMediaMessages.resolve(L10nMediaMessages.lightboxSaved, locale: locale));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _shareFile() async {
    if (_busy) return;
    final locale = resolveAppLocale(context);
    final fileName = _resolveCleanFileName(locale);
    setState(() => _busy = true);
    try {
      final ok = await _effectiveBridge.shareFile(
        path: widget.localFilePath,
        mimeType: widget.mimeType,
        title: fileName,
      );
      if (!mounted || ok) return;
      _showFeedback(
        L10nMediaMessages.resolve(L10nMediaMessages.lightboxActionFailed, locale: locale),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _openExternal() async {
    if (_busy) return;
    final locale = resolveAppLocale(context);
    setState(() => _busy = true);
    try {
      final ok = await _effectiveBridge.openWithSystemApp(
        path: widget.localFilePath,
        mimeType: widget.mimeType,
      );
      if (!mounted || ok) return;
      _showFeedback(
        L10nMediaMessages.resolve(L10nMediaMessages.lightboxActionFailed, locale: locale),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _showFeedback(String message) {
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(message)));
  }

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final locale = resolveAppLocale(context);
    final cleanFileName = _resolveCleanFileName(locale);
    final caption = widget.caption?.trim();

    return Scaffold(
      backgroundColor: semantic.callStageSurface,
      appBar: AppBar(
        backgroundColor: semantic.callTileScrim,
        foregroundColor: semantic.onCallScrim,
        title: Text(cleanFileName, maxLines: 1, overflow: TextOverflow.ellipsis),
      ),
      body: Column(
        children: <Widget>[
          Expanded(
            child: Center(
              child: InteractiveViewer(
                minScale: 1.0,
                maxScale: 4.0,
                child: Image.file(
                  File(widget.localFilePath),
                  fit: BoxFit.contain,
                  errorBuilder: (_, __, ___) => Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Icon(Icons.broken_image_outlined, size: 48, color: semantic.onCallScrim),
                      const SizedBox(height: AppSpacing.sm),
                      Text(
                        L10nMediaMessages.resolve(
                          L10nMediaMessages.bubbleDownloadFailed,
                          locale: locale,
                        ),
                        style: Theme.of(
                          context,
                        ).textTheme.bodyMedium?.copyWith(color: semantic.onCallScrim),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          if (caption != null && caption.isNotEmpty)
            ColoredBox(
              color: semantic.callTileScrim,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(
                  AppSpacing.lg,
                  AppSpacing.sm,
                  AppSpacing.lg,
                  AppSpacing.sm,
                ),
                child: Text(
                  caption,
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(
                    context,
                  ).textTheme.bodyMedium?.copyWith(color: semantic.onCallScrim),
                ),
              ),
            ),
        ],
      ),
      bottomNavigationBar: ColoredBox(
        color: semantic.callTileScrim,
        child: SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppSpacing.md,
              vertical: AppSpacing.sm,
            ),
            child: SizedBox(
              width: double.infinity,
              child: Wrap(
                alignment: WrapAlignment.spaceEvenly,
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: AppSpacing.xs,
                runSpacing: AppSpacing.xs,
                children: <Widget>[
                  _LightboxActionButton(
                    icon: Icons.download_outlined,
                    label: L10nMediaMessages.resolve(L10nMediaMessages.actionSave, locale: locale),
                    foregroundColor: semantic.onCallScrim,
                    onPressed: _busy ? null : () => unawaited(_saveFile()),
                  ),
                  _LightboxActionButton(
                    icon: Icons.share_outlined,
                    label: L10nMediaMessages.resolve(L10nMediaMessages.actionShare, locale: locale),
                    foregroundColor: semantic.onCallScrim,
                    onPressed: _busy ? null : () => unawaited(_shareFile()),
                  ),
                  _LightboxActionButton(
                    icon: Icons.open_in_new,
                    label: L10nMediaMessages.resolve(
                      L10nMediaMessages.actionOpenExternal,
                      locale: locale,
                    ),
                    foregroundColor: semantic.onCallScrim,
                    onPressed: _busy ? null : () => unawaited(_openExternal()),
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

class _LightboxActionButton extends StatelessWidget {
  const _LightboxActionButton({
    required this.icon,
    required this.label,
    required this.foregroundColor,
    required this.onPressed,
  });

  final IconData icon;
  final String label;
  final Color foregroundColor;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    return TextButton.icon(
      style: TextButton.styleFrom(
        foregroundColor: foregroundColor,
        minimumSize: const Size(AppSpacing.minTouchTarget, AppSpacing.minTouchTarget),
      ),
      onPressed: onPressed,
      icon: Icon(icon, size: 20),
      label: Text(label),
    );
  }
}
