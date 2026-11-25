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
  final List<CoreEvent> _pendingEvents = <CoreEvent>[];

  @override
  Future<List<ConversationSummaryDto>> build() async {
    _pendingEvents.clear();
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final event)) {
        _handleEvent(event);
      }
    });
    final items = await ref.watch(chatCoreSdkProvider).listConversations(limit: 50);
    return _sorted(_drainPendingEvents(items));
  }

  Future<void> refresh() async {
    _pendingEvents.clear();
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(() async {
      final items = await ref.read(chatCoreSdkProvider).listConversations(limit: 50);
      return _sorted(_drainPendingEvents(items));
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
    if (event is! ConversationUpsertedEvent && event is! ConversationRemovedEvent) {
      return;
    }
    final current = state.value;
    if (current == null) {
      _pendingEvents.add(event);
      return;
    }
    state = AsyncValue.data(_sorted(_applyEventToList(current, event)));
  }

  List<ConversationSummaryDto> _drainPendingEvents(List<ConversationSummaryDto> base) {
    if (_pendingEvents.isEmpty) {
      return base;
    }
    var merged = base;
    for (final event in _pendingEvents) {
      merged = _applyEventToList(merged, event);
    }
    _pendingEvents.clear();
    return merged;
  }

  List<ConversationSummaryDto> _applyEventToList(
    List<ConversationSummaryDto> current,
    CoreEvent event,
  ) {
    return switch (event) {
      ConversationUpsertedEvent(:final conversation) => <ConversationSummaryDto>[
          for (final item in current)
            if (item.id != conversation.id) item,
          conversation,
        ],
      ConversationRemovedEvent(:final conversationId) =>
        current.where((item) => item.id != conversationId).toList(),
      _ => current,
    };
  }

  List<ConversationSummaryDto> _sorted(List<ConversationSummaryDto> items) {
    final copy = List<ConversationSummaryDto>.of(items);
    copy.sort((a, b) {
      final byLastMsg = (b.lastMessageAtMs ?? 0).compareTo(a.lastMessageAtMs ?? 0);
      if (byLastMsg != 0) return byLastMsg;
      return a.id.compareTo(b.id);
    });
    return copy;
  }
}
