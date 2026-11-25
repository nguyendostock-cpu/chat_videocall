import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/widgets/call/group_call_dialogs.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/group_call_test_harness.dart';

class _MockCallSdk extends Mock implements ChatCallSdk {}

class _MockDesktopNotify extends Mock implements DesktopNotificationBridge {}

void main() {
  late GroupCallTestHarness harness;

  setUpAll(() {
    registerFallbackValue(CallMediaKindDto.video);
    registerFallbackValue(
      const CallMediaStateDto(
        micMuted: false,
        cameraEnabled: true,
        screenShareActive: false,
        audioFirstFallbackActive: false,
      ),
    );
  });

  setUp(() => harness = GroupCallTestHarness());
  tearDown(() => harness.dispose());

  group('BLK-G3-P3-03: Invite Candidates, Active Room Protection & P2P Release', () {
    test('callInviteCandidatesProvider returns real userIds and never conversationIds', () async {
      when(() => harness.coreSdk.listConversations(limit: 50)).thenAnswer(
        (_) async => const <ConversationSummaryDto>[
          ConversationSummaryDto(id: 'conv-dm-1', isGroup: false, title: 'Alice', unreadCount: 0),
        ],
      );
      when(() => harness.coreSdk.getConversationDetails('conv-dm-1')).thenAnswer(
        (_) async => const ConversationDetailDto(
          summary: ConversationSummaryDto(
            id: 'conv-dm-1',
            isGroup: false,
            title: 'Alice',
            unreadCount: 0,
          ),
          members: <ConversationMemberDto>[
            ConversationMemberDto(
              userId: 'u-local',
              username: 'local',
              displayName: 'Local User',
              role: MemberRoleDto.member,
            ),
            ConversationMemberDto(
              userId: 'u-alice-real',
              username: 'alice',
              displayName: 'Alice Nguyễn',
              role: MemberRoleDto.member,
            ),
          ],
        ),
      );

      final container = harness.createContainer();
      addTearDown(container.dispose);
      await container.read(conversationListProvider.future);
      final candidates = await container.read(callInviteCandidatesProvider.future);
      expect(candidates.map((c) => c.userId), const <String>['u-alice-real']);
      expect(candidates.any((c) => c.userId == 'conv-dm-1'), isFalse);
    });

    testWidgets('showGroupCallInviteSheet in active SFU room never calls upgradeFromP2p/rollback',
        (tester) async {
      when(() => harness.gateway.joinGroupCall(conversationId: 'conv-active', videoEnabled: true))
          .thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'room-active',
          roomId: 'room-active',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt',
          participantUserIds: <String>['u-local', 'u-bob'],
        ),
      );
      when(
        () => harness.coreSdk.addConversationMembers(
          conversationId: 'conv-active',
          userIds: const <String>['u-new'],
        ),
      ).thenThrow(Exception('already member'));

      final container = harness.createContainer();
      addTearDown(container.dispose);
      await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
            conversationId: 'conv-active',
            roomTitle: 'Active SFU',
          );

      await tester.pumpWidget(
        UncontrolledProviderScope(
          container: container,
          child: MaterialApp(
            home: Scaffold(
              body: Consumer(
                builder: (ctx, ref, _) => FilledButton(
                  onPressed: () => showGroupCallInviteSheet(
                    context: ctx,
                    ref: ref,
                    conversationId: 'conv-active',
                    candidates: const <InviteCandidateItem>[
                      InviteCandidateItem(userId: 'u-new', displayName: 'New User', username: 'nu'),
                    ],
                    locale: L10nKeys.localeVi,
                  ),
                  child: const Text('OpenInvite'),
                ),
              ),
            ),
          ),
        ),
      );

      await tester.tap(find.text('OpenInvite'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('New User'));
      await tester.pump();
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callGroupInviteMore)).last);
      await tester.pumpAndSettle();

      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);
      expect(container.read(groupCallControllerProvider).roomId, 'room-active');
      verifyNever(
        () => harness.gateway.callUpgradeToSfu(
          callId: any(named: 'callId'),
          inviteUserIds: any(named: 'inviteUserIds'),
        ),
      );
    });

    test('releases legacy P2P CallController on SFU MEDIA_READY without emitting callHangup',
        () async {
      final callSdk = _MockCallSdk();
      final desktopNotify = _MockDesktopNotify();
      when(callSdk.watchCallEvents).thenAnswer((_) => const Stream<CallSignalEventDto>.empty());
      when(callSdk.getIceServers).thenAnswer(
        (_) async => const IceServersConfigDto(ttlSecs: 300, iceServers: <IceServerDto>[]),
      );
      when(
        () => callSdk.callStart1to1(
          conversationId: any(named: 'conversationId'),
          mediaKind: any(named: 'mediaKind'),
          sdpOffer: any(named: 'sdpOffer'),
        ),
      ).thenAnswer((_) async => 'p2p-call-9');
      when(() => harness.callKit.getVoipPushToken()).thenAnswer((_) async => null);
      when(
        () => harness.callKit.reportOutgoingCall(
          callId: any(named: 'callId'),
          calleeName: any(named: 'calleeName'),
          hasVideo: any(named: 'hasVideo'),
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callKit.actions).thenAnswer((_) => const Stream.empty());
      when(() => harness.androidCall.events).thenAnswer((_) => const Stream.empty());
      when(() => desktopNotify.events).thenAnswer((_) => const Stream.empty());
      when(
        () => harness.androidCall.registerTelecomConnection(
          callId: any(named: 'callId'),
          callerName: any(named: 'callerName'),
          isOutgoing: any(named: 'isOutgoing'),
        ),
      ).thenAnswer((_) async => true);
      when(
        () => harness.androidCall.startCallForegroundService(
          callId: any(named: 'callId'),
          hasVideo: any(named: 'hasVideo'),
          callerName: any(named: 'callerName'),
          isGroup: any(named: 'isGroup'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => harness.webRtc.createOffer(
          callId: any(named: 'callId'),
          videoEnabled: any(named: 'videoEnabled'),
          iceServers: any(named: 'iceServers'),
        ),
      ).thenAnswer(
        (_) async => const WebRtcSessionResult(sdp: 'v=0', localTextureId: 41, remoteTextureId: 42),
      );
      when(
        () => harness.gateway.callUpgradeToSfu(
          callId: 'p2p-call-9',
          inviteUserIds: const <String>['u-3'],
        ),
      ).thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'p2p-call-9',
          roomId: 'sfu-room-9',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt-9',
          participantUserIds: <String>['u-local', 'u-peer', 'u-3'],
        ),
      );

      final container = ProviderContainer(
        overrides: <Override>[
          sfuCallGatewayProvider.overrideWithValue(harness.gateway),
          chatCallSdkProvider.overrideWithValue(callSdk),
          webRtcMediaBridgeProvider.overrideWithValue(harness.webRtc),
          callKitBridgeProvider.overrideWithValue(harness.callKit),
          androidCallBridgeProvider.overrideWithValue(harness.androidCall),
          desktopNotificationBridgeProvider.overrideWithValue(desktopNotify),
          screenShareBridgeProvider.overrideWithValue(harness.screenShareBridge),
          chatCoreSdkProvider.overrideWithValue(harness.coreSdk),
        ],
      );
      addTearDown(container.dispose);

      // Start P2P call & upgrade to SFU (P2P remains active until MEDIA_READY)
      await container.read(callControllerProvider.notifier).startOutgoingCall(
            conversationId: 'conv-p2p',
            peerUserId: 'u-peer',
            peerDisplayName: 'Peer',
            mediaKind: CallMediaKind.video,
          );
      final ok = await container.read(groupCallControllerProvider.notifier).upgradeFromP2p(
        p2pCallId: 'p2p-call-9',
        conversationId: 'conv-p2p',
        roomTitle: 'Peer',
        inviteUserIds: const <String>['u-3'],
      );
      expect(ok, isTrue);
      expect(container.read(callControllerProvider).phase, isNot(CallUiPhase.idle));

      // MEDIA_READY arrives -> P2P CallController released without callHangup
      harness.sfuEvents.add(const SfuEventEnvelope(roomId: 'sfu-room-9', eventType: 'MEDIA_READY'));
      await Future<void>.delayed(Duration.zero);

      expect(container.read(callControllerProvider).phase, CallUiPhase.idle);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);
      verify(() => harness.webRtc.disposeRendererTextures(const <int>[41, 42])).called(1);
      verify(() => harness.webRtc.disposeSession(callId: 'p2p-call-9')).called(1);
      verifyNever(
        () => callSdk.callHangup(callId: any(named: 'callId'), reason: any(named: 'reason')),
      );
    });
  });
}
