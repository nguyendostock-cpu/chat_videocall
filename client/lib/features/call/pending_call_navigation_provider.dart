import 'package:flutter_riverpod/flutter_riverpod.dart';

/// One-shot call screen navigation request triggered by Android FGS notification `41001` tap.
class PendingCallNavigationRequest {
  const PendingCallNavigationRequest({
    required this.callId,
    required this.isGroup,
    required this.sequence,
  });

  final String callId;
  final bool isGroup;
  final int sequence;
}

/// Emits call-screen navigation intents when the user taps the ongoing call notification (`41001`).
final pendingCallNavigationProvider =
    NotifierProvider<PendingCallNavigationController, PendingCallNavigationRequest?>(
  PendingCallNavigationController.new,
);

class PendingCallNavigationController extends Notifier<PendingCallNavigationRequest?> {
  int _sequence = 0;

  @override
  PendingCallNavigationRequest? build() => null;

  void requestNavigation({required String callId, bool isGroup = false}) {
    if (callId.isEmpty) {
      return;
    }
    _sequence += 1;
    state = PendingCallNavigationRequest(
      callId: callId,
      isGroup: isGroup,
      sequence: _sequence,
    );
  }

  void clear() {
    state = null;
  }
}
