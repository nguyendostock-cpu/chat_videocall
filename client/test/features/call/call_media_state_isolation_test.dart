import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/call_signal_parser.dart';
import 'package:chat_client/features/call/group_call_local_media_actions.dart';
import 'package:chat_client/features/call/sfu_media_transport_session.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

class _MockSfuCallGateway extends Mock implements SfuCallGateway {}

void main() {
  setUpAll(registerCallFallbackValues);

  Future<void> startActiveVideoCall(
    CallTestHarness harness,
    CallController controller,
  ) async {
    when(harness.callSdk.getIceServers).thenAnswer(
      (_) async => const IceServersConfigDto(
        ttlSecs: 3600,
        iceServers: <IceServerDto>[
          IceServerDto(urls: <String>['stun:turn.example:3478']),
        ],
      ),
    );
    when(
      () => harness.webRtc.createOffer(
        callId: any(named: 'callId'),
        videoEnabled: true,
        iceServers: any(named: 'iceServers'),
      ),
    ).thenAnswer(
      (_) async => const WebRtcSessionResult(
        sdp: 'v=0-offer',
        localTextureId: 11,
        remoteTextureId: 22,
      ),
    );
    when(
      () => harness.callSdk.callStart1to1(
        conversationId: 'conv-iso-1',
        mediaKind: CallMediaKindDto.video,
        sdpOffer: 'v=0-offer',
      ),
    ).thenAnswer((_) async => 'call-iso-1');
    when(
      () => harness.webRtc.setRemoteDescription(
        callId: 'call-iso-1',
        sdp: any(named: 'sdp'),
        isOffer: any(named: 'isOffer'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => harness.webRtc.setMicMuted(
        callId: any(named: 'callId'),
        muted: any(named: 'muted'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => harness.webRtc.setCameraEnabled(
        callId: any(named: 'callId'),
        enabled: any(named: 'enabled'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => harness.callSdk.callUpdateMediaState(
        callId: any(named: 'callId'),
        state: any(named: 'state'),
      ),
    ).thenAnswer((_) async {});

    await controller.startOutgoingCall(
      conversationId: 'conv-iso-1',
      peerUserId: 'u-peer',
      peerDisplayName: 'Peer One',
      mediaKind: CallMediaKind.video,
    );
    await controller.handleSignalEvent(
      const CallSignalEventDto(
        callId: 'call-iso-1',
        eventType: 'ANSWER',
        payloadJson: '{"sdp_answer":"v=0-answer"}',
      ),
    );
  }

  group('CallMediaState isolation (1-1 P2P)', () {
    test(
      'should update only remoteMedia and keep local controls intact on MEDIA_STATE_UPDATE',
      () async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);
        final container = harness.createContainer();
        addTearDown(container.dispose);
        final controller = container.read(callControllerProvider.notifier);
        await startActiveVideoCall(harness, controller);

        // Act: peer mutes mic, turns off camera, starts screen share, enables audio-first
        await controller.handleSignalEvent(
          const CallSignalEventDto(
            callId: 'call-iso-1',
            eventType: 'MEDIA_STATE_UPDATE',
            payloadJson: '{"mic_muted":true,"camera_enabled":false,'
                '"screen_share_active":true,"audio_first_fallback_active":true}',
          ),
        );
        final afterFull = container.read(callControllerProvider);

        // Act: partial update with only cameraEnabled (camelCase) preserves other remote fields
        await controller.handleSignalEvent(
          const CallSignalEventDto(
            callId: 'call-iso-1',
            eventType: 'MEDIA_STATE_UPDATE',
            payloadJson: '{"cameraEnabled":true}',
          ),
        );
        final afterPartial = container.read(callControllerProvider);

        // Assert: local controls are never mutated by remote MEDIA_STATE_UPDATE
        expect(afterFull.controls.micMuted, isFalse);
        expect(afterFull.controls.cameraEnabled, isTrue);
        expect(afterFull.controls.screenShareActive, isFalse);
        expect(afterFull.controls.audioFirstFallbackActive, isFalse);

        expect(afterFull.remoteMedia.micMuted, isTrue);
        expect(afterFull.remoteMedia.cameraEnabled, isFalse);
        expect(afterFull.remoteMedia.screenShareActive, isTrue);
        expect(afterFull.remoteMedia.audioFirstFallbackActive, isTrue);

        expect(afterPartial.remoteMedia.micMuted, isTrue);
        expect(afterPartial.remoteMedia.cameraEnabled, isTrue);
        expect(afterPartial.remoteMedia.screenShareActive, isTrue);
        expect(afterPartial.remoteMedia.audioFirstFallbackActive, isTrue);
        expect(afterPartial.controls.micMuted, isFalse);
        expect(afterPartial.controls.cameraEnabled, isTrue);
      },
    );

    test('should ignore MEDIA_STATE_UPDATE for a mismatched callId', () async {
      // Arrange
      final harness = CallTestHarness();
      addTearDown(harness.dispose);
      final container = harness.createContainer();
      addTearDown(container.dispose);
      final controller = container.read(callControllerProvider.notifier);
      await startActiveVideoCall(harness, controller);

      // Act
      await controller.handleSignalEvent(
        const CallSignalEventDto(
          callId: 'call-other',
          eventType: 'MEDIA_STATE_UPDATE',
          payloadJson: '{"mic_muted":true,"camera_enabled":false}',
        ),
      );

      // Assert
      final state = container.read(callControllerProvider);
      expect(state.remoteMedia.micMuted, isFalse);
      expect(state.remoteMedia.cameraEnabled, isTrue);
    });

    test(
      'should update only local controls and keep remoteMedia intact on local toggles',
      () async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);
        final container = harness.createContainer();
        addTearDown(container.dispose);
        final controller = container.read(callControllerProvider.notifier);
        await startActiveVideoCall(harness, controller);

        // Act
        await controller.toggleMic();
        await controller.toggleCamera();

        // Assert
        final state = container.read(callControllerProvider);
        expect(state.controls.micMuted, isTrue);
        expect(state.controls.cameraEnabled, isFalse);
        expect(state.remoteMedia.micMuted, isFalse);
        expect(state.remoteMedia.cameraEnabled, isTrue);
        expect(state.remoteMedia.screenShareActive, isFalse);
        expect(state.remoteMedia.audioFirstFallbackActive, isFalse);
      },
    );

    test('should toggle only local audioFirstFallbackActive on AUDIO_FIRST_FALLBACK', () async {
      // Arrange
      final harness = CallTestHarness();
      addTearDown(harness.dispose);
      final container = harness.createContainer();
      addTearDown(container.dispose);
      final controller = container.read(callControllerProvider.notifier);
      await startActiveVideoCall(harness, controller);

      // Act 1: payload also contains mic_muted/camera_enabled which must NOT overwrite local state
      await controller.handleSignalEvent(
        const CallSignalEventDto(
          callId: 'call-iso-1',
          eventType: 'AUDIO_FIRST_FALLBACK',
          payloadJson:
              '{"audio_first_fallback_active":true,"mic_muted":true,"camera_enabled":false}',
        ),
      );
      final duringFallback = container.read(callControllerProvider);

      // Act 2: fallback cleared
      await controller.handleSignalEvent(
        const CallSignalEventDto(
          callId: 'call-iso-1',
          eventType: 'AUDIO_FIRST_FALLBACK',
          payloadJson: '{"audio_first_fallback_active":false}',
        ),
      );
      final afterFallback = container.read(callControllerProvider);

      // Assert
      expect(duringFallback.controls.audioFirstFallbackActive, isTrue);
      expect(duringFallback.controls.micMuted, isFalse);
      expect(duringFallback.controls.cameraEnabled, isTrue);
      expect(duringFallback.remoteMedia.audioFirstFallbackActive, isFalse);
      expect(afterFallback.controls.audioFirstFallbackActive, isFalse);
    });

    test(
      'should initialize remoteMedia on incoming invite and preserve it on duplicate invite',
      () async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);
        final container = harness.createContainer();
        addTearDown(container.dispose);
        final controller = container.read(callControllerProvider.notifier);

        // Act 1: initial incoming video invite
        await controller.handleSignalEvent(
          const CallSignalEventDto(
            callId: 'call-in-1',
            eventType: 'INCOMING_INVITE',
            payloadJson: '{"conversation_id":"conv-1","caller_user_id":"u-a",'
                '"caller_display_name":"Alice","media_kind":"VIDEO"}',
          ),
        );
        final initial = container.read(callControllerProvider);

        // Act 2: peer mutes mic, then duplicate invite arrives for same active callId
        await controller.handleSignalEvent(
          const CallSignalEventDto(
            callId: 'call-in-1',
            eventType: 'MEDIA_STATE_UPDATE',
            payloadJson: '{"mic_muted":true,"screen_share_active":true}',
          ),
        );
        await controller.handleSignalEvent(
          const CallSignalEventDto(
            callId: 'call-in-1',
            eventType: 'INCOMING_INVITE',
            payloadJson: '{"conversation_id":"conv-1","caller_user_id":"u-a",'
                '"caller_display_name":"Alice Updated","media_kind":"VIDEO"}',
          ),
        );
        final afterDuplicate = container.read(callControllerProvider);

        // Assert
        expect(initial.remoteMedia.cameraEnabled, isTrue);
        expect(afterDuplicate.peerDisplayName, 'Alice Updated');
        expect(afterDuplicate.remoteMedia.micMuted, isTrue);
        expect(afterDuplicate.remoteMedia.screenShareActive, isTrue);
        expect(afterDuplicate.remoteMedia.cameraEnabled, isTrue);
      },
    );

    test('should parse screen_share_active in snake_case and camelCase', () {
      // Arrange & Act
      final snake = ParsedCallSignalPayload.parse('{"screen_share_active":true}');
      final camel = ParsedCallSignalPayload.parse('{"screenShareActive":false}');

      // Assert
      expect(snake.screenShareActive, isTrue);
      expect(camel.screenShareActive, isFalse);
    });
  });

  group('GroupCallLocalMediaActions.toggleMic', () {
    test(
      'should sync isMuted only for local participant without modifying remote participants',
      () async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);
        final gateway = _MockSfuCallGateway();
        when(
          () => harness.webRtc.setMicMuted(
            callId: any(named: 'callId'),
            muted: any(named: 'muted'),
          ),
        ).thenAnswer((_) async {});

        var state = const GroupCallSessionState(
          callId: 'g-call-1',
          roomId: 'room-1',
          conversationId: 'conv-group-1',
          roomTitle: 'Team Sync',
          phase: GroupCallPhase.active,
          localControls: CallMediaControlsState(),
          participants: <SfuParticipantView>[
            SfuParticipantView(userId: 'u-me', displayName: 'Me', isLocal: true),
            SfuParticipantView(userId: 'u-peer-1', displayName: 'Peer 1'),
            SfuParticipantView(userId: 'u-peer-2', displayName: 'Peer 2', isMuted: true),
          ],
        );

        final actions = GroupCallLocalMediaActions(
          gateway: gateway,
          webRtc: harness.webRtc,
          callSdk: harness.callSdk,
          coreSdk: harness.coreSdk,
          transportSession: SfuMediaTransportSession(),
          isMounted: () => true,
          readState: () => state,
          writeState: (next) => state = next,
          readMediaId: () => 'room-1',
          onScheduleViewportSync: () {},
        );

        // Act: mute local mic
        await actions.toggleMic();
        final mutedState = state;

        // Act: unmute local mic
        await actions.toggleMic();
        final unmutedState = state;

        // Assert
        expect(mutedState.localControls.micMuted, isTrue);
        expect(mutedState.participants[0].isMuted, isTrue);
        expect(mutedState.participants[1].isMuted, isFalse);
        expect(mutedState.participants[2].isMuted, isTrue);

        expect(unmutedState.localControls.micMuted, isFalse);
        expect(unmutedState.participants[0].isMuted, isFalse);
        expect(unmutedState.participants[1].isMuted, isFalse);
        expect(unmutedState.participants[2].isMuted, isTrue);
      },
    );
  });

  group('AppRoutes.callPath & Call L10n keys', () {
    test('should append ?group=1 only when isGroup is true', () {
      // Arrange & Act
      final p2pPath = AppRoutes.callPath('call/123');
      final groupPath = AppRoutes.callPath('call/123', isGroup: true);

      // Assert
      expect(p2pPath, '/calls/call%2F123');
      expect(groupPath, '/calls/call%2F123?group=1');
    });

    test('should resolve all 7 new call L10n keys in VI and EN', () {
      // Arrange
      const expected = <String, (String, String)>{
        L10nKeys.callActionMinimize: ('Thu nhỏ cuộc gọi', 'Minimize call'),
        L10nKeys.callActionReturnToCall: ('Quay lại cuộc gọi', 'Return to call'),
        L10nKeys.callBannerTapToReturn: (
          'Chạm để quay lại cuộc gọi',
          'Tap to return to call',
        ),
        L10nKeys.callBannerOtherCallActive: (
          'Bạn đang trong một cuộc gọi khác',
          'Another call is currently active',
        ),
        L10nKeys.callRemoteMicMuted: ('Đối phương đã tắt mic', 'Peer muted mic'),
        L10nKeys.callRemoteCameraOff: (
          'Đối phương đã tắt camera',
          'Peer turned off camera',
        ),
        L10nKeys.callRemoteAudioFirst: (
          'Đối phương chỉ dùng âm thanh',
          'Peer is in audio-only mode',
        ),
      };

      // Act & Assert
      for (final entry in expected.entries) {
        expect(L10nKeys.resolve(entry.key), entry.value.$1);
        expect(L10nKeys.resolve(entry.key, locale: L10nKeys.localeEn), entry.value.$2);
      }
    });
  });
}
