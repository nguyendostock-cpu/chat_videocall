import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Loads real `userId` invite candidates from conversation member details (never `conversationId`).
final callInviteCandidatesProvider = FutureProvider.autoDispose<List<InviteCandidateItem>>((
  ref,
) async {
  final currentUserId = ref.watch(authSessionProvider)?.user.id ?? '';
  final conversations = ref.watch(conversationListProvider).asData?.value ?? const [];
  final sdk = ref.watch(chatCoreSdkProvider);
  final seen = <String>{if (currentUserId.isNotEmpty) currentUserId};
  final candidates = <InviteCandidateItem>[];

  for (final conv in conversations) {
    try {
      final detail = await sdk.getConversationDetails(conv.id);
      for (final member in detail.members) {
        final uid = member.userId.trim();
        if (uid.isEmpty || uid == conv.id || !seen.add(uid)) continue;
        candidates.add(
          InviteCandidateItem(
            userId: uid,
            displayName: member.displayName.trim().isNotEmpty ? member.displayName.trim() : uid,
            username: member.username.trim().isNotEmpty ? member.username.trim() : uid,
          ),
        );
      }
    } on Object {
      // Ignore individual conversation detail failures; never fall back to conversationId.
    }
  }
  return candidates;
});

/// Merges base member candidates with optional searched contact profiles, filtering excluded users.
List<InviteCandidateItem> mergeInviteCandidates({
  required List<InviteCandidateItem> baseCandidates,
  List<UserProfileDto> searchedContacts = const <UserProfileDto>[],
  Set<String> excludedUserIds = const <String>{},
}) {
  final seen = <String>{...excludedUserIds};
  final merged = <InviteCandidateItem>[];

  for (final item in baseCandidates) {
    final uid = item.userId.trim();
    if (uid.isEmpty || !seen.add(uid)) continue;
    merged.add(item);
  }
  for (final user in searchedContacts) {
    final uid = user.id.trim();
    if (uid.isEmpty || !seen.add(uid)) continue;
    merged.add(
      InviteCandidateItem(
        userId: uid,
        displayName: user.displayName.trim().isNotEmpty ? user.displayName.trim() : uid,
        username: user.username.trim().isNotEmpty ? user.username.trim() : uid,
      ),
    );
  }
  return merged;
}

/// Resolves the remote peer's real `userId` in a 1-1 direct conversation detail, or `null` if unknown.
String? findDirectPeerUserId({
  required ConversationDetailDto detail,
  required String localUserId,
}) {
  for (final member in detail.members) {
    final uid = member.userId.trim();
    if (uid.isNotEmpty && uid != localUserId && uid != detail.summary.id) {
      return uid;
    }
  }
  return null;
}
