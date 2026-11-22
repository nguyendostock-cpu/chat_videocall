import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

final myProfileProvider = AsyncNotifierProvider.autoDispose<MyProfileController, UserProfileDto>(
  MyProfileController.new,
);

final userSearchProvider = NotifierProvider.autoDispose<UserSearchController, UserSearchState>(
  UserSearchController.new,
);

final blockedUsersProvider =
    AsyncNotifierProvider.autoDispose<BlockedUsersController, List<BlockedUserDto>>(
  BlockedUsersController.new,
);

final inviteControllerProvider = NotifierProvider.autoDispose<InviteController, InviteState>(
  InviteController.new,
);

class MyProfileController extends AsyncNotifier<UserProfileDto> {
  @override
  Future<UserProfileDto> build() {
    return ref.watch(chatCoreSdkProvider).getMyProfile();
  }

  Future<void> updateProfile({
    String? displayName,
    String? avatarFilePath,
  }) async {
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(
      () => ref.read(chatCoreSdkProvider).updateMyProfile(
            displayName: displayName,
            avatarFilePath: avatarFilePath,
          ),
    );
  }
}

class UserSearchState {
  const UserSearchState({
    this.results = const <UserProfileDto>[],
    this.isLoading = false,
    this.errorMessage,
  });

  final List<UserProfileDto> results;
  final bool isLoading;
  final String? errorMessage;
}

class UserSearchController extends Notifier<UserSearchState> {
  @override
  UserSearchState build() => const UserSearchState();

  Future<void> search(String query) async {
    final trimmed = query.trim();
    if (trimmed.isEmpty) {
      state = const UserSearchState();
      return;
    }
    state = const UserSearchState(isLoading: true);
    try {
      final users = await ref.read(chatCoreSdkProvider).searchUsers(trimmed);
      if (!ref.mounted) return;
      state = UserSearchState(results: users);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = UserSearchState(errorMessage: resolveCoreErrorMessage(error));
    }
  }
}

class BlockedUsersController extends AsyncNotifier<List<BlockedUserDto>> {
  @override
  Future<List<BlockedUserDto>> build() {
    return ref.watch(chatCoreSdkProvider).listBlockedUsers();
  }

  Future<void> refresh() async {
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(
      () => ref.read(chatCoreSdkProvider).listBlockedUsers(),
    );
  }

  Future<void> blockUser(String userId) async {
    await ref.read(chatCoreSdkProvider).blockUser(userId);
    if (!ref.mounted) return;
    await refresh();
  }

  Future<void> unblockUser(String userId) async {
    await ref.read(chatCoreSdkProvider).unblockUser(userId);
    if (!ref.mounted) return;
    final current = state.value ?? <BlockedUserDto>[];
    state = AsyncValue.data(
      current.where((user) => user.userId != userId).toList(),
    );
  }
}

class InviteState {
  const InviteState({
    this.createdInvite,
    this.redeemedConversation,
    this.isLoading = false,
    this.errorMessage,
  });

  final InviteDto? createdInvite;
  final ConversationSummaryDto? redeemedConversation;
  final bool isLoading;
  final String? errorMessage;
}

class InviteController extends Notifier<InviteState> {
  @override
  InviteState build() => const InviteState();

  Future<InviteDto?> createInvite({
    required InviteTypeDto inviteType,
    required int expiresInHours,
    String? conversationId,
    int? maxUses,
  }) async {
    state = const InviteState(isLoading: true);
    try {
      final invite = await ref.read(chatCoreSdkProvider).createInvite(
            inviteType: inviteType,
            expiresInHours: expiresInHours,
            conversationId: conversationId,
            maxUses: maxUses,
          );
      if (!ref.mounted) return null;
      state = InviteState(createdInvite: invite);
      return invite;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = InviteState(errorMessage: resolveCoreErrorMessage(error));
      return null;
    }
  }

  Future<ConversationSummaryDto?> redeemInvite(String code) async {
    final trimmed = code.trim();
    if (trimmed.isEmpty) return null;
    state = const InviteState(isLoading: true);
    try {
      final conv = await ref.read(chatCoreSdkProvider).redeemInvite(trimmed);
      if (!ref.mounted) return null;
      state = InviteState(redeemedConversation: conv);
      return conv;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = InviteState(errorMessage: resolveCoreErrorMessage(error));
      return null;
    }
  }
}
