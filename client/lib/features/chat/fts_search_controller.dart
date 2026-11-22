import 'package:chat_client/core/sdk_interface.dart';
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
