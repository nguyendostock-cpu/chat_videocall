import 'dart:async';

import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/settings/permission_health_controller.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ContactsPage extends ConsumerStatefulWidget {
  const ContactsPage({super.key});

  @override
  ConsumerState<ContactsPage> createState() => _ContactsPageState();
}

class _ContactsPageState extends ConsumerState<ContactsPage> {
  final _userSearchController = TextEditingController();
  final _inviteCodeController = TextEditingController();

  @override
  void dispose() {
    _userSearchController.dispose();
    _inviteCodeController.dispose();
    super.dispose();
  }

  Future<void> _showEditProfileDialog(UserProfileDto profile) async {
    final result = await showDialog<({String? displayName, String? avatarPath})>(
      context: context,
      builder: (_) => _EditProfileDialog(initialDisplayName: profile.displayName),
    );
    if (result == null || !mounted) return;
    await ref.read(myProfileProvider.notifier).updateProfile(
          displayName: result.displayName,
          avatarFilePath: result.avatarPath,
        );
  }

  Future<void> _startDirectChat(UserProfileDto user) async {
    final conv = await ref.read(conversationListProvider.notifier).createConversation(
      isGroup: false,
      memberUserIds: <String>[user.id],
    );
    if (!mounted || conv == null) return;
    await context.push(AppRoutes.chatRoomPath(conv.id));
  }

  Future<void> _redeemInvite() async {
    final conv =
        await ref.read(inviteControllerProvider.notifier).redeemInvite(_inviteCodeController.text);
    if (!mounted || conv == null) return;
    _inviteCodeController.clear();
    await context.push(AppRoutes.chatRoomPath(conv.id, isGroup: conv.isGroup));
  }

  Future<void> _showReportUserDialog(UserProfileDto user) async {
    await showDialog<void>(
      context: context,
      builder: (_) => ReportAbuseDialog(
        targetDisplayName: '${user.displayName} (@${user.username})',
        onSubmitReport: (reason, details) async {
          final reportId = await ref.read(safetyControllerProvider.notifier).submitReport(
                reason: reason,
                targetUserId: user.id,
                details: details,
              );
          if (reportId != null) return null;
          return ref.read(safetyControllerProvider).errorMessage ?? 'Không thể gửi báo cáo.';
        },
        onBlockUser: () async {
          final ok = await ref.read(safetyControllerProvider.notifier).blockReportedUser(user.id);
          if (ok && mounted) {
            await ref.read(blockedUsersProvider.notifier).refresh();
          }
          return ok;
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final profileAsync = ref.watch(myProfileProvider);
    final userSearchState = ref.watch(userSearchProvider);
    final blockedAsync = ref.watch(blockedUsersProvider);
    final inviteState = ref.watch(inviteControllerProvider);

    return Scaffold(
      appBar: AppBar(title: const Text('Hồ sơ, Danh bạ & Chặn')),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: <Widget>[
          Text('Hồ sơ cá nhân', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          Card(
            child: switch (profileAsync) {
              AsyncLoading() => const Padding(
                  padding: EdgeInsets.all(16),
                  child: Center(child: CircularProgressIndicator()),
                ),
              AsyncError(:final error) => Padding(
                  padding: const EdgeInsets.all(16),
                  child: Text(resolveCoreErrorMessage(error)),
                ),
              AsyncData(value: final profile) => ListTile(
                  leading: const CircleAvatar(child: Icon(Icons.person)),
                  title: Text(profile.displayName),
                  subtitle: Text('@${profile.username}'),
                  trailing: IconButton(
                    tooltip: 'Chỉnh sửa hồ sơ',
                    onPressed: () => _showEditProfileDialog(profile),
                    icon: const Icon(Icons.edit),
                  ),
                ),
            },
          ),
          const SizedBox(height: 20),
          Text('Tìm người dùng', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          TextField(
            controller: _userSearchController,
            decoration: InputDecoration(
              hintText: 'Nhập username...',
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                onPressed: () {
                  unawaited(
                    ref.read(userSearchProvider.notifier).search(_userSearchController.text),
                  );
                },
                icon: const Icon(Icons.search),
              ),
            ),
            onSubmitted: (value) => ref.read(userSearchProvider.notifier).search(value),
          ),
          if (userSearchState.isLoading) const LinearProgressIndicator(),
          if (userSearchState.errorMessage != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(
                userSearchState.errorMessage!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          for (final user in userSearchState.results)
            ListTile(
              title: Text(user.displayName),
              subtitle: Text('@${user.username}'),
              trailing: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  IconButton(
                    tooltip: 'Nhắn tin 1-1',
                    onPressed: () => _startDirectChat(user),
                    icon: const Icon(Icons.chat),
                  ),
                  IconButton(
                    tooltip: 'Chặn người dùng',
                    onPressed: () {
                      unawaited(ref.read(blockedUsersProvider.notifier).blockUser(user.id));
                    },
                    icon: const Icon(Icons.block),
                  ),
                  IconButton(
                    tooltip: 'Báo cáo vi phạm',
                    onPressed: () => unawaited(_showReportUserDialog(user)),
                    icon: const Icon(Icons.flag_outlined),
                  ),
                ],
              ),
            ),
          const SizedBox(height: 20),
          Text('Mã mời kết nối', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          Row(
            children: <Widget>[
              FilledButton.icon(
                onPressed: inviteState.isLoading
                    ? null
                    : () {
                        unawaited(
                          ref.read(inviteControllerProvider.notifier).createInvite(
                                inviteType: InviteTypeDto.directContact,
                                expiresInHours: 24,
                                maxUses: 1,
                              ),
                        );
                      },
                icon: const Icon(Icons.qr_code),
                label: const Text('Tạo mã mời 1-1'),
              ),
              const SizedBox(width: 12),
              if (inviteState.createdInvite != null)
                Expanded(
                  child: SelectableText('Mã: ${inviteState.createdInvite!.code}'),
                ),
            ],
          ),
          const SizedBox(height: 8),
          Row(
            children: <Widget>[
              Expanded(
                child: TextField(
                  controller: _inviteCodeController,
                  decoration: const InputDecoration(
                    labelText: 'Nhập mã mời để tham gia',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton(
                onPressed: inviteState.isLoading ? null : _redeemInvite,
                child: const Text('Đổi mã'),
              ),
            ],
          ),
          if (inviteState.errorMessage != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(
                inviteState.errorMessage!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          const SizedBox(height: 20),
          Text('Người dùng đã chặn', style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          switch (blockedAsync) {
            AsyncLoading() => const Center(child: CircularProgressIndicator()),
            AsyncError(:final error) => Text(resolveCoreErrorMessage(error)),
            AsyncData(:final value) => value.isEmpty
                ? const Text('Danh sách chặn đang trống.')
                : Column(
                    children: <Widget>[
                      for (final blocked in value)
                        ListTile(
                          title: Text(blocked.displayName),
                          subtitle: Text('@${blocked.username}'),
                          trailing: TextButton(
                            onPressed: () {
                              unawaited(
                                ref.read(blockedUsersProvider.notifier).unblockUser(blocked.userId),
                              );
                            },
                            child: const Text('Bỏ chặn'),
                          ),
                        ),
                    ],
                  ),
          },
          if (ref.watch(permissionHealthProvider).value case final health?
              when health.isAndroid && !health.allGranted) ...<Widget>[
            const SizedBox(height: 20),
            PermissionHealthWizardCard(
              health: health,
              onOpenNotificationSettings: () {
                unawaited(ref.read(permissionHealthProvider.notifier).openNotificationSettings());
              },
              onOpenFullScreenIntentSettings: () {
                unawaited(
                  ref.read(permissionHealthProvider.notifier).openFullScreenIntentSettings(),
                );
              },
              onOpenBatterySettings: () {
                unawaited(ref.read(permissionHealthProvider.notifier).openBatterySettings());
              },
              onRefresh: () {
                unawaited(ref.read(permissionHealthProvider.notifier).refresh());
              },
            ),
          ],
        ],
      ),
    );
  }
}

class _EditProfileDialog extends StatefulWidget {
  const _EditProfileDialog({required this.initialDisplayName});

  final String initialDisplayName;

  @override
  State<_EditProfileDialog> createState() => _EditProfileDialogState();
}

class _EditProfileDialogState extends State<_EditProfileDialog> {
  late final TextEditingController _nameController;
  final _avatarController = TextEditingController();

  @override
  void initState() {
    super.initState();
    _nameController = TextEditingController(text: widget.initialDisplayName);
  }

  @override
  void dispose() {
    _nameController.dispose();
    _avatarController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Cập nhật hồ sơ'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          TextField(
            controller: _nameController,
            decoration: const InputDecoration(labelText: 'Tên hiển thị'),
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _avatarController,
            decoration: const InputDecoration(
              labelText: 'Đường dẫn ảnh đại diện (<= 5 MiB)',
            ),
          ),
        ],
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final name = _nameController.text.trim();
            final avatarPath = _avatarController.text.trim();
            Navigator.of(context).pop(
              (
                displayName: name.isNotEmpty ? name : null,
                avatarPath: avatarPath.isNotEmpty ? avatarPath : null,
              ),
            );
          },
          child: const Text('Lưu'),
        ),
      ],
    );
  }
}
