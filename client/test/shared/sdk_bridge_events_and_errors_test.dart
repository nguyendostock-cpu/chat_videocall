import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

void main() {
  setUpAll(registerFrbFallbackValues);

  group('FrbChatCoreSdk event stream & all 13 CoreEventKind mappings', () {
    test('should stream all 10 CoreEvent variants and invoke 3 side-channel callbacks', () async {
      // Arrange
      final mockApi = MockRustLibApi();
      final controller = StreamController<frb_events.CoreEventEnvelope>();
      addTearDown(controller.close);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => controller.stream);

      String? capturedToken;
      CallSignalNotification? capturedCall;
      SfuEventNotification? capturedSfu;
      final sdk = FrbChatCoreSdk(
        api: mockApi,
        onSecretStoreSaveRequested: (token) => capturedToken = token,
        onCallSignalReceived: (event) => capturedCall = event,
        onSfuEventReceived: (event) => capturedSfu = event,
      );

      final received = <CoreEvent>[];
      final sub = sdk.events.listen(received.add);
      addTearDown(sub.cancel);

      // Act: emit all 13 CoreEventKind envelopes
      final envelopes = <frb_events.CoreEventEnvelope>[
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.connectionStateChanged,
          state: frb_dto.ConnectionStateDto.connected,
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.forceLoggedOut,
          errorCode: frb_err.CoreErrorCode.sessionRevoked,
          userHintKey: L10nKeys.errorSessionRevoked,
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.conversationUpserted,
          conversation: sampleFrbConversation(),
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.conversationRemoved,
          conversationId: 'conv-1',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.conversationMembersChanged,
          conversationId: 'conv-1',
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.messageUpserted,
          message: sampleFrbMessage(),
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.messageRevoked,
          conversationId: 'conv-1',
          serverMsgId: 'srv-1',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.timelineMarkerInserted,
          conversationId: 'conv-1',
          markerKind: frb_dto.TimelineMarkerKindDto.syncGapExpired,
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.readReceiptUpdated,
          conversationId: 'conv-1',
          userId: 'u-2',
          lastReadSeqId: BigInt.from(77),
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.mediaTransferProgress,
          mediaId: 'med-1',
          transferredBytes: BigInt.from(2048),
          totalBytes: BigInt.from(4096),
          transferState: frb_dto.MediaTransferStateDto.completed,
          localPath: '/tmp/med.jpg',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.callSignalReceived,
          callEvent: frb_calls.CallSignalEventDto(
            callId: 'call-9',
            eventType: 'INVITE',
            payloadJson: '{"media":"VIDEO"}',
          ),
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.sfuEventReceived,
          roomId: 'room-3',
          sfuEventType: 'NEW_PRODUCER',
          sfuJsonPayload: '{"id":"p1"}',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.secretStoreSaveRequested,
          refreshToken: 'rt-rotated',
        ),
      ];
      for (final env in envelopes) {
        controller.add(env);
      }
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(frb_events.CoreEventKind.values, hasLength(13));
      expect(received, hasLength(10));
      expect((received[0] as ConnectionStateChangedEvent).state, ConnectionStateDto.connected);
      expect((received[1] as ForceLoggedOutEvent).code, CoreErrorCode.sessionRevoked);
      expect((received[2] as ConversationUpsertedEvent).conversation.id, 'conv-1');
      expect((received[3] as ConversationRemovedEvent).conversationId, 'conv-1');
      expect((received[4] as ConversationMembersChangedEvent).conversationId, 'conv-1');
      expect((received[5] as MessageUpsertedEvent).message.serverMsgId, 'srv-1');
      expect((received[6] as MessageRevokedEvent).serverMsgId, 'srv-1');
      expect(
        (received[7] as TimelineMarkerInsertedEvent).kind,
        TimelineMarkerKind.syncGapExpired,
      );
      expect((received[8] as ReadReceiptUpdatedEvent).lastReadSeqId, 77);
      expect((received[9] as MediaTransferProgressEvent).localPath, '/tmp/med.jpg');
      expect(capturedCall?.callId, 'call-9');
      expect(capturedSfu?.roomId, 'room-3');
      expect(capturedToken, 'rt-rotated');
    });
  });

  group('FrbChatCoreSdk error translation (all 17 CoreErrorCode variants)', () {
    test('should translate all 17 FRB CoreErrorCode values 1:1 and wrap unknown errors', () async {
      // Arrange
      final mockApi = MockRustLibApi();
      final sdk = FrbChatCoreSdk(api: mockApi);
      const expectedPairs = <(frb_err.CoreErrorCode, CoreErrorCode)>[
        (frb_err.CoreErrorCode.invalidInput, CoreErrorCode.invalidInput),
        (frb_err.CoreErrorCode.unauthenticated, CoreErrorCode.unauthenticated),
        (frb_err.CoreErrorCode.sessionRevoked, CoreErrorCode.sessionRevoked),
        (frb_err.CoreErrorCode.sessionCompromised, CoreErrorCode.sessionCompromised),
        (frb_err.CoreErrorCode.forbidden, CoreErrorCode.forbidden),
        (frb_err.CoreErrorCode.notFound, CoreErrorCode.notFound),
        (frb_err.CoreErrorCode.conflict, CoreErrorCode.conflict),
        (frb_err.CoreErrorCode.rateLimited, CoreErrorCode.rateLimited),
        (frb_err.CoreErrorCode.payloadTooLarge, CoreErrorCode.payloadTooLarge),
        (frb_err.CoreErrorCode.quotaExceeded, CoreErrorCode.quotaExceeded),
        (frb_err.CoreErrorCode.mediaExpired, CoreErrorCode.mediaExpired),
        (frb_err.CoreErrorCode.syncGapExpired, CoreErrorCode.syncGapExpired),
        (frb_err.CoreErrorCode.timelineEpochReset, CoreErrorCode.timelineEpochReset),
        (frb_err.CoreErrorCode.upgradeRequired, CoreErrorCode.upgradeRequired),
        (frb_err.CoreErrorCode.roomCapacityReached, CoreErrorCode.roomCapacityReached),
        (frb_err.CoreErrorCode.serviceUnavailable, CoreErrorCode.serviceUnavailable),
        (frb_err.CoreErrorCode.internal, CoreErrorCode.internal),
      ];

      // Act & Assert: verify every single one of the 17 error codes
      expect(frb_err.CoreErrorCode.values, hasLength(17));
      expect(expectedPairs, hasLength(17));
      for (final (frbCode, sdkCode) in expectedPairs) {
        when(mockApi.crateApiAuthGetAuthConfig).thenThrow(
          frb_err.CoreError(
            code: frbCode,
            isRetryable: frbCode == frb_err.CoreErrorCode.rateLimited,
            retryAfterMs: frbCode == frb_err.CoreErrorCode.rateLimited ? BigInt.from(3000) : null,
            userHintKey: L10nKeys.errorRateLimited,
          ),
        );

        await expectLater(
          sdk.getAuthConfig(),
          throwsA(
            isA<CoreError>()
                .having((e) => e.code, 'code', sdkCode)
                .having((e) => e.userHintKey, 'userHintKey', L10nKeys.errorRateLimited)
                .having(
                  (e) => e.retryAfterMs,
                  'retryAfterMs',
                  frbCode == frb_err.CoreErrorCode.rateLimited ? 3000 : null,
                ),
          ),
        );
      }

      // Act & Assert: unexpected raw exception maps safely to CoreErrorCode.internal
      when(mockApi.crateApiAuthGetAuthConfig).thenThrow(StateError('unexpected'));
      await expectLater(
        sdk.getAuthConfig(),
        throwsA(
          isA<CoreError>()
              .having((e) => e.code, 'code', CoreErrorCode.internal)
              .having((e) => e.userHintKey, 'userHintKey', L10nKeys.errorInternal),
        ),
      );

      // Direct mapper check preserves already-mapped CoreError instances
      const existing = CoreError(
        code: CoreErrorCode.mediaExpired,
        isRetryable: false,
        userHintKey: L10nKeys.errorMediaExpired,
      );
      expect(mapFrbError(existing), same(existing));
    });
  });
}
