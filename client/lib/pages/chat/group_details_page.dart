import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_attachment_coordinator.dart';
import 'package:chat_client/widgets/chat/group_details_dialogs.dart';
import 'package:chat_client/widgets/chat/group_inspector_sections.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class GroupDetailsPage extends ConsumerWidget {
  const GroupDetailsPage({
    required this.conversationId,
    this.embeddedMode = false,
    super.key,
  });

  final String conversationId;
  final bool embeddedMode;

  ConversationMemberDto? _findMember(
    List<ConversationMemberDto> members,
    String? userId,
  ) {
    if (userId == null) return null;
    for (final member in members) {
      if (member.userId == userId) return member;
    }
    return null;
  }

  Future<void> _showUpdateTitleDialog(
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

  Future<void> _startDirectCall(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
    CallMediaKind kind,
  ) async {
    final localUserId = ref.read(authSessionProvider)?.user.id ?? '';
    final peerUserId = findDirectPeerUserId(detail: detail, localUserId: localUserId) ?? '';
    final peerDisplayName = safeConversationTitle(
      title: detail.summary.title,
      isGroup: false,
    );
    final callId = await ref.read(callControllerProvider.notifier).startOutgoingCall(
          conversationId: conversationId,
          peerUserId: peerUserId,
          peerDisplayName: peerDisplayName,
          mediaKind: kind,
        );
    if (!context.mounted || callId == null) return;
    if (GoRouter.maybeOf(context) != null) {
      unawaited(context.push(AppRoutes.callPath(callId)));
    }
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
      successorId = await showOwnerSuccessorDialog(
        context: context,
        candidates: others,
      );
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
    if (GoRouter.maybeOf(context) != null) {
      context.go(AppRoutes.home);
    }
  }

  Future<void> _handleMemberAction(
    WidgetRef ref,
    String userId,
    String action,
  ) async {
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

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final detailAsync = ref.watch(groupDetailsProvider(conversationId));
    final e2eeState = ref.watch(e2eeControllerProvider(conversationId));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;
    final connectionState = ref.watch(connectionStateProvider);
    final pageTitle =
        detailAsync.value?.summary.isGroup == false ? 'Thông tin liên hệ' : 'Chi tiết hội thoại';

    return Scaffold(
      appBar: embeddedMode ? null : AppBar(title: Text(pageTitle)),
      body: Column(
        children: <Widget>[
          if (detailAsync.isRefreshing) const LinearProgressIndicator(minHeight: 2),
          Expanded(
            child: detailAsync.when(
              skipLoadingOnRefresh: true,
              skipLoadingOnReload: true,
              loading: () => const Center(child: AdaptiveLoadingIndicator()),
              error: (error, _) => AppErrorState(
                message: resolveCoreErrorMessage(error),
                retryLabel: 'Thử lại',
                onRetry: () => unawaited(
                  ref.read(groupDetailsProvider(conversationId).notifier).refresh(),
                ),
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
    final horizontalPadding = AppBreakpoints.horizontalPaddingFor(
      MediaQuery.sizeOf(context).width,
    );
    final hasRouter = GoRouter.maybeOf(context) != null;
    final roomArgs = ChatRoomArgs(conversationId: conversationId);
    final roomMessages = ref.watch(chatRoomProvider(roomArgs).select((s) => s.messages));
    final mediaItems = filterActiveMediaMessages(roomMessages);

    return AdaptiveScrollbar(
      builder: (context, scrollController) => Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
          child: ListView(
            controller: scrollController,
            physics: AppBreakpoints.scrollPhysicsFor(context),
            padding: EdgeInsets.symmetric(
              horizontal: horizontalPadding,
              vertical: AppSpacing.lg,
            ),
            children: <Widget>[
              GroupInspectorHeaderSection(
                detail: detail,
                currentUserId: currentUserId,
                canManage: canManage,
                isOffline: isOffline,
                onEditGroup: () => unawaited(
                  _showUpdateTitleDialog(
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
                onStartAudioCall: detail.summary.isGroup
                    ? null
                    : () => unawaited(_startDirectCall(context, ref, detail, CallMediaKind.audio)),
                onStartVideoCall: detail.summary.isGroup
                    ? null
                    : () => unawaited(_startDirectCall(context, ref, detail, CallMediaKind.video)),
                onSearchInConversation: (!detail.summary.isGroup && hasRouter)
                    ? () => unawaited(
                          context.push(AppRoutes.searchPath(conversationId: conversationId)),
                        )
                    : null,
              ),
              const SizedBox(height: AppSpacing.lg),
              Card(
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
                        subtitle: Text(L10nKeys.resolve(L10nKeys.e2eeToggleSubtitle)),
                        value: e2eeState.enabled,
                        onChanged: canToggleE2ee && !e2eeState.isToggling
                            ? (next) async {
                                if (next) {
                                  final ok = await showAdaptiveConfirmDialog(
                                    context: context,
                                    title: L10nKeys.resolve(L10nKeys.e2eeEnableConfirmTitle),
                                    message: L10nKeys.resolve(L10nKeys.e2eeEnableConfirmBody),
                                    confirmLabel:
                                        L10nKeys.resolve(L10nKeys.e2eeEnableConfirmAction),
                                  );
                                  if (ok != true || !context.mounted) return;
                                }
                                await ref
                                    .read(e2eeControllerProvider(conversationId).notifier)
                                    .setE2eeEnabled(next);
                              }
                            : null,
                      ),
                      if (e2eeState.enabled)
                        Padding(
                          padding: const EdgeInsets.only(bottom: AppSpacing.sm),
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: OutlinedButton.icon(
                              onPressed: () => unawaited(
                                showSafetyNumberDialog(
                                  context: context,
                                  conversationId: conversationId,
                                ),
                              ),
                              icon: const Icon(Icons.qr_code_2),
                              label: Text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberTitle)),
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
              if (detail.summary.isGroup) ...<Widget>[
                const SizedBox(height: AppSpacing.xl),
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
              const SizedBox(height: AppSpacing.xl),
              GroupInspectorMediaSection(
                mediaItems: mediaItems,
                onTapMedia: (item) => unawaited(
                  openConversationMediaItem(
                    context: context,
                    ref: ref,
                    roomArgs: roomArgs,
                    message: item,
                  ),
                ),
              ),
              if (detail.summary.isGroup && currentUserId != null) ...<Widget>[
                const SizedBox(height: AppSpacing.xxl),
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
        ),
      ),
    );
  }
}
