import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Abstract E2EE / SFrame gateway decoupling Wave 2 UI (`WP-39`) from Wave 3 FRB (`WP-40`).
abstract interface class E2eeGateway {
  Future<ConversationE2eeState> getConversationSecurity(String conversationId);

  Future<void> setConversationE2eeEnabled({
    required String conversationId,
    required bool enabled,
  });

  Future<SafetyNumberView> getSafetyNumber({
    required String conversationId,
    required String peerUserId,
  });

  Future<SafetyNumberView> markSafetyNumberVerified({
    required String conversationId,
    required String peerUserId,
  });

  Future<void> acceptPeerKeyChange({
    required String conversationId,
    required String peerUserId,
  });

  Future<bool> requestE2eeResync({
    required String conversationId,
    required String messageId,
  });

  Future<int> ingestIosNseSpool();

  Future<SframeKeyMaterial?> deriveSframeKey({
    required String roomId,
    required String conversationId,
    required int keyEpoch,
  });
}

/// Default standalone Wave 2 fallback until Wave 3 (`WP-40`) wires FRB v2 E2EE APIs.
class FallbackE2eeGateway implements E2eeGateway {
  const FallbackE2eeGateway();

  @override
  Future<ConversationE2eeState> getConversationSecurity(String conversationId) async {
    return ConversationE2eeState(conversationId: conversationId);
  }

  @override
  Future<void> setConversationE2eeEnabled({
    required String conversationId,
    required bool enabled,
  }) {
    return Future<void>.error(
      UnimplementedError('setConversationE2eeEnabled requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<SafetyNumberView> getSafetyNumber({
    required String conversationId,
    required String peerUserId,
  }) {
    return Future<SafetyNumberView>.error(
      UnimplementedError('getSafetyNumber requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<SafetyNumberView> markSafetyNumberVerified({
    required String conversationId,
    required String peerUserId,
  }) {
    return Future<SafetyNumberView>.error(
      UnimplementedError('markSafetyNumberVerified requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<void> acceptPeerKeyChange({
    required String conversationId,
    required String peerUserId,
  }) {
    return Future<void>.error(
      UnimplementedError('acceptPeerKeyChange requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<bool> requestE2eeResync({
    required String conversationId,
    required String messageId,
  }) {
    return Future<bool>.error(
      UnimplementedError('requestE2eeResync requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<int> ingestIosNseSpool() async => 0;

  @override
  Future<SframeKeyMaterial?> deriveSframeKey({
    required String roomId,
    required String conversationId,
    required int keyEpoch,
  }) async =>
      null;
}

/// Riverpod provider exposing [E2eeGateway]; overridden by `WP-40` and unit/widget tests.
final e2eeGatewayProvider = Provider<E2eeGateway>(
  (ref) => const FallbackE2eeGateway(),
);
