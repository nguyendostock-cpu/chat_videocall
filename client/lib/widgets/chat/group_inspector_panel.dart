import 'dart:async';

import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/group_details_dialogs.dart';
import 'package:chat_client/widgets/chat/group_inspector_sections.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

/// `300dp` desktop right-side context inspector showing group info, E2EE, RBAC members, and media.
class GroupInspectorPanel extends ConsumerWidget {
  const GroupInspectorPanel({
    required this.conversationId,
    required this.onClose,
    this.recentMediaMessages = const <MessageDto>[],
    this.onLeaveGroupCompleted,
    this.onOpenSafetyNumber,
    super.key,
  });

  final String conversationId;
  final VoidCallback onClose;
  final List<MessageDto> recentMediaMessages;
  final VoidCallback? onLeaveGroupCompleted;
  final VoidCallback? onOpenSafetyNumber;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final detailAsync = ref.watch(groupDetailsProvider(conversationId));
    final e2eeState = ref.watch(e2eeControllerProvider(conversationId));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;
    final connectionState = ref.watch(connectionStateProvider);
    final colors = Theme.of(context).colorScheme;

    return Material(
      color: colors.surfaceContainerLow,
      child: SizedBox(
        width: AppSpacing.inspectorPaneWidth,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(
                AppSpacing.lg,
                AppSpacing.sm,
                AppSpacing.xs,
                AppSpacing.sm,
              ),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      'Thông tin phòng',
                      style: Theme.of(context).textTheme.titleMedium,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  IconButton(
                    tooltip: 'Đóng ngăn thông tin (Esc)',
                    onPressed: onClose,
                    icon: const Icon(Icons.close),
                  ),
                ],
              ),
            ),
            const Divider(height: 1),
            Expanded(
              child: switch (detailAsync) {
                AsyncLoading() => const Center(child: AdaptiveLoadingIndicator()),
                AsyncError(:final error) => GroupInspectorErrorView(
                    message: resolveCoreErrorMessage(error),
                    onRetry: () => unawaited(
                      ref.read(groupDetailsProvider(conversationId).notifier).refresh(),
                    ),
                    onClose: onClose,
                  ),
                AsyncData(:final value) => _buildContent(
                    context,
                    ref,
                    value,
                    e2eeState,
                    currentUserId,
                    connectionState == ConnectionStateDto.offline,
                  ),
              },
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildContent(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
    ConversationE2eeState e2eeState,
    String? currentUserId,
    bool isOffline,
  ) {
    final me = _findMember(detail.members, currentUserId);
    final canManage = me?.role == MemberRoleDto.owner || me?.role == MemberRoleDto.admin;
    final canToggleE2ee = (!detail.summary.isGroup || canManage) && !isOffline;
    final isOwner = me?.role == MemberRoleDto.owner;
    final mediaItems = recentMediaMessages
        .where((m) => (m.mediaId ?? m.media?.mediaId) != null && m.revokedAtMs == null)
        .toList();

    return AdaptiveScrollbar(
      builder: (context, scrollController) => ListView(
        controller: scrollController,
        physics: AppBreakpoints.scrollPhysicsFor(context),
        padding: const EdgeInsets.all(AppSpacing.lg),
        children: <Widget>[
          GroupInspectorHeaderSection(
            detail: detail,
            canManage: canManage,
            isOffline: isOffline,
            onEditGroup: () => unawaited(_showUpdateDialog(context, ref, detail.summary.title)),
            onAddMembers: () => unawaited(_showAddMembersDialog(context, ref)),
            onCreateInvite: () => unawaited(_createGroupInvite(context, ref)),
          ),
          const Divider(height: AppSpacing.xxl),
          _buildE2eeSection(context, ref, e2eeState, canToggleE2ee),
          const Divider(height: AppSpacing.xxl),
          GroupInspectorMembersSection(
            members: detail.members,
            currentUserId: currentUserId,
            canManage: canManage,
            isOwner: isOwner,
            isOffline: isOffline,
            onMemberAction: (userId, action) => unawaited(_handleMemberAction(ref, userId, action)),
          ),
          const Divider(height: AppSpacing.xxl),
          GroupInspectorMediaSection(mediaItems: mediaItems),
          if (detail.summary.isGroup && currentUserId != null) ...<Widget>[
            const SizedBox(height: AppSpacing.xl),
            OutlinedButton.icon(
              onPressed: isOffline
                  ? null
                  : () => unawaited(_leaveGroup(context, ref, detail, currentUserId)),
              icon: const Icon(Icons.exit_to_app),
              label: const Text('Rời nhóm'),
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildE2eeSection(
    BuildContext context,
    WidgetRef ref,
    ConversationE2eeState e2ee,
    bool canToggleE2ee,
  ) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        SwitchListTile.adaptive(
          contentPadding: EdgeInsets.zero,
          title: Text(L10nKeys.resolve(L10nKeys.e2eeToggleTitle)),
          subtitle: Text(
            L10nKeys.resolve(L10nKeys.e2eeToggleSubtitle),
            style: Theme.of(context).textTheme.bodySmall,
          ),
          value: e2ee.enabled,
          onChanged: canToggleE2ee && !e2ee.isToggling
              ? (next) async {
                  if (next) {
                    final confirmed = await showAdaptiveConfirmDialog(
                      context: context,
                      title: L10nKeys.resolve(L10nKeys.e2eeEnableConfirmTitle),
                      message: L10nKeys.resolve(L10nKeys.e2eeEnableConfirmBody),
                      confirmLabel: L10nKeys.resolve(L10nKeys.e2eeEnableConfirmAction),
                    );
                    if (confirmed != true || !context.mounted) return;
                  }
                  await ref.read(e2eeControllerProvider(conversationId).notifier).setE2eeEnabled(
                        next,
                      );
                }
              : null,
        ),
        if (e2ee.enabled)
          OutlinedButton.icon(
            onPressed: () {
              if (onOpenSafetyNumber != null) {
                onOpenSafetyNumber!();
              } else if (GoRouter.maybeOf(context) != null) {
                unawaited(context.push(AppRoutes.conversationSecurityPath(conversationId)));
              }
            },
            icon: const Icon(Icons.qr_code_2, size: 18),
            label: Text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberTitle)),
          ),
      ],
    );
  }

  ConversationMemberDto? _findMember(List<ConversationMemberDto> members, String? userId) {
    if (userId == null) return null;
    for (final member in members) {
      if (member.userId == userId) return member;
    }
    return null;
  }

  Future<void> _showUpdateDialog(
    BuildContext context,
    WidgetRef ref,
    String currentTitle,
  ) async {
    final result = await showDialog<({String? title, String? avatarPath})>(
      context: context,
      builder: (_) => UpdateGroupDialog(initialTitle: currentTitle),
    );
    if (result == null || !context.mounted) return;
    await ref.read(groupDetailsProvider(conversationId).notifier).updateGroup(
          title: result.title,
          avatarFilePath: result.avatarPath,
        );
  }

  Future<void> _showAddMembersDialog(BuildContext context, WidgetRef ref) async {
    final raw = await showDialog<String>(
      context: context,
      builder: (_) => const AddMembersDialog(),
    );
    if (raw == null || !context.mounted) return;
    final ids = raw.split(',').map((e) => e.trim()).where((e) => e.isNotEmpty).toList();
    if (ids.isEmpty) return;
    await ref.read(groupDetailsProvider(conversationId).notifier).addMembers(ids);
  }

  Future<void> _createGroupInvite(BuildContext context, WidgetRef ref) async {
    final invite =
        await ref.read(groupDetailsProvider(conversationId).notifier).createGroupInvite();
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text('Mã mời nhóm: ${invite.code}')),
    );
  }

  Future<void> _leaveGroup(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
    String currentUserId,
  ) async {
    final me = _findMember(detail.members, currentUserId);
    final others = detail.members.where((m) => m.userId != currentUserId).toList();
    String? successorId;

    if (me?.role == MemberRoleDto.owner && others.isNotEmpty) {
      successorId = await showOwnerSuccessorDialog(context: context, candidates: others);
      if (successorId == null || !context.mounted) return;
    } else {
      final confirmed = await showAdaptiveConfirmDialog(
        context: context,
        title: 'Rời nhóm',
        message: 'Bạn có chắc chắn muốn rời khỏi "${detail.summary.title}"?',
        confirmLabel: 'Rời nhóm',
        isDestructive: true,
      );
      if (confirmed != true || !context.mounted) return;
    }

    await ref.read(groupDetailsProvider(conversationId).notifier).removeMember(
          currentUserId,
          successorId: successorId,
        );
    if (!context.mounted) return;
    onLeaveGroupCompleted?.call();
  }

  Future<void> _handleMemberAction(WidgetRef ref, String userId, String action) async {
    final notifier = ref.read(groupDetailsProvider(conversationId).notifier);
    switch (action) {
      case 'remove':
        await notifier.removeMember(userId);
      case 'admin':
        await notifier.updateMemberRole(userId, MemberRoleDto.admin);
      case 'member':
        await notifier.updateMemberRole(userId, MemberRoleDto.member);
      case 'owner':
        await notifier.updateMemberRole(userId, MemberRoleDto.owner);
    }
  }
}
