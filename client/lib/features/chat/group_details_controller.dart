import 'dart:async';

import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

final groupDetailsProvider =
    AsyncNotifierProvider.autoDispose.family<GroupDetailsController, ConversationDetailDto, String>(
  GroupDetailsController.new,
);

/// Manages conversation details, members, roles, and group invites without loading flicker.
class GroupDetailsController extends AsyncNotifier<ConversationDetailDto> {
  GroupDetailsController(this.conversationId);

  final String conversationId;
  bool _isReloading = false;

  @override
  Future<ConversationDetailDto> build() {
    _isReloading = false;
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final event)) {
        _handleEvent(event);
      }
    });
    return ref.watch(chatCoreSdkProvider).getConversationDetails(conversationId);
  }

  Future<void> refresh() async {
    if (!state.hasValue) {
      state = const AsyncValue.loading();
    }
    final next = await AsyncValue.guard(
      () => ref.read(chatCoreSdkProvider).getConversationDetails(conversationId),
    );
    if (!ref.mounted) return;
    state = next;
  }

  Future<void> updateGroup({String? title, String? avatarFilePath}) async {
    final summary = await ref.read(chatCoreSdkProvider).updateConversation(
          conversationId: conversationId,
          title: title,
          avatarFilePath: avatarFilePath,
        );
    if (!ref.mounted) return;
    final current = state.value;
    if (current != null) {
      state = AsyncValue.data(
        ConversationDetailDto(summary: summary, members: current.members),
      );
    }
  }

  Future<void> addMembers(List<String> userIds) async {
    if (userIds.isEmpty) return;
    final detail = await ref.read(chatCoreSdkProvider).addConversationMembers(
          conversationId: conversationId,
          userIds: userIds,
        );
    if (!ref.mounted) return;
    state = AsyncValue.data(detail);
  }

  Future<void> updateMemberRole(String userId, MemberRoleDto role) async {
    await ref.read(chatCoreSdkProvider).updateMemberRole(
          conversationId: conversationId,
          userId: userId,
          role: role,
        );
    if (!ref.mounted) return;
    await refresh();
  }

  Future<void> removeMember(String userId, {String? successorId}) async {
    await ref.read(chatCoreSdkProvider).removeMember(
          conversationId: conversationId,
          userId: userId,
          successorId: successorId,
        );
    if (!ref.mounted) return;
    await refresh();
  }

  Future<void> applyMemberAction(String userId, String action) async {
    switch (action) {
      case 'remove':
        await removeMember(userId);
      case 'admin':
        await updateMemberRole(userId, MemberRoleDto.admin);
      case 'member':
        await updateMemberRole(userId, MemberRoleDto.member);
      case 'owner':
        await updateMemberRole(userId, MemberRoleDto.owner);
    }
  }

  Future<InviteDto> createGroupInvite({int expiresInHours = 24}) {
    return ref.read(chatCoreSdkProvider).createInvite(
          inviteType: InviteTypeDto.groupJoin,
          expiresInHours: expiresInHours,
          conversationId: conversationId,
        );
  }

  void _handleEvent(CoreEvent event) {
    if (event is ConversationUpsertedEvent && event.conversation.id == conversationId) {
      _applySummaryUpsertInPlace(event.conversation);
      return;
    }
    if (event is ConversationMembersChangedEvent && event.conversationId == conversationId) {
      unawaited(_reloadSilently());
    }
  }

  void _applySummaryUpsertInPlace(ConversationSummaryDto incoming) {
    if (state case AsyncData<ConversationDetailDto>(value: final current)) {
      final prev = current.summary;
      final metadataChanged = incoming.title != prev.title ||
          incoming.avatarMediaId != prev.avatarMediaId ||
          incoming.myRole != prev.myRole ||
          incoming.isGroup != prev.isGroup;
      if (!metadataChanged) return;
      state = AsyncValue.data(
        ConversationDetailDto(summary: incoming, members: current.members),
      );
    }
  }

  Future<void> _reloadSilently() async {
    if (_isReloading) return;
    _isReloading = true;
    try {
      final fresh = await ref.read(chatCoreSdkProvider).getConversationDetails(conversationId);
      if (!ref.mounted) return;
      state = AsyncValue.data(fresh);
    } on Object catch (error, stackTrace) {
      if (!ref.mounted) return;
      if (!state.hasValue) {
        state = AsyncValue.error(error, stackTrace);
      }
    } finally {
      _isReloading = false;
    }
  }
}
