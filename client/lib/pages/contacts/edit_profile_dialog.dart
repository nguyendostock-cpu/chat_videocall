import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/avatar_picker_section.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Dialog for updating the current user's display name and optional avatar via native image picker.
class EditProfileDialog extends StatefulWidget {
  const EditProfileDialog({
    required this.initialDisplayName,
    this.initialAvatarPath,
    this.pickAvatarOverride,
    this.mediaPickerBridge,
    super.key,
  });

  final String initialDisplayName;
  final String? initialAvatarPath;
  final AvatarPickerOverride? pickAvatarOverride;
  final MediaPickerBridge? mediaPickerBridge;

  @override
  State<EditProfileDialog> createState() => _EditProfileDialogState();
}

class _EditProfileDialogState extends State<EditProfileDialog> {
  late final TextEditingController _nameController;
  MediaPickerBridge? _resolvedBridge;
  PickedMediaFile? _selectedAvatar;
  bool _saved = false;

  @override
  void initState() {
    super.initState();
    _nameController = TextEditingController(text: widget.initialDisplayName);
    final initial = widget.initialAvatarPath?.trim();
    if (initial != null && initial.isNotEmpty) {
      _selectedAvatar = PickedMediaFile.fromLocalPath(initial);
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_resolvedBridge != null) return;
    if (widget.mediaPickerBridge != null) {
      _resolvedBridge = widget.mediaPickerBridge;
      return;
    }
    try {
      _resolvedBridge =
          ProviderScope.containerOf(context, listen: false).read(mediaPickerBridgeProvider);
    } on Object {
      _resolvedBridge = null;
    }
  }

  @override
  void dispose() {
    if (!_saved && (_selectedAvatar?.isStaging ?? false)) {
      unawaited((_resolvedBridge ?? MediaPickerBridge()).cleanupStagingFile(_selectedAvatar!.path));
    }
    _nameController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final locale = resolveAppLocale(context);
    return AlertDialog(
      title: Text(L10nMediaMessages.resolve(L10nMediaMessages.profileDialogTitle, locale: locale)),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            AvatarPickerSection(
              displayName: _nameController.text.trim().isNotEmpty
                  ? _nameController.text.trim()
                  : widget.initialDisplayName,
              initialAvatarPath: widget.initialAvatarPath,
              pickAvatarOverride: widget.pickAvatarOverride,
              mediaPickerBridge: widget.mediaPickerBridge,
              onAvatarChanged: (file) => setState(() => _selectedAvatar = file),
            ),
            const SizedBox(height: AppSpacing.md),
            TextField(
              controller: _nameController,
              decoration: InputDecoration(
                labelText: L10nMediaMessages.resolve(
                  L10nMediaMessages.profileDisplayNameLabel,
                  locale: locale,
                ),
              ),
              onChanged: (_) => setState(() {}),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(L10nMediaMessages.resolve(L10nMediaMessages.dialogCancel, locale: locale)),
        ),
        FilledButton(
          onPressed: () {
            _saved = true;
            final name = _nameController.text.trim();
            final avatarPath = _selectedAvatar?.path.trim() ?? '';
            Navigator.of(context).pop(
              (
                displayName: name.isNotEmpty ? name : null,
                avatarPath: avatarPath.isNotEmpty ? avatarPath : null,
              ),
            );
          },
          child: Text(L10nMediaMessages.resolve(L10nMediaMessages.dialogSave, locale: locale)),
        ),
      ],
    );
  }
}
