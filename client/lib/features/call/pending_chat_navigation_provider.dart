import 'package:flutter_riverpod/flutter_riverpod.dart';

/// One-shot navigation request triggered exclusively by an OS notification click (`BLK-G3-P2-02`).
class PendingChatNavigationRequest {
  const PendingChatNavigationRequest({
    required this.conversationId,
    required this.sequence,
  });

  final String conversationId;
  final int sequence;
}

/// Emits chat-room navigation intents from OS notification clicks without coupling to
/// [activeConversationIdProvider] updates triggered by normal `ChatRoomPage` lifecycle.
final pendingChatNavigationProvider =
    NotifierProvider<PendingChatNavigationController, PendingChatNavigationRequest?>(
  PendingChatNavigationController.new,
);

class PendingChatNavigationController extends Notifier<PendingChatNavigationRequest?> {
  int _sequence = 0;

  @override
  PendingChatNavigationRequest? build() => null;

  void requestNavigation(String conversationId) {
    if (conversationId.isEmpty) {
      return;
    }
    _sequence += 1;
    state = PendingChatNavigationRequest(
      conversationId: conversationId,
      sequence: _sequence,
    );
  }

  void clear() {
    state = null;
  }
}
