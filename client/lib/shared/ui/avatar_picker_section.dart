import 'dart:async';
import 'dart:io';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

typedef AvatarPickerOverride = Future<PickedMediaFile?> Function();

/// Resolves an explicit [MediaPickerBridge] or reads [mediaPickerBridgeProvider] safely.
MediaPickerBridge resolveAvatarMediaBridge(BuildContext context, MediaPickerBridge? explicit) {
  if (explicit != null) return explicit;
  try {
    return ProviderScope.containerOf(context, listen: false).read(mediaPickerBridgeProvider);
  } on Object {
    return MediaPickerBridge();
  }
}

/// Shared avatar picker section (`AppAvatar(radius: 36)` + Choose photo + Remove photo) enforcing
/// `<= 5 MiB` JPEG/PNG/WebP and rejecting GIF, video, and executables without exposing raw paths.
class AvatarPickerSection extends StatefulWidget {
  const AvatarPickerSection({
    required this.displayName,
    required this.onAvatarChanged,
    this.isGroup = false,
    this.initialAvatarPath,
    this.pickAvatarOverride,
    this.mediaPickerBridge,
    super.key,
  });

  final String displayName;
  final ValueChanged<PickedMediaFile?> onAvatarChanged;
  final bool isGroup;
  final String? initialAvatarPath;
  final AvatarPickerOverride? pickAvatarOverride;
  final MediaPickerBridge? mediaPickerBridge;

  @override
  State<AvatarPickerSection> createState() => _AvatarPickerSectionState();
}

class _AvatarPickerSectionState extends State<AvatarPickerSection> {
  PickedMediaFile? _selected;
  String? _errorKey;
  bool _isPicking = false;

  @override
  void initState() {
    super.initState();
    final initial = widget.initialAvatarPath?.trim();
    if (initial != null && initial.isNotEmpty) _selected = PickedMediaFile.fromLocalPath(initial);
  }

  Future<void> _pickAvatar() async {
    if (_isPicking) return;
    setState(() {
      _isPicking = true;
      _errorKey = null;
    });
    final bridge = resolveAvatarMediaBridge(context, widget.mediaPickerBridge);
    try {
      final picked = widget.pickAvatarOverride != null
          ? await widget.pickAvatarOverride!()
          : await bridge.pickVisualMedia(maxBytes: kMaxAvatarBytes, allowVideo: false);
      if (!mounted) return;
      if (picked == null) {
        setState(() => _isPicking = false);
        return;
      }
      final validation = validateAvatarCandidate(picked);
      if (!validation.isValid) {
        if (picked.isStaging) unawaited(bridge.cleanupStagingFile(picked.path));
        setState(() {
          _isPicking = false;
          _errorKey = validation.messageKey ?? L10nMediaMessages.avatarErrorFormat;
        });
        return;
      }
      final prev = _selected;
      if (prev != null && prev.isStaging && prev.path != picked.path) {
        unawaited(bridge.cleanupStagingFile(prev.path));
      }
      setState(() {
        _isPicking = false;
        _selected = picked;
        _errorKey = null;
      });
      widget.onAvatarChanged(picked);
    } on MediaPickerException catch (error) {
      if (!mounted) return;
      setState(() {
        _isPicking = false;
        _errorKey = error.code == MediaPickerErrorCode.payloadTooLarge
            ? L10nMediaMessages.avatarErrorTooLarge
            : error.messageKey;
      });
    }
  }

  void _removeAvatar() {
    final prev = _selected;
    if (prev == null) return;
    if (prev.isStaging) {
      final bridge = resolveAvatarMediaBridge(context, widget.mediaPickerBridge);
      unawaited(bridge.cleanupStagingFile(prev.path));
    }
    setState(() {
      _selected = null;
      _errorKey = null;
    });
    widget.onAvatarChanged(null);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final locale = resolveAppLocale(context);
    final selected = _selected;

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        SizedBox(
          width: 72,
          height: 72,
          child: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              AppAvatar(displayName: widget.displayName, radius: 36, isGroup: widget.isGroup),
              if (selected != null)
                ClipOval(
                  child: Image.file(
                    File(selected.path),
                    width: 72,
                    height: 72,
                    fit: BoxFit.cover,
                    cacheWidth: 144,
                    errorBuilder: (_, __, ___) => const SizedBox.shrink(),
                  ),
                ),
            ],
          ),
        ),
        const SizedBox(height: AppSpacing.sm),
        Wrap(
          spacing: AppSpacing.sm,
          runSpacing: AppSpacing.xs,
          alignment: WrapAlignment.center,
          children: <Widget>[
            FilledButton.tonalIcon(
              onPressed: _isPicking ? null : () => unawaited(_pickAvatar()),
              icon: const Icon(Icons.photo_library_outlined, size: 18),
              label: Text(
                L10nMediaMessages.resolve(L10nMediaMessages.avatarChoosePhoto, locale: locale),
              ),
            ),
            TextButton.icon(
              onPressed: (selected != null && !_isPicking) ? _removeAvatar : null,
              icon: const Icon(Icons.delete_outline, size: 18),
              label: Text(
                L10nMediaMessages.resolve(L10nMediaMessages.avatarRemovePhoto, locale: locale),
              ),
            ),
          ],
        ),
        const SizedBox(height: AppSpacing.xs),
        Text(
          L10nMediaMessages.resolve(L10nMediaMessages.avatarLimitNote, locale: locale),
          textAlign: TextAlign.center,
          style: theme.textTheme.labelSmall?.copyWith(color: colors.onSurfaceVariant),
        ),
        if (_errorKey != null) ...<Widget>[
          const SizedBox(height: AppSpacing.xs),
          DecoratedBox(
            decoration: BoxDecoration(
              color: colors.errorContainer,
              borderRadius: BorderRadius.circular(AppRadii.sm),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: 6),
              child: Text(
                L10nMediaMessages.resolve(_errorKey!, locale: locale),
                style: theme.textTheme.labelSmall?.copyWith(color: colors.onErrorContainer),
              ),
            ),
          ),
        ],
      ],
    );
  }
}
