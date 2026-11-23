import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Tracks the conversation ID currently open in the foreground chat screen (`US-023`).
final activeConversationIdProvider = NotifierProvider<ActiveConversationController, String?>(
  ActiveConversationController.new,
);

/// Tracks whether Do Not Disturb (DND) is enabled on this client (`US-023`).
final dndEnabledProvider = NotifierProvider<DndEnabledController, bool>(
  DndEnabledController.new,
);

/// Tracks whether the application window is currently in the foreground (`US-023`).
final appIsForegroundProvider = NotifierProvider<AppIsForegroundController, bool>(
  AppIsForegroundController.new,
);

class ActiveConversationController extends Notifier<String?> {
  @override
  String? build() => null;

  void setActive(String? conversationId) {
    state = conversationId;
  }
}

class DndEnabledController extends Notifier<bool> {
  @override
  bool build() => false;

  void setEnabled(bool enabled) {
    state = enabled;
  }
}

class AppIsForegroundController extends Notifier<bool> {
  @override
  bool build() => true;

  void setForeground(bool isForeground) {
    state = isForeground;
  }
}
