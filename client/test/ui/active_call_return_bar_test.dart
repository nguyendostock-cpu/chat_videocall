import 'package:chat_client/app/router.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/pages/call/group_call_page.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/contacts/contacts_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:mocktail/mocktail.dart';

class _MockCoreSdk extends Mock implements ChatCoreSdk {}

class _FakeCallController extends CallController {
  _FakeCallController(this.initial);

  final CallSessionView initial;
  int micToggleCount = 0;
  int hangupCount = 0;
  int startOutgoingCount = 0;
  CallMediaKind? lastOutgoingKind;

  @override
  CallSessionView build() => initial;

  void emit(CallSessionView next) => state = next;

  @override
  Future<void> toggleMic() async {
    micToggleCount++;
    state = state.copyWith(controls: state.controls.copyWith(micMuted: !state.controls.micMuted));
  }

  @override
  Future<void> hangup({String reason = 'NORMAL'}) async {
    hangupCount++;
    state = state.copyWith(phase: CallUiPhase.ended, endReason: reason);
  }

  @override
  Future<String?> startOutgoingCall({
    required String conversationId,
    required String peerUserId,
    required String peerDisplayName,
    required CallMediaKind mediaKind,
  }) async {
    startOutgoingCount++;
    lastOutgoingKind = mediaKind;
    state = CallSessionView(
      callId: 'call-new-$startOutgoingCount',
      conversationId: conversationId,
      peerUserId: peerUserId,
      peerDisplayName: peerDisplayName,
      mediaKind: mediaKind,
      phase: CallUiPhase.outgoingRinging,
      isIncoming: false,
      controls: CallMediaControlsState(cameraEnabled: mediaKind == CallMediaKind.video),
      remoteMedia: RemoteCallMediaState(cameraEnabled: mediaKind == CallMediaKind.video),
    );
    return state.callId;
  }
}

class _FakeGroupCallController extends GroupCallController {
  _FakeGroupCallController(this.initial);

  final GroupCallSessionState initial;
  int micToggleCount = 0;
  int leaveCount = 0;

  @override
  GroupCallSessionState build() => initial;

  void emit(GroupCallSessionState next) => state = next;

  @override
  Future<void> toggleMic() async {
    micToggleCount++;
    state = state.copyWith(
      localControls: state.localControls.copyWith(micMuted: !state.localControls.micMuted),
    );
  }

  @override
  Future<void> leaveCall() async {
    leaveCount++;
    state = state.copyWith(phase: GroupCallPhase.ended);
  }

  @override
  void setViewportProfile(SfuViewportProfile profile) {
    state = state.copyWith(viewportProfile: profile);
  }
}

class _FakeConversationListController extends ConversationListController {
  _FakeConversationListController(this._items);

  final List<ConversationSummaryDto> _items;

  @override
  Future<List<ConversationSummaryDto>> build() async => _items;

  @override
  Future<ConversationSummaryDto?> createConversation({
    required bool isGroup,
    required List<String> memberUserIds,
    String? title,
  }) async {
    return ConversationSummaryDto(
      id: 'conv-direct-${memberUserIds.first}',
      isGroup: isGroup,
      title: title ?? 'Minh Anh',
      unreadCount: 0,
    );
  }
}

class _FakeUserSearchController extends UserSearchController {
  _FakeUserSearchController(this._results);

  final List<UserProfileDto> _results;

  @override
  UserSearchState build() => UserSearchState(results: _results);
}

class _FakeMyProfileController extends MyProfileController {
  @override
  Future<UserProfileDto> build() async =>
      const UserProfileDto(id: 'u-me', username: 'me', displayName: 'Tôi');
}

class _FakeBlockedUsersController extends BlockedUsersController {
  @override
  Future<List<BlockedUserDto>> build() async => const <BlockedUserDto>[];
}

void main() {
  setUpAll(() => registerFallbackValue(PageDirection.values.first));

  const authedSession = AuthSessionDto(
    user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Tôi'),
    deviceId: 'dev-1',
  );

  group('ActiveCallReturnBar presentation & timer', () {
    testWidgets('sanitizes raw UUID, ticks MM:SS, and triggers mute/end/tap callbacks', (
      tester,
    ) async {
      // Arrange
      var tappedBar = 0;
      var toggledMic = 0;
      var endedCall = 0;
      final connectedAt = DateTime.now().millisecondsSinceEpoch - 5000;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ActiveCallReturnBar(
              peerOrRoomTitle: '123e4567-e89b-12d3-a456-426614174000',
              isGroup: false,
              isIncomingRinging: false,
              mediaKind: CallMediaKind.audio,
              connectedAtMs: connectedAt,
              micMuted: false,
              onTapBar: () => tappedBar++,
              onToggleMic: () => toggledMic++,
              onEndCall: () => endedCall++,
            ),
          ),
        ),
      );
      await tester.pump();

      // Assert clean fallback title & initial duration
      expect(find.text('Cuộc gọi'), findsOneWidget);
      expect(find.textContaining('123e4567'), findsNothing);
      expect(find.text(L10nKeys.resolve(L10nKeys.callBannerTapToReturn)), findsOneWidget);
      expect(find.text(' · 00:05'), findsOneWidget);

      await tester.pump(const Duration(seconds: 2));
      expect(find.text(' · 00:07'), findsOneWidget);

      // Act
      await tester.tap(find.byIcon(Icons.mic));
      await tester.tap(find.byIcon(Icons.call_end));
      await tester.tap(find.text('Cuộc gọi'));

      expect(toggledMic, 1);
      expect(endedCall, 1);
      expect(tappedBar, 1);
    });

    testWidgets('renders accept audio, accept video, and decline actions for incoming video call', (
      tester,
    ) async {
      var audioAccepted = false;
      var videoAccepted = false;
      var declined = false;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ActiveCallReturnBar(
              peerOrRoomTitle: 'Hải Yến',
              isGroup: false,
              isIncomingRinging: true,
              mediaKind: CallMediaKind.video,
              micMuted: false,
              subtitleText: L10nKeys.resolve(L10nKeys.callPhaseIncoming),
              onTapBar: () {},
              onEndCall: () {},
              onAcceptAudio: () => audioAccepted = true,
              onAcceptVideo: () => videoAccepted = true,
              onDecline: () => declined = true,
            ),
          ),
        ),
      );

      await tester.tap(find.byIcon(Icons.call));
      await tester.tap(find.byIcon(Icons.videocam));
      await tester.tap(find.byIcon(Icons.call_end));

      expect(audioAccepted, isTrue);
      expect(videoAccepted, isTrue);
      expect(declined, isTrue);
    });

    testWidgets(
      'Wave 5: applies callReturnBarSurface tokens and >= 44dp mobile touch targets',
      (tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: ActiveCallReturnBar(
                peerOrRoomTitle: 'Nhóm Backend',
                isGroup: true,
                isIncomingRinging: false,
                mediaKind: CallMediaKind.video,
                micMuted: false,
                connectedAtMs: DateTime.now().millisecondsSinceEpoch,
                onTapBar: () {},
                onToggleMic: () {},
                onEndCall: () {},
              ),
            ),
          ),
        );
        await tester.pump();

        expect(tester.takeException(), isNull);
        final barMaterial = tester.widget<Material>(
          find
              .descendant(
                of: find.byType(ActiveCallReturnBar),
                matching: find.byType(Material),
              )
              .first,
        );
        expect(barMaterial.color, AppSemanticColors.light.callReturnBarSurface);

        final hangupSize = tester.getSize(
          find.ancestor(of: find.byIcon(Icons.call_end), matching: find.byType(IconButton)),
        );
        expect(hangupSize.width, greaterThanOrEqualTo(44));
        expect(hangupSize.height, greaterThanOrEqualTo(44));
      },
    );
  });

  group('Global ActiveCallReturnBar in appRouterProvider', () {
    testWidgets(
      'shows 1-1 call bar outside /calls/, returns on tap, supports mute/hangup, and hides when ended or on /calls/',
      (tester) async {
        // Arrange
        final coreSdk = _MockCoreSdk();
        when(() => coreSdk.events).thenAnswer((_) => const Stream<CoreEvent>.empty());
        when(() => coreSdk.listConversations(limit: 50)).thenAnswer((_) async => const []);
        final callCtrl = _FakeCallController(
          CallSessionView(
            callId: 'call-global-1',
            conversationId: 'conv-1',
            peerUserId: 'u-lan',
            peerDisplayName: 'Lan Anh',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.active,
            isIncoming: false,
            connectedAtMs: DateTime.now().millisecondsSinceEpoch,
            controls: const CallMediaControlsState(cameraEnabled: true),
            remoteMedia: const RemoteCallMediaState(cameraEnabled: true),
          ),
        );
        final groupCtrl = _FakeGroupCallController(GroupCallSessionState.idle());

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              chatCoreSdkProvider.overrideWithValue(coreSdk),
              authSessionProvider.overrideWith((_) => authedSession),
              callControllerProvider.overrideWith(() => callCtrl),
              groupCallControllerProvider.overrideWith(() => groupCtrl),
            ],
            child: Consumer(
              builder: (context, ref, _) =>
                  MaterialApp.router(routerConfig: ref.watch(appRouterProvider)),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Assert 1: visible on home route
        expect(find.byType(ActiveCallReturnBar), findsOneWidget);
        expect(find.text('Lan Anh'), findsOneWidget);

        // Act 1: quick mic toggle
        await tester.tap(find.byIcon(Icons.mic));
        await tester.pump();
        expect(callCtrl.micToggleCount, 1);
        expect(find.byIcon(Icons.mic_off), findsOneWidget);

        // Act 2: tap bar -> navigates to CallPage and hides bar
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callBannerTapToReturn)));
        await tester.pumpAndSettle();
        expect(find.byType(CallPage), findsOneWidget);
        expect(find.byType(ActiveCallReturnBar), findsNothing);

        // Act 3: minimize CallPage -> bar returns
        await tester.tap(find.byIcon(Icons.keyboard_arrow_down_rounded));
        await tester.pumpAndSettle();
        expect(find.byType(ActiveCallReturnBar), findsOneWidget);

        // Act 4: quick hangup -> transitions to ended -> bar hides
        await tester.tap(find.byIcon(Icons.call_end));
        await tester.pumpAndSettle();
        expect(callCtrl.hangupCount, 1);
        expect(find.byType(ActiveCallReturnBar), findsNothing);
      },
    );

    testWidgets(
      'shows group SFU call bar, returns to GroupCallPage on tap, and hides after leave',
      (tester) async {
        final coreSdk = _MockCoreSdk();
        when(() => coreSdk.events).thenAnswer((_) => const Stream<CoreEvent>.empty());
        when(() => coreSdk.listConversations(limit: 50)).thenAnswer((_) async => const []);
        final callCtrl = _FakeCallController(CallSessionView.idle());
        final groupCtrl = _FakeGroupCallController(
          GroupCallSessionState(
            callId: 'g-call-1',
            roomId: 'room-sfu-42',
            conversationId: 'conv-group-42',
            roomTitle: 'Họp Sprint 4',
            phase: GroupCallPhase.active,
            connectedAtMs: DateTime.now().millisecondsSinceEpoch,
            participants: const <SfuParticipantView>[
              SfuParticipantView(userId: 'u-me', displayName: 'Tôi', isLocal: true),
              SfuParticipantView(userId: 'u-b', displayName: 'Bình'),
            ],
            localControls: const CallMediaControlsState(),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              chatCoreSdkProvider.overrideWithValue(coreSdk),
              authSessionProvider.overrideWith((_) => authedSession),
              callControllerProvider.overrideWith(() => callCtrl),
              groupCallControllerProvider.overrideWith(() => groupCtrl),
            ],
            child: Consumer(
              builder: (context, ref, _) =>
                  MaterialApp.router(routerConfig: ref.watch(appRouterProvider)),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(ActiveCallReturnBar), findsOneWidget);
        expect(find.text('Họp Sprint 4'), findsOneWidget);

        // Tap bar -> opens GroupCallPage and hides bar
        await tester.tap(find.text('Họp Sprint 4'));
        await tester.pumpAndSettle();
        expect(find.byType(GroupCallPage), findsOneWidget);
        expect(find.byType(ActiveCallReturnBar), findsNothing);

        // Minimize -> bar visible again, then end call -> hides
        await tester.tap(find.byIcon(Icons.keyboard_arrow_down_rounded));
        await tester.pumpAndSettle();
        expect(find.byType(ActiveCallReturnBar), findsOneWidget);

        await tester.tap(find.byIcon(Icons.call_end));
        await tester.pumpAndSettle();
        expect(groupCtrl.leaveCount, 1);
        expect(find.byType(ActiveCallReturnBar), findsNothing);
      },
    );
  });

  group('Smart re-entry & Contacts direct calling', () {
    testWidgets(
      'ChatRoomPage re-enters same conversation call and shows SnackBar for other active call',
      (tester) async {
        final coreSdk = _MockCoreSdk();
        when(() => coreSdk.events).thenAnswer((_) => const Stream<CoreEvent>.empty());
        when(
          () => coreSdk.getMessagesPage(
            conversationId: any(named: 'conversationId'),
            direction: any(named: 'direction'),
            limit: any(named: 'limit'),
            anchorRowId: any(named: 'anchorRowId'),
          ),
        ).thenAnswer((_) async => const <MessageDto>[]);
        when(
          () => coreSdk.markConversationRead(
            conversationId: any(named: 'conversationId'),
            seqId: any(named: 'seqId'),
          ),
        ).thenAnswer((_) async {});

        final callCtrl = _FakeCallController(
          const CallSessionView(
            callId: 'call-same-1',
            conversationId: 'conv-same',
            peerUserId: 'u-lan',
            peerDisplayName: 'Lan Anh',
            mediaKind: CallMediaKind.audio,
            phase: CallUiPhase.active,
            isIncoming: false,
            controls: CallMediaControlsState(),
          ),
        );
        final groupCtrl = _FakeGroupCallController(GroupCallSessionState.idle());
        final router = GoRouter(
          initialLocation: AppRoutes.chatRoomPath('conv-same'),
          routes: <RouteBase>[
            GoRoute(
              path: AppRoutes.chatRoom,
              builder: (_, s) => ChatRoomPage(conversationId: s.pathParameters['conversationId']!),
            ),
            GoRoute(
              path: AppRoutes.call,
              builder: (_, s) => Scaffold(body: Text('CALL_STAGE:${s.pathParameters['callId']}')),
            ),
          ],
        );
        addTearDown(router.dispose);

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              chatCoreSdkProvider.overrideWithValue(coreSdk),
              authSessionProvider.overrideWith((_) => authedSession),
              callControllerProvider.overrideWith(() => callCtrl),
              groupCallControllerProvider.overrideWith(() => groupCtrl),
              conversationListProvider.overrideWith(
                () => _FakeConversationListController(const <ConversationSummaryDto>[
                  ConversationSummaryDto(
                    id: 'conv-same',
                    isGroup: false,
                    title: 'Lan Anh',
                    unreadCount: 0,
                  ),
                  ConversationSummaryDto(
                    id: 'conv-other',
                    isGroup: false,
                    title: 'Minh',
                    unreadCount: 0,
                  ),
                ]),
              ),
            ],
            child: MaterialApp.router(routerConfig: router),
          ),
        );
        await tester.pumpAndSettle();

        // Same conversation -> pushes directly back to active call without starting a new one
        await tester.tap(find.byIcon(Icons.call));
        await tester.pumpAndSettle();
        expect(find.text('CALL_STAGE:call-same-1'), findsOneWidget);
        expect(callCtrl.startOutgoingCount, 0);

        // Navigate to different conversation -> tapping call shows SnackBar with Return action
        router.go(AppRoutes.chatRoomPath('conv-other'));
        await tester.pumpAndSettle();
        await tester.tap(find.byIcon(Icons.call));
        await tester.pumpAndSettle();
        expect(find.text(L10nKeys.resolve(L10nKeys.callBannerOtherCallActive)), findsOneWidget);
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionReturnToCall)));
        await tester.pumpAndSettle();
        expect(find.text('CALL_STAGE:call-same-1'), findsOneWidget);
      },
    );

    testWidgets('ContactsPage search results provide quick audio and video call buttons', (
      tester,
    ) async {
      final callCtrl = _FakeCallController(CallSessionView.idle());
      final groupCtrl = _FakeGroupCallController(GroupCallSessionState.idle());
      final router = GoRouter(
        initialLocation: AppRoutes.contacts,
        routes: <RouteBase>[
          GoRoute(path: AppRoutes.contacts, builder: (_, __) => const ContactsPage()),
          GoRoute(
            path: AppRoutes.call,
            builder: (_, s) => Scaffold(body: Text('DIRECT_CALL:${s.pathParameters['callId']}')),
          ),
        ],
      );
      addTearDown(router.dispose);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            authSessionProvider.overrideWith((_) => authedSession),
            callControllerProvider.overrideWith(() => callCtrl),
            groupCallControllerProvider.overrideWith(() => groupCtrl),
            myProfileProvider.overrideWith(_FakeMyProfileController.new),
            blockedUsersProvider.overrideWith(_FakeBlockedUsersController.new),
            conversationListProvider.overrideWith(() => _FakeConversationListController(const [])),
            userSearchProvider.overrideWith(
              () => _FakeUserSearchController(const <UserProfileDto>[
                UserProfileDto(id: 'u-minh', username: 'minh', displayName: 'Minh Anh'),
              ]),
            ),
          ],
          child: MaterialApp.router(routerConfig: router),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byIcon(Icons.call_outlined), findsOneWidget);
      expect(find.byIcon(Icons.videocam_outlined), findsOneWidget);

      await tester.tap(find.byIcon(Icons.videocam_outlined));
      await tester.pumpAndSettle();

      expect(callCtrl.startOutgoingCount, 1);
      expect(callCtrl.lastOutgoingKind, CallMediaKind.video);
      expect(find.text('DIRECT_CALL:call-new-1'), findsOneWidget);
    });
  });
}
