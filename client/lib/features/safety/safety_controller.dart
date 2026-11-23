import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// State for Store Safety actions (`ReportAbuseDialog`, `DeleteAccountDialog`, `US-006`).
class SafetyState {
  const SafetyState({
    this.isSubmitting = false,
    this.errorMessage,
    this.lastReportId,
  });

  final bool isSubmitting;
  final String? errorMessage;
  final String? lastReportId;
}

/// Controller for reporting abuse, blocking the reported user, and deleting the account (`US-006`).
final safetyControllerProvider = NotifierProvider.autoDispose<SafetyController, SafetyState>(
  SafetyController.new,
);

class SafetyController extends Notifier<SafetyState> {
  @override
  SafetyState build() => const SafetyState();

  Future<String?> submitReport({
    required AbuseReasonCode reason,
    String? targetUserId,
    String? conversationId,
    String? messageId,
    String? details,
  }) async {
    state = const SafetyState(isSubmitting: true);
    try {
      final trimmedDetails = details?.trim();
      final reportId = await ref.read(chatCallSdkProvider).reportAbuse(
            AbuseReportInputDto(
              reasonCode: reason.wireCode,
              targetUserId: targetUserId,
              conversationId: conversationId,
              messageId: messageId,
              details: trimmedDetails == null || trimmedDetails.isEmpty ? null : trimmedDetails,
            ),
          );
      if (!ref.mounted) return null;
      state = SafetyState(lastReportId: reportId);
      return reportId;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = SafetyState(errorMessage: resolveCoreErrorMessage(error));
      return null;
    }
  }

  Future<bool> blockReportedUser(String userId) async {
    state = const SafetyState(isSubmitting: true);
    try {
      await ref.read(chatCoreSdkProvider).blockUser(userId);
      if (!ref.mounted) return false;
      state = const SafetyState();
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = SafetyState(errorMessage: resolveCoreErrorMessage(error));
      return false;
    }
  }

  /// Deletes the account on the server and ONLY clears local session when server returns OK.
  Future<bool> deleteAccount(String currentPassword) async {
    state = const SafetyState(isSubmitting: true);
    try {
      await ref.read(chatCallSdkProvider).deleteAccount(currentPassword: currentPassword);
      if (!ref.mounted) return false;
      ref.read(sessionProvider.notifier).clearSession();
      state = const SafetyState();
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = SafetyState(errorMessage: resolveCoreErrorMessage(error));
      return false;
    }
  }
}
