import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/avatar_picker_section.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/user_picker_sheet.dart';
import 'package:flutter/material.dart';

export 'package:chat_client/shared/ui/avatar_picker_section.dart'
    show AvatarPickerOverride, AvatarPickerSection;

/// Dialog for updating a group conversation title and optional avatar via native image picker.
class UpdateGroupDialog extends StatefulWidget {
  const UpdateGroupDialog({
    required this.initialTitle,
    this.initialAvatarPath,
    this.pickAvatarOverride,
    this.mediaPickerBridge,
    super.key,
  });

  final String initialTitle;
  final String? initialAvatarPath;
  final AvatarPickerOverride? pickAvatarOverride;
  final MediaPickerBridge? mediaPickerBridge;

  @override
  State<UpdateGroupDialog> createState() => _UpdateGroupDialogState();
}

class _UpdateGroupDialogState extends State<UpdateGroupDialog> {
  late final TextEditingController _titleController;
  MediaPickerBridge? _resolvedBridge;
  PickedMediaFile? _selectedAvatar;
  bool _saved = false;

  @override
  void initState() {
    super.initState();
    _titleController = TextEditingController(text: widget.initialTitle);
    final initial = widget.initialAvatarPath?.trim();
    if (initial != null && initial.isNotEmpty) {
      _selectedAvatar = PickedMediaFile.fromLocalPath(initial);
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _resolvedBridge ??= resolveAvatarMediaBridge(context, widget.mediaPickerBridge);
  }

  @override
  void dispose() {
    if (!_saved && (_selectedAvatar?.isStaging ?? false)) {
      unawaited((_resolvedBridge ?? MediaPickerBridge()).cleanupStagingFile(_selectedAvatar!.path));
    }
    _titleController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final locale = resolveAppLocale(context);
    final previewTitle = _titleController.text.trim();
    return AlertDialog(
      title: Text(L10nMediaMessages.resolve(L10nMediaMessages.groupDialogTitle, locale: locale)),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            AvatarPickerSection(
              displayName: previewTitle.isNotEmpty ? previewTitle : widget.initialTitle,
              isGroup: true,
              initialAvatarPath: widget.initialAvatarPath,
              pickAvatarOverride: widget.pickAvatarOverride,
              mediaPickerBridge: widget.mediaPickerBridge,
              onAvatarChanged: (file) => setState(() => _selectedAvatar = file),
            ),
            const SizedBox(height: AppSpacing.md),
            TextField(
              controller: _titleController,
              decoration: InputDecoration(
                labelText: L10nMediaMessages.resolve(
                  L10nMediaMessages.groupTitleLabel,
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
            final newTitle = _titleController.text.trim();
            final avatarPath = _selectedAvatar?.path.trim() ?? '';
            Navigator.of(context).pop(
              (
                title: newTitle.isNotEmpty ? newTitle : null,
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

/// Dialog for adding members via `@username` / display name search with comma fallback.
class AddMembersDialog extends StatefulWidget {
  const AddMembersDialog({this.excludedUserIds = const <String>{}, super.key});

  final Set<String> excludedUserIds;

  @override
  State<AddMembersDialog> createState() => _AddMembersDialogState();
}

class _AddMembersDialogState extends State<AddMembersDialog> {
  final _searchController = TextEditingController();
  List<UserProfileDto> _selectedUsers = const <UserProfileDto>[];

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: const Text('Thêm thành viên'),
        content: SizedBox(
          width: 400,
          child: SingleChildScrollView(
            child: UserSearchPickerPanel(
              searchController: _searchController,
              selectedUsers: _selectedUsers,
              excludedUserIds: widget.excludedUserIds,
              onSelectionChanged: (users) => setState(() => _selectedUsers = users),
            ),
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Hủy')),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(
              resolvePickedUserIds(
                selectedUsers: _selectedUsers,
                fallbackRawInput: _searchController.text,
              ),
            ),
            child: const Text('Thêm'),
          ),
        ],
      );
}

/// Prompts the current group owner to pick a successor before leaving the group.
Future<String?> showOwnerSuccessorDialog({
  required BuildContext context,
  required List<ConversationMemberDto> candidates,
}) {
  return showDialog<String>(
    context: context,
    builder: (dialogContext) {
      var selected = candidates.first.userId;
      return StatefulBuilder(
        builder: (context, setDialogState) => AlertDialog(
          title: const Text('Chọn người kế nhiệm Trưởng nhóm'),
          content: DropdownButton<String>(
            value: selected,
            isExpanded: true,
            items: candidates
                .map(
                  (m) => DropdownMenuItem<String>(
                    value: m.userId,
                    child: Row(
                      children: <Widget>[
                        AppAvatar(displayName: m.displayName, seedId: m.userId, radius: 12),
                        const SizedBox(width: AppSpacing.sm),
                        Expanded(
                          child: Text(
                            '${m.displayName} (@${m.username})',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ],
                    ),
                  ),
                )
                .toList(),
            onChanged: (v) {
              if (v != null) setDialogState(() => selected = v);
            },
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(),
              child: const Text('Hủy'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(dialogContext).pop(selected),
              child: const Text('Chuyển quyền & Rời nhóm'),
            ),
          ],
        ),
      );
    },
  );
}
