import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Cold-start 0ms conversation list backed by local `core-sdk` SQLite + reactive events.
final conversationListProvider =
    AsyncNotifierProvider.autoDispose<ConversationListController, List<ConversationSummaryDto>>(
  ConversationListController.new,
);

class ConversationListController extends AsyncNotifier<List<ConversationSummaryDto>> {
  @override
  Future<List<ConversationSummaryDto>> build() async {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final event)) {
        _handleEvent(event);
      }
    });
    final items = await ref.watch(chatCoreSdkProvider).listConversations(limit: 50);
    return _sorted(items);
  }

  Future<void> refresh() async {
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(() async {
      final items = await ref.read(chatCoreSdkProvider).listConversations(limit: 50);
      return _sorted(items);
    });
  }

  Future<ConversationSummaryDto?> createConversation({
    required bool isGroup,
    required List<String> memberUserIds,
    String? title,
  }) async {
    final created = await ref.read(chatCoreSdkProvider).createConversation(
          isGroup: isGroup,
          memberUserIds: memberUserIds,
          title: title,
        );
    if (!ref.mounted) return null;
    final current = state.value ?? <ConversationSummaryDto>[];
    final updated = <ConversationSummaryDto>[
      for (final item in current)
        if (item.id != created.id) item,
      created,
    ];
    state = AsyncValue.data(_sorted(updated));
    return created;
  }

  void _handleEvent(CoreEvent event) {
    final current = state.value;
    if (current == null) return;

    switch (event) {
      case ConversationUpsertedEvent(:final conversation):
        final updated = <ConversationSummaryDto>[
          for (final item in current)
            if (item.id != conversation.id) item,
          conversation,
        ];
        state = AsyncValue.data(_sorted(updated));
      case ConversationRemovedEvent(:final conversationId):
        state = AsyncValue.data(
          current.where((item) => item.id != conversationId).toList(),
        );
      default:
        break;
    }
  }

  List<ConversationSummaryDto> _sorted(List<ConversationSummaryDto> items) {
    final copy = List<ConversationSummaryDto>.of(items);
    copy.sort((a, b) => (b.lastMessageAtMs ?? 0).compareTo(a.lastMessageAtMs ?? 0));
    return copy;
  }
}
