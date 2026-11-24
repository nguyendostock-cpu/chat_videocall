import 'dart:async';

import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Per-conversation E2EE, Safety Number 60-digit verification, Key Change, and Desync controller.
final e2eeControllerProvider =
    NotifierProvider.autoDispose.family<E2eeController, ConversationE2eeState, String>(
  E2eeController.new,
);

class E2eeController extends Notifier<ConversationE2eeState> {
  E2eeController(this.conversationId);

  final String conversationId;
  final Map<String, int> _lastResyncAttemptMs = <String, int>{};

  static const int _resyncCooldownMs = 3000;

  @override
  ConversationE2eeState build() {
    unawaited(Future<void>.microtask(refresh));
    return ConversationE2eeState(conversationId: conversationId, isLoading: true);
  }

  Future<void> refresh() async {
    state = state.copyWith(isLoading: true, clearError: true);
    try {
      final loaded = await ref.read(e2eeGatewayProvider).getConversationSecurity(conversationId);
      if (!ref.mounted) return;
      state = loaded.copyWith(isLoading: false, clearError: true);
    } on UnimplementedError {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, clearError: true);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<bool> setE2eeEnabled(bool enabled) async {
    if (state.isToggling || state.isOffline) return false;
    state = state.copyWith(isToggling: true, clearError: true);
    try {
      await ref.read(e2eeGatewayProvider).setConversationE2eeEnabled(
            conversationId: conversationId,
            enabled: enabled,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(
        enabled: enabled,
        sframeEnabled: enabled,
        isToggling: false,
        clearError: true,
      );
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(isToggling: false, errorMessage: resolveCoreErrorMessage(error));
      return false;
    }
  }

  Future<SafetyNumberView?> loadSafetyNumber(String peerUserId) async {
    state = state.copyWith(
      isLoadingSafetyNumber: true,
      matchStatus: SafetyNumberMatchStatus.none,
      clearError: true,
    );
    try {
      final safety = await ref.read(e2eeGatewayProvider).getSafetyNumber(
            conversationId: conversationId,
            peerUserId: peerUserId,
          );
      if (!ref.mounted) return null;
      state = state.copyWith(
        isLoadingSafetyNumber: false,
        safetyNumbers: _upsertSafetyNumber(state.safetyNumbers, safety),
        clearError: true,
      );
      return safety;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = state.copyWith(
        isLoadingSafetyNumber: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return null;
    }
  }

  Future<bool> verifySafetyNumberDigits({
    required String peerUserId,
    required String rawInput,
  }) async {
    final parsedGroups = SafetyNumberView.parse12Groups(rawInput);
    final current = state.safetyNumbers.where((s) => s.peerUserId == peerUserId).firstOrNull;
    if (current == null || parsedGroups.isEmpty || parsedGroups.join() != current.digits60) {
      state = state.copyWith(
        matchStatus: SafetyNumberMatchStatus.mismatched,
        errorMessage: L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMismatch),
      );
      return false;
    }
    return markSafetyNumberVerified(peerUserId);
  }

  Future<bool> markSafetyNumberVerified(String peerUserId) async {
    state = state.copyWith(isLoadingSafetyNumber: true, clearError: true);
    try {
      final updated = await ref.read(e2eeGatewayProvider).markSafetyNumberVerified(
            conversationId: conversationId,
            peerUserId: peerUserId,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoadingSafetyNumber: false,
        safetyNumbers: _upsertSafetyNumber(state.safetyNumbers, updated),
        activeKeyChanges: state.activeKeyChanges.where((k) => k.peerUserId != peerUserId).toList(),
        matchStatus: SafetyNumberMatchStatus.matched,
        clearError: true,
      );
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoadingSafetyNumber: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  Future<bool> acceptKeyChange(String peerUserId) async {
    state = state.copyWith(clearError: true);
    try {
      await ref.read(e2eeGatewayProvider).acceptPeerKeyChange(
            conversationId: conversationId,
            peerUserId: peerUserId,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(
        activeKeyChanges: state.activeKeyChanges.where((k) => k.peerUserId != peerUserId).toList(),
      );
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
      return false;
    }
  }

  /// Requests key resynchronization for a desynced message with a `3s` anti-spam cooldown.
  Future<bool> requestResync(String messageId, {int? nowMs}) async {
    final currentMs = nowMs ?? DateTime.now().millisecondsSinceEpoch;
    final lastAttempt = _lastResyncAttemptMs[messageId];
    if (state.resyncingMessageIds.contains(messageId) ||
        (lastAttempt != null && currentMs - lastAttempt < _resyncCooldownMs)) {
      return false;
    }
    _lastResyncAttemptMs[messageId] = currentMs;
    final nextResyncing = Set<String>.of(state.resyncingMessageIds)..add(messageId);
    state = state.copyWith(resyncingMessageIds: nextResyncing, clearError: true);
    try {
      final recovered = await ref.read(e2eeGatewayProvider).requestE2eeResync(
            conversationId: conversationId,
            messageId: messageId,
          );
      if (!ref.mounted) return false;
      final afterResyncing = Set<String>.of(state.resyncingMessageIds)..remove(messageId);
      final afterDesync = Set<String>.of(state.desyncMessageIds);
      if (recovered) {
        afterDesync.remove(messageId);
      }
      state = state.copyWith(
        resyncingMessageIds: afterResyncing,
        desyncMessageIds: afterDesync,
      );
      return recovered;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      final afterResyncing = Set<String>.of(state.resyncingMessageIds)..remove(messageId);
      state = state.copyWith(
        resyncingMessageIds: afterResyncing,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  void applyKeyChangedNotice(E2eeKeyChangeNotice notice) {
    if (notice.conversationId != conversationId) return;
    final targetPeerId = notice.peerUserId;
    final filtered = state.activeKeyChanges.where((k) => k.peerUserId != targetPeerId).toList();
    state = state.copyWith(activeKeyChanges: <E2eeKeyChangeNotice>[...filtered, notice]);
  }

  void markMessageDesynced(String messageId) {
    final next = Set<String>.of(state.desyncMessageIds)..add(messageId);
    state = state.copyWith(desyncMessageIds: next);
  }

  void markMessageResynced(String messageId) {
    final nextDesync = Set<String>.of(state.desyncMessageIds)..remove(messageId);
    final nextResyncing = Set<String>.of(state.resyncingMessageIds)..remove(messageId);
    state = state.copyWith(
      desyncMessageIds: nextDesync,
      resyncingMessageIds: nextResyncing,
    );
  }

  void clearMatchFeedback() {
    state = state.copyWith(matchStatus: SafetyNumberMatchStatus.none, clearError: true);
  }

  List<SafetyNumberView> _upsertSafetyNumber(
    List<SafetyNumberView> existing,
    SafetyNumberView updated,
  ) {
    final idx = existing.indexWhere((item) => item.peerUserId == updated.peerUserId);
    if (idx < 0) return <SafetyNumberView>[...existing, updated];
    final next = List<SafetyNumberView>.of(existing);
    next[idx] = updated;
    return next;
  }
}
