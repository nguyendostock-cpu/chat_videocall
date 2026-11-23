import 'dart:async';

import 'package:chat_client/app/app.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/pages/call/group_call_page.dart';
import 'package:chat_client/pages/chat/adaptive_workspace_shell.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/widgets/call/macos_tcc_preflight_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_stage.dart';
import 'package:chat_client/widgets/call/sfu_video_grid.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';

import '../support/phase3_e2e_fixtures.dart';

void main() {
  final messenger = TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;

  MethodChannel ch(String name) => MethodChannel('chat.videocall/$name');
  Override bridgeFor(TargetPlatform platform) =>
      screenShareBridgeProvider.overrideWithValue(ScreenShareBridge(platformOverride: platform));
  void expectKey(String key) => expect(find.text(L10nKeys.resolve(key)), findsOneWidget);

  void setViewportSize(WidgetTester tester, Size size) {
    tester.view.physicalSize = size;
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
  }

  tearDown(() {
    for (final name in phase3AllChannels) {
      messenger.setMockMethodCallHandler(ch(name), null);
    }
  });

  Future<void> tapAndSettle(WidgetTester tester, Finder finder) =>
      tester.tap(finder).then((_) => tester.pumpAndSettle());

  Future<void> pumpApp(
    WidgetTester tester,
    Phase3FakeRustLibApi api,
    StreamController<frb_events.CoreEventEnvelope> ctrl, {
    Size size = const Size(1280, 800),
    List<Override> extra = const <Override>[],
    Widget? home,
  }) async {
    var tex = 10;
    messenger.setMockMethodCallHandler(
      ch('webrtc_media'),
      (call) async => call.method == 'createRendererTexture'
          ? tex++
          : (call.method == 'getIceServers' ? <Object?>[] : null),
    );
    for (final name in phase3AuxChannels) {
      messenger.setMockMethodCallHandler(ch(name), (_) async => null);
    }
    setViewportSize(tester, size);
    await tester.pumpWidget(
      ProviderScope(
        overrides: <Override>[
          buildFrbChatCoreSdkOverride(api: api),
          initialAuthSessionProvider.overrideWithValue(phase3TestSession),
          ...extra,
        ],
        child: home != null ? MaterialApp(home: Scaffold(body: home)) : const ChatClientApp(),
      ),
    );
    await (home == null ? tester.pumpAndSettle() : tester.pump());
    if (home == null) {
      ctrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.connectionStateChanged,
          state: frb_dto.ConnectionStateDto.connected,
        ),
      );
      await tester.pumpAndSettle();
    }
  }

  ({StreamController<frb_events.CoreEventEnvelope> ctrl, Phase3FakeRustLibApi api}) createEnv() {
    final sc = StreamController<frb_events.CoreEventEnvelope>.broadcast();
    addTearDown(sc.close);
    return (ctrl: sc, api: Phase3FakeRustLibApi(sc));
  }

  testWidgets(
    'UI-D1 Mobile vs Desktop, Group SFU 3-16, 250ms debounce & minimize, PEER_KICKED',
    (tester) async {
      // Arrange
      final env = createEnv();
      await pumpApp(tester, env.api, env.ctrl, size: const Size(390, 844));
      expect(find.byType(ConversationListPage), findsOneWidget);
      expect(find.byType(GroupInspectorPanel), findsNothing);

      // Act 1: Expand to desktop workspace and join Group SFU call
      setViewportSize(tester, const Size(1280, 800));
      await tester.pumpAndSettle();
      expect(find.byType(AdaptiveWorkspaceShell), findsOneWidget);
      await tapAndSettle(tester, find.text('Nhóm SFU 3-16').first);
      expect(find.byType(GroupInspectorPanel), findsOneWidget);
      await tapAndSettle(tester, find.text('Họp nhóm SFU').first);

      // Assert 1: SFU grid mounted and JOIN control dispatched
      expect(find.byType(GroupCallPage), findsOneWidget);
      expect(find.byType(SfuVideoGrid), findsOneWidget);
      expect(env.api.controls, contains('sfu-conv-g1:JOIN'));

      // Act 2: Debounced viewport updates & app minimize pause
      env.api.vpCalls.clear();
      final gc = ProviderScope.containerOf(tester.element(find.byType(GroupCallPage)))
          .read(groupCallControllerProvider.notifier);
      gc.setViewportProfile(SfuViewportProfile.mobile);
      await tester.pump(const Duration(milliseconds: 100));
      expect(env.api.vpCalls, isEmpty);
      gc.setViewportProfile(SfuViewportProfile.desktop);
      await tester.pump(const Duration(milliseconds: 300));
      expect(env.api.vpCalls, hasLength(1));

      final lc = tester.binding.handleAppLifecycleStateChanged;
      lc(AppLifecycleState.inactive);
      lc(AppLifecycleState.hidden);
      lc(AppLifecycleState.paused);
      await tester.pump(const Duration(milliseconds: 300));
      expect(env.api.vpCalls.last.minimized, isTrue);

      lc(AppLifecycleState.hidden);
      lc(AppLifecycleState.inactive);
      lc(AppLifecycleState.resumed);
      await tester.pump();

      // Act 3: PEER_KICKED evicts user cleanly
      env.ctrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.sfuEventReceived,
          roomId: 'sfu-conv-g1',
          sfuEventType: 'PEER_KICKED',
          sfuPeerUserId: 'u-me',
          sfuJsonPayload: '{}',
        ),
      );
      await tester.pumpAndSettle();

      // Assert 3
      expect(find.byType(GroupCallPage), findsNothing);
      expectKey(L10nKeys.callGroupPeerKickedNotice);
    },
  );

  testWidgets(
    'ROOM_CAPACITY_REACHED (409) & Make-Before-Break P2P->SFU rollback vs upgrade',
    (tester) async {
      // Arrange
      final env = createEnv();
      env.api.failJoin = true;
      await pumpApp(tester, env.api, env.ctrl);

      // Act 1: 17th participant hits capacity error
      await tapAndSettle(tester, find.text('Nhóm SFU 3-16').first);
      await tapAndSettle(tester, find.text('Họp nhóm SFU').first);
      expectKey(L10nKeys.errorRoomCapacityReached);

      // Act 2: Active 1-1 P2P call -> MBB upgrade rollback then success
      await tapAndSettle(tester, find.text('Alice Trần').first);
      await tapAndSettle(tester, find.byTooltip('Gọi video 1-1'));
      env.ctrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.callSignalReceived,
          callEvent: frb_calls.CallSignalEventDto(
            callId: 'call-p2p-1',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-ans"}',
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(CallPage), findsOneWidget);

      // Assert 2: Invite sheet sends real userId (never conversationId), rolls back then cuts over
      for (final fail in <bool>[true, false]) {
        env.api.failUpgrade = fail;
        await tapAndSettle(tester, find.byIcon(Icons.person_add_alt_1_outlined));
        await tester.tap(find.text('Charlie Lê'));
        await tester.pump();
        await tapAndSettle(
          tester,
          find.text(L10nKeys.resolve(L10nKeys.callGroupInviteSendAndUpgrade)),
        );
        expect(env.api.lastUpgradeInviteUserIds, const <String>['u-charlie']);
        expect(find.byType(fail ? CallPage : GroupCallPage), findsOneWidget);
        if (fail) expectKey(L10nKeys.callGroupUpgradeFallbackP2p);
      }

      // Assert 3: MEDIA_READY completes MBB cutover and releases legacy P2P CallController cleanly
      env.ctrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.sfuEventReceived,
          roomId: 'sfu-mbb-1',
          sfuEventType: 'MEDIA_READY',
          sfuPeerUserId: 'u-me',
          sfuJsonPayload: '{}',
        ),
      );
      await tester.pumpAndSettle();
      final scope = ProviderScope.containerOf(tester.element(find.byType(GroupCallPage)));
      expect(scope.read(callControllerProvider).phase, CallUiPhase.idle);
      expect(scope.read(groupCallControllerProvider).phase, GroupCallPhase.active);
    },
  );

  testWidgets(
    'Screen Share 5 OS (macOS TCC, Linux cancel/portal, Windows DPI/close, Android)',
    (tester) async {
      // Arrange
      final env = createEnv();
      var mode = 'mac';
      messenger.setMockMethodCallHandler(
        ch('screen_share'),
        (call) async => switch (call.method) {
          'preflightPermission' => mode == 'mac'
              ? <String, Object?>{
                  'granted': false,
                  'requiresRestart': true,
                  'canOpenSettings': true,
                }
              : <String, Object?>{'granted': true},
          'requestPermission' => <String, Object?>{'granted': true},
          'startScreenShare' => switch (mode) {
              'lxCancel' => <String, Object?>{'canceled': true},
              'lxPortal' => <String, Object?>{
                  'errorCode': 'LINUX_PORTAL_UNAVAILABLE',
                  'missingPackages': <String>['pipewire'],
                },
              _ => <String, Object?>{'producerId': 'scr-1', 'fps': 12, 'bitrateKbps': 450},
            },
          _ => null,
        },
      );

      // Act & Assert 1: macOS TCC preflight blocks empty capture and shows System Settings + Restart
      await pumpApp(tester, env.api, env.ctrl, extra: <Override>[bridgeFor(TargetPlatform.macOS)]);
      await tapAndSettle(tester, find.text('Nhóm SFU 3-16').first);
      await tapAndSettle(tester, find.text('Họp nhóm SFU').first);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
      await tester.pumpAndSettle();
      expect(find.byType(MacosTccPreflightDialog), findsOneWidget);
      expectKey(L10nKeys.screenShareMacosTccOpenSettings);
      expectKey(L10nKeys.screenShareMacosTccRestartApp);

      // Act & Assert 2: Linux Wayland cancel & missing portal
      final lx = ProviderContainer(
        overrides: <Override>[
          bridgeFor(TargetPlatform.linux),
          screenShareWaylandOverrideProvider.overrideWithValue(true),
        ],
      );
      addTearDown(lx.dispose);
      final lxSc = lx.read(screenShareControllerProvider.notifier);
      mode = 'lxCancel';
      expect(await lxSc.beginScreenShareFlow(), ScreenShareUiStatus.idle);
      mode = 'lxPortal';
      expect(await lxSc.beginScreenShareFlow(), ScreenShareUiStatus.portalMissingLinux);

      // Act & Assert 3: Windows DPI badge, Android share start & source_closed cleanup
      mode = 'android';
      await pumpApp(
        tester,
        env.api,
        env.ctrl,
        extra: <Override>[bridgeFor(TargetPlatform.android)],
        home: const Column(
          children: <Widget>[
            SizedBox(height: 300, child: phase3SourceDialog),
            Expanded(child: phase3ShareStage),
          ],
        ),
      );
      expect(find.textContaining('150% DPI'), findsWidgets);
      final andC = ProviderScope.containerOf(tester.element(find.byType(ScreenShareStage)));
      await andC
          .read(groupCallControllerProvider.notifier)
          .joinOrStartGroupCall(conversationId: 'conv-g1', roomTitle: 'SFU');
      final andSc = andC.read(screenShareControllerProvider.notifier);
      expect(await andSc.beginScreenShareFlow(), ScreenShareUiStatus.active);

      await messenger.handlePlatformMessage(
        'chat.videocall/screen_share_events',
        const StandardMethodCodec().encodeSuccessEnvelope(
          const <String, Object?>{'type': 'screen_share_stopped', 'reason': 'source_closed'},
        ),
        phase3Noop,
      );
      await tester.pump();
      expect(andC.read(screenShareControllerProvider).status, ScreenShareUiStatus.idle);
      expect(andC.read(groupCallControllerProvider).isLiveSession, isTrue);
    },
  );
}
