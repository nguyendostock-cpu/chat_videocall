import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

final groupDetailsProvider =
    AsyncNotifierProvider.autoDispose.family<GroupDetailsController, ConversationDetailDto, String>(
  GroupDetailsController.new,
);

/// Manages group conversation details, members, roles, and group invites.
class GroupDetailsController extends AsyncNotifier<ConversationDetailDto> {
  GroupDetailsController(this.conversationId);

  final String conversationId;

  @override
  Future<ConversationDetailDto> build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final event)) {
        if (event is ConversationMembersChangedEvent && event.conversationId == conversationId) {
          ref.invalidateSelf();
        } else if (event is ConversationUpsertedEvent && event.conversation.id == conversationId) {
          ref.invalidateSelf();
        }
      }
    });
    return ref.watch(chatCoreSdkProvider).getConversationDetails(conversationId);
  }

  Future<void> refresh() async {
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(
      () => ref.read(chatCoreSdkProvider).getConversationDetails(conversationId),
    );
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

  Future<InviteDto> createGroupInvite({int expiresInHours = 24}) {
    return ref.read(chatCoreSdkProvider).createInvite(
          inviteType: InviteTypeDto.groupJoin,
          expiresInHours: expiresInHours,
          conversationId: conversationId,
        );
  }
}
