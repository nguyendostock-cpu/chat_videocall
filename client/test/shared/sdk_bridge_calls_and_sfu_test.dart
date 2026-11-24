import 'dart:async';

import 'package:chat_client/features/call/frb_sfu_call_gateway.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

void main() {
  setUpAll(registerFrbFallbackValues);

  group('FrbChatCoreSdk Phase 2 ChatCallSdk & Phase 3 SFU wiring', () {
    test('should map all Phase 2 call signaling, safety APIs, watchCallEvents & provider',
        () async {
      // Arrange
      final mockApi = MockRustLibApi();
      final eventsCtrl = StreamController<frb_events.CoreEventEnvelope>();
      addTearDown(eventsCtrl.close);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => eventsCtrl.stream);
      when(mockApi.crateApiCallsGetIceServers).thenAnswer(
        (_) async => frb_calls.IceServersConfigDto(
          ttlSecs: BigInt.from(43200),
          iceServers: const <frb_calls.IceServerDto>[
            frb_calls.IceServerDto(
              urls: <String>['turns:turn.example:443?transport=tcp'],
              username: '1700000:u1',
              credential: 'cred',
            ),
          ],
        ),
      );
      when(
        () => mockApi.crateApiCallsCallStart1To1(
          convId: any(named: 'convId'),
          mediaKind: any(named: 'mediaKind'),
          sdpOffer: any(named: 'sdpOffer'),
        ),
      ).thenAnswer((_) async => 'call-42');
      when(
        () => mockApi.crateApiCallsCallAnswer(
          callId: any(named: 'callId'),
          sdpAnswer: any(named: 'sdpAnswer'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallReject(
          callId: any(named: 'callId'),
          reason: any(named: 'reason'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallHangup(
          callId: any(named: 'callId'),
          reason: any(named: 'reason'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallSendIceCandidate(
          callId: any(named: 'callId'),
          candidate: any(named: 'candidate'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallSendIceRestart(
          callId: any(named: 'callId'),
          sdp: any(named: 'sdp'),
          isAnswer: any(named: 'isAnswer'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallUpdateMediaState(
          callId: any(named: 'callId'),
          state: any(named: 'state'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsHandleIncomingCallPush(
          callId: any(named: 'callId'),
          conversationId: any(named: 'conversationId'),
          callerUserId: any(named: 'callerUserId'),
          callerDisplayName: any(named: 'callerDisplayName'),
          mediaKind: any(named: 'mediaKind'),
          createdAtMs: any(named: 'createdAtMs'),
          sdpOffer: any(named: 'sdpOffer'),
        ),
      ).thenAnswer((_) async {});
      when(() => mockApi.crateApiContactsReportAbuse(req: any(named: 'req')))
          .thenAnswer((_) async => 'rep-99');
      when(
        () => mockApi.crateApiAuthDeleteAccount(currentPassword: any(named: 'currentPassword')),
      ).thenAnswer((_) async {});

      final container = ProviderContainer(
        overrides: <Override>[buildFrbChatCoreSdkOverride(api: mockApi)],
      );
      addTearDown(container.dispose);

      // Act
      final coreSdk = container.read(chatCoreSdkProvider);
      final callSdk = container.read(chatCallSdkProvider);
      final callSignals = <CallSignalEventDto>[];
      final sub = callSdk.watchCallEvents().listen(callSignals.add);
      addTearDown(sub.cancel);

      final ice = await callSdk.getIceServers();
      final callId = await callSdk.callStart1to1(
        conversationId: 'conv-1',
        mediaKind: CallMediaKindDto.video,
        sdpOffer: 'v=0-offer',
      );
      await callSdk.callAnswer(callId: callId, sdpAnswer: 'v=0-ans');
      await callSdk.callSendIceCandidate(
        callId: callId,
        candidate: const IceCandidateDto(candidate: 'cand:1', sdpMid: '0', sdpMlineIndex: 0),
      );
      await callSdk.callSendIceRestart(callId: callId, sdp: 'v=0-restart', isAnswer: false);
      await callSdk.callUpdateMediaState(
        callId: callId,
        state: const CallMediaStateDto(
          micMuted: true,
          cameraEnabled: false,
          screenShareActive: false,
          audioFirstFallbackActive: true,
        ),
      );
      await callSdk.handleIncomingCallPush(
        callId: 'call-push-1',
        conversationId: 'conv-1',
        callerUserId: 'u-caller',
        callerDisplayName: 'Alice',
        mediaKind: CallMediaKindDto.audio,
        createdAtMs: 1700000500,
      );
      await callSdk.callReject(callId: 'call-push-1', reason: 'DECLINED');
      await callSdk.callHangup(callId: callId, reason: 'NORMAL');
      final reportId = await callSdk.reportAbuse(
        const AbuseReportInputDto(targetUserId: 'u-bad', reasonCode: 'SPAM'),
      );
      await callSdk.deleteAccount(currentPassword: 'pw-ok');

      eventsCtrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.callSignalReceived,
          callEvent: frb_calls.CallSignalEventDto(
            callId: 'call-42',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-ans"}',
          ),
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(identical(coreSdk, callSdk), isTrue);
      expect(ice.ttlSecs, 43200);
      expect(ice.iceServers.single.urls.single, contains('turns:'));
      expect(callId, 'call-42');
      expect(reportId, 'rep-99');
      expect(callSignals.single.eventType, 'ANSWER');
      expect(callSignals.single.callId, 'call-42');
    });

    test('Phase 3 SFU FRB bridge and FrbSfuCallGateway map join, control, viewport, and events',
        () async {
      // Arrange
      final mockApi = MockRustLibApi();
      final eventsCtrl = StreamController<frb_events.CoreEventEnvelope>();
      addTearDown(eventsCtrl.close);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => eventsCtrl.stream);
      when(
        () => mockApi.crateApiCallsCallJoinGroupSfu(
          conversationId: any(named: 'conversationId'),
          videoEnabled: any(named: 'videoEnabled'),
        ),
      ).thenAnswer(
        (_) async => frb_calls.SfuJoinInfoDto(
          callId: 'sfu-conv-g1',
          roomId: 'sfu-conv-g1',
          sfuEndpoint: 'wss://sfu.example',
          callJoinToken: 'jwt-group-1',
          expiresInSecs: BigInt.from(300),
          participantUserIds: const <String>['u-1', 'u-2', 'u-3'],
          canPublish: true,
          canScreenShare: true,
          sframeRequired: true,
        ),
      );
      when(
        () => mockApi.crateApiCallsCallUpgradeToSfu(
          callId: any(named: 'callId'),
          inviteUserIds: any(named: 'inviteUserIds'),
        ),
      ).thenAnswer(
        (_) async => frb_calls.SfuJoinInfoDto(
          callId: 'call-1to1',
          roomId: 'sfu-mbb-1',
          sfuEndpoint: 'wss://sfu.mbb',
          callJoinToken: 'jwt-mbb-1',
          expiresInSecs: BigInt.from(300),
          participantUserIds: const <String>['u-1', 'u-2', 'u-3'],
          canPublish: true,
          canScreenShare: true,
          sframeRequired: false,
        ),
      );
      when(
        () => mockApi.crateApiCallsSfuSendControl(
          roomId: any(named: 'roomId'),
          action: any(named: 'action'),
          jsonParams: any(named: 'jsonParams'),
        ),
      ).thenAnswer((_) async => '{"ok":true}');
      when(
        () => mockApi.crateApiCallsSfuUpdateViewport(
          roomId: any(named: 'roomId'),
          visibleProducerIds: any(named: 'visibleProducerIds'),
          isAppMinimized: any(named: 'isAppMinimized'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallLeaveGroupSfu(roomId: any(named: 'roomId')),
      ).thenAnswer((_) async {});

      final container = ProviderContainer(
        overrides: <Override>[buildFrbChatCoreSdkOverride(api: mockApi)],
      );
      addTearDown(container.dispose);

      // Act
      final callSdk = container.read(chatCallSdkProvider);
      final gateway = FrbSfuCallGateway(callSdk);
      final sfuEvents = <String>[];
      final sub =
          gateway.watchSfuEvents().listen((e) => sfuEvents.add('${e.eventType}:${e.peerUserId}'));
      addTearDown(sub.cancel);

      final joinInfo = await gateway.joinGroupCall(conversationId: 'conv-g1', videoEnabled: true);
      final mbbInfo =
          await gateway.callUpgradeToSfu(callId: 'call-1to1', inviteUserIds: const <String>['u-3']);
      final ctrlRes = await gateway.sfuSendControl(
        roomId: joinInfo.roomId,
        action: 'JOIN',
        params: const <String, Object?>{'device_id': 'dev-1'},
      );
      await gateway.sfuUpdateViewport(
        roomId: joinInfo.roomId,
        visibleProducerIds: const <String>['v1', 'v2'],
        isAppMinimized: false,
      );
      await gateway.leaveGroupCall(roomId: joinInfo.roomId);

      eventsCtrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.sfuEventReceived,
          roomId: 'sfu-conv-g1',
          sfuEventType: 'PEER_KICKED',
          sfuPeerUserId: 'u-3',
          sfuJsonPayload: '{}',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(joinInfo.roomId, 'sfu-conv-g1');
      expect(joinInfo.participantUserIds, hasLength(3));
      expect(joinInfo.sframeRequired, isTrue);
      expect(mbbInfo.roomId, 'sfu-mbb-1');
      expect(mbbInfo.sframeRequired, isFalse);
      expect(ctrlRes, '{"ok":true}');
      expect(sfuEvents, const <String>['PEER_KICKED:u-3']);
    });
  });
}
