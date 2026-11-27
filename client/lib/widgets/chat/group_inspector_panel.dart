import 'dart:async';

import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_attachment_coordinator.dart';
import 'package:chat_client/widgets/chat/group_details_dialogs.dart';
import 'package:chat_client/widgets/chat/group_inspector_sections.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

/// `300dp` desktop right-side context inspector showing room info, E2EE, RBAC members, and media.
class GroupInspectorPanel extends ConsumerWidget {
  const GroupInspectorPanel({
    required this.conversationId,
    required this.onClose,
    this.anchorRowId,
    this.recentMediaMessages = const <MessageDto>[],
    this.onTapMedia,
    this.onLeaveGroupCompleted,
    this.onOpenSafetyNumber,
    this.onStartAudioCall,
    this.onStartVideoCall,
    this.onSearchInConversation,
    super.key,
  });

  final String conversationId;
  final VoidCallback onClose;
  final int? anchorRowId;
  final List<MessageDto> recentMediaMessages;
  final ValueChanged<MessageDto>? onTapMedia;
  final VoidCallback? onLeaveGroupCompleted;
  final VoidCallback? onOpenSafetyNumber;
  final VoidCallback? onStartAudioCall;
  final VoidCallback? onStartVideoCall;
  final VoidCallback? onSearchInConversation;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final detailAsync = ref.watch(groupDetailsProvider(conversationId));
    final e2eeState = ref.watch(e2eeControllerProvider(conversationId));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;
    final connectionState = ref.watch(connectionStateProvider);
    final colors = Theme.of(context).colorScheme;
    final headerTitle =
        detailAsync.value?.summary.isGroup == false ? 'Thông tin liên hệ' : 'Thông tin phòng';

    return Material(
      color: colors.surface,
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
                      headerTitle,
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
            if (detailAsync.isRefreshing) const LinearProgressIndicator(minHeight: 2),
            Expanded(
              child: detailAsync.when(
                skipLoadingOnRefresh: true,
                skipLoadingOnReload: true,
                loading: () => const Center(child: AdaptiveLoadingIndicator()),
                error: (error, _) => GroupInspectorErrorView(
                  message: resolveCoreErrorMessage(error),
                  onRetry: () => unawaited(
                    ref.read(groupDetailsProvider(conversationId).notifier).refresh(),
                  ),
                  onClose: onClose,
                ),
                data: (detail) => _buildContent(
                  context,
                  ref,
                  detail,
                  e2eeState,
                  currentUserId,
                  connectionState == ConnectionStateDto.offline,
                ),
              ),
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
    final mediaItems = filterActiveMediaMessages(recentMediaMessages);
    final roomArgs = ChatRoomArgs(conversationId: conversationId, anchorRowId: anchorRowId);

    return AdaptiveScrollbar(
      builder: (context, scrollController) => ListView(
        controller: scrollController,
        physics: AppBreakpoints.scrollPhysicsFor(context),
        padding: const EdgeInsets.all(AppSpacing.md),
        children: <Widget>[
          GroupInspectorHeaderSection(
            detail: detail,
            currentUserId: currentUserId,
            canManage: canManage,
            isOffline: isOffline,
            onEditGroup: () => unawaited(
              _showUpdateDialog(
                context,
                ref,
                safeConversationTitle(
                  title: detail.summary.title,
                  isGroup: detail.summary.isGroup,
                ),
              ),
            ),
            onAddMembers: () => unawaited(_showAddMembersDialog(context, ref, detail)),
            onCreateInvite: () => unawaited(_createGroupInvite(context, ref)),
            onStartAudioCall: onStartAudioCall,
            onStartVideoCall: onStartVideoCall,
            onSearchInConversation: onSearchInConversation,
          ),
          const SizedBox(height: AppSpacing.md),
          _buildE2eeSection(context, ref, e2eeState, canToggleE2ee),
          if (detail.summary.isGroup) ...<Widget>[
            const SizedBox(height: AppSpacing.lg),
            GroupInspectorMembersSection(
              members: detail.members,
              currentUserId: currentUserId,
              canManage: canManage,
              isOwner: isOwner,
              isOffline: isOffline,
              onMemberAction: (userId, action) =>
                  unawaited(_handleMemberAction(ref, userId, action)),
            ),
          ],
          const SizedBox(height: AppSpacing.lg),
          GroupInspectorMediaSection(
            mediaItems: mediaItems,
            onTapMedia: (item) {
              if (onTapMedia != null) {
                onTapMedia!(item);
                return;
              }
              unawaited(
                openConversationMediaItem(
                  context: context,
                  ref: ref,
                  roomArgs: roomArgs,
                  message: item,
                ),
              );
            },
          ),
          if (detail.summary.isGroup && currentUserId != null) ...<Widget>[
            const SizedBox(height: AppSpacing.xl),
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                foregroundColor: Theme.of(context).colorScheme.error,
              ),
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
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: AppSpacing.md,
          vertical: AppSpacing.xs,
        ),
        child: Column(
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
                      await ref
                          .read(e2eeControllerProvider(conversationId).notifier)
                          .setE2eeEnabled(next);
                    }
                  : null,
            ),
            if (e2ee.enabled) ...<Widget>[
              Padding(
                padding: const EdgeInsets.only(bottom: AppSpacing.sm),
                child: OutlinedButton.icon(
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
              ),
            ],
          ],
        ),
      ),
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
    final bridge = ref.read(mediaPickerBridgeProvider);
    final result = await showDialog<({String? title, String? avatarPath})>(
      context: context,
      builder: (_) => UpdateGroupDialog(initialTitle: currentTitle),
    );
    if (result == null) return;
    final avatarPath = result.avatarPath;
    try {
      if (!context.mounted) return;
      await ref.read(groupDetailsProvider(conversationId).notifier).updateGroup(
            title: result.title,
            avatarFilePath: avatarPath,
          );
    } finally {
      if (avatarPath != null && avatarPath.isNotEmpty) {
        unawaited(bridge.cleanupStagingFile(avatarPath));
      }
    }
  }

  Future<void> _showAddMembersDialog(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
  ) async {
    final existingIds = detail.members.map((m) => m.userId).toSet();
    final ids = await showDialog<List<String>>(
      context: context,
      builder: (_) => AddMembersDialog(excludedUserIds: existingIds),
    );
    if (ids == null || ids.isEmpty || !context.mounted) return;
    await ref.read(groupDetailsProvider(conversationId).notifier).addMembers(ids);
  }

  Future<void> _createGroupInvite(BuildContext context, WidgetRef ref) async {
    final invite =
        await ref.read(groupDetailsProvider(conversationId).notifier).createGroupInvite();
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text('Mã mời nhóm: ${invite.code}'),
        action: SnackBarAction(
          label: 'Sao chép',
          onPressed: () => unawaited(Clipboard.setData(ClipboardData(text: invite.code))),
        ),
      ),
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
    final safeTitle = safeConversationTitle(title: detail.summary.title, isGroup: true);
    String? successorId;

    if (me?.role == MemberRoleDto.owner && others.isNotEmpty) {
      successorId = await showOwnerSuccessorDialog(context: context, candidates: others);
      if (successorId == null || !context.mounted) return;
    } else {
      final confirmed = await showAdaptiveConfirmDialog(
        context: context,
        title: 'Rời nhóm',
        message: 'Bạn có chắc chắn muốn rời khỏi "$safeTitle"?',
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
