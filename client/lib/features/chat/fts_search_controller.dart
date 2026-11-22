import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

class FtsSearchState {
  const FtsSearchState({
    this.query = '',
    this.hits = const <FtsSearchHitDto>[],
    this.isLoading = false,
    this.errorMessage,
  });

  final String query;
  final List<FtsSearchHitDto> hits;
  final bool isLoading;
  final String? errorMessage;

  FtsSearchState copyWith({
    String? query,
    List<FtsSearchHitDto>? hits,
    bool? isLoading,
    String? errorMessage,
    bool clearError = false,
  }) {
    return FtsSearchState(
      query: query ?? this.query,
      hits: hits ?? this.hits,
      isLoading: isLoading ?? this.isLoading,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}

final ftsSearchProvider =
    NotifierProvider.autoDispose.family<FtsSearchController, FtsSearchState, String?>(
  FtsSearchController.new,
);

/// Controls Vietnamese FTS5 message search queries scoped globally or to one conversation.
class FtsSearchController extends Notifier<FtsSearchState> {
  FtsSearchController(this.conversationId);

  final String? conversationId;

  @override
  FtsSearchState build() => const FtsSearchState();

  Future<void> search(String query) async {
    final trimmed = query.trim();
    if (trimmed.isEmpty) {
      state = const FtsSearchState();
      return;
    }
    state = state.copyWith(query: trimmed, isLoading: true, clearError: true);
    try {
      final hits = await ref.read(chatCoreSdkProvider).searchMessagesFts(
            query: trimmed,
            limit: 30,
            offset: 0,
            conversationId: conversationId,
          );
      if (!ref.mounted) return;
      state = state.copyWith(hits: hits, isLoading: false);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }
}
