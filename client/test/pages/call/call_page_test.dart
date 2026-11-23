import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/call_event_bubble.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeCallController extends CallController {
  _FakeCallController(this.initialView);

  final CallSessionView initialView;
  bool acceptedWithVideo = false;
  bool declined = false;
  bool micToggled = false;
  bool cameraToggled = false;
  bool flippedCamera = false;
  bool audioRouted = false;
  bool hungUp = false;

  @override
  CallSessionView build() => initialView;

  @override
  Future<void> acceptIncomingCall({required bool withVideo}) async {
    acceptedWithVideo = withVideo;
  }

  @override
  Future<void> declineIncomingCall({String reason = 'DECLINED'}) async {
    declined = true;
  }

  @override
  Future<void> toggleMic() async {
    micToggled = true;
  }

  @override
  Future<void> toggleCamera() async {
    cameraToggled = true;
  }

  @override
  Future<void> flipCamera() async {
    flippedCamera = true;
  }

  @override
  Future<void> cycleAudioRoute() async {
    audioRouted = true;
  }

  @override
  Future<void> hangup({String reason = 'NORMAL'}) async {
    hungUp = true;
  }
}

void main() {
  group('CallPage Widget', () {
    testWidgets(
      'should render incoming call accept audio, accept video, and decline actions',
      (tester) async {
        // Arrange
        final fakeController = _FakeCallController(
          const CallSessionView(
            callId: 'call-1',
            conversationId: 'conv-1',
            peerUserId: 'u-alice',
            peerDisplayName: 'Alice Nguyễn',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.incomingRinging,
            isIncoming: true,
            controls: CallMediaControlsState(cameraEnabled: true),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              callControllerProvider.overrideWith(() => fakeController),
            ],
            child: const MaterialApp(home: CallPage(callId: 'call-1')),
          ),
        );

        // Assert incoming UI
        expect(find.text('Alice Nguyễn'), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptAudio)), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo)), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callActionDecline)), findsOneWidget);

        // Act
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionDecline)));

        // Assert
        expect(fakeController.acceptedWithVideo, isTrue);
        expect(fakeController.declined, isTrue);
      },
    );

    testWidgets(
      'should render Texture widgets, Audio-First banner, ICE Reconnecting banner, and controls',
      (tester) async {
        // Arrange: active call with remote/local textures + reconnecting
        final activeController = _FakeCallController(
          const CallSessionView(
            callId: 'call-2',
            conversationId: 'conv-2',
            peerUserId: 'u-bob',
            peerDisplayName: 'Bob Trần',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.reconnecting,
            isIncoming: false,
            localTextureId: 101,
            remoteTextureId: 202,
            controls: CallMediaControlsState(
              cameraEnabled: true,
            ),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              callControllerProvider.overrideWith(() => activeController),
            ],
            child: const MaterialApp(home: CallPage(callId: 'call-2')),
          ),
        );

        // Assert zero-copy Texture widgets & ICE Reconnecting banner
        expect(find.byType(Texture), findsNWidgets(2));
        expect(find.text(L10nKeys.resolve(L10nKeys.callReconnectingBanner)), findsWidgets);

        // Act: tap controls
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionMute)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionFlipCamera)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionRouteEarpiece)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));

        expect(activeController.micToggled, isTrue);
        expect(activeController.flippedCamera, isTrue);
        expect(activeController.audioRouted, isTrue);
        expect(activeController.hungUp, isTrue);
      },
    );

    testWidgets(
      'should display Audio-First fallback banner and pause video textures',
      (tester) async {
        // Arrange Audio-First Fallback active
        final fallbackController = _FakeCallController(
          const CallSessionView(
            callId: 'call-2',
            conversationId: 'conv-2',
            peerUserId: 'u-bob',
            peerDisplayName: 'Bob Trần',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.active,
            isIncoming: false,
            localTextureId: 101,
            remoteTextureId: 202,
            controls: CallMediaControlsState(
              cameraEnabled: true,
              audioFirstFallbackActive: true,
            ),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              callControllerProvider.overrideWith(() => fallbackController),
            ],
            child: const MaterialApp(home: CallPage(callId: 'call-2')),
          ),
        );

        // Assert Audio-First banner shown and Textures paused
        expect(find.text(L10nKeys.resolve(L10nKeys.callAudioFirstBanner)), findsOneWidget);
        expect(find.byType(Texture), findsNothing);
      },
    );

    testWidgets('CallEventBubble should render completed and missed call events', (tester) async {
      // Arrange
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: Column(
              children: <Widget>[
                CallEventBubble(rawBody: '{"outcome":"completed","duration_secs":75}'),
                CallEventBubble(rawBody: 'MISSED'),
              ],
            ),
          ),
        ),
      );

      // Assert
      expect(find.text('Cuộc gọi · 01:15'), findsOneWidget);
      expect(find.text('Cuộc gọi nhỡ'), findsOneWidget);
    });
  });
}
