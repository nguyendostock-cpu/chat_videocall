// ignore_for_file: always_put_required_named_parameters_first

import 'dart:async';

import 'package:chat_client/app/app.dart';
import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/pages/call/group_call_page.dart';
import 'package:chat_client/pages/chat/adaptive_workspace_shell.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/src/rust/api/dto.dart' as d;
import 'package:chat_client/src/rust/api/dto_calls.dart' as k;
import 'package:chat_client/src/rust/api/dto_chat.dart' as c;
import 'package:chat_client/src/rust/api/dto_events.dart' as ev;
import 'package:chat_client/src/rust/api/error.dart' as er;
import 'package:chat_client/src/rust/frb_generated.dart' as g;
import 'package:chat_client/widgets/call/macos_tcc_preflight_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_source_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_stage.dart';
import 'package:chat_client/widgets/call/sfu_video_grid.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show PlatformInt64;
import 'package:flutter_test/flutter_test.dart';

c.ConversationSummaryDto _conv(String id, bool grp, String title) => c.ConversationSummaryDto(
      id: id,
      isGroup: grp,
      title: title,
      unreadCount: 0,
      lastMessageAtMs: 1700000100,
      myRole: grp ? c.MemberRoleDto.owner : null,
      lastMessagePreview: 'Ping',
      currentEpoch: 1,
      serverHeadSeq: BigInt.from(1),
      lastReadSeqId: BigInt.from(1),
    );

k.SfuJoinInfoDto _join(String callId, String roomId, List<String> peers) => k.SfuJoinInfoDto(
      callId: callId,
      roomId: roomId,
      sfuEndpoint: 'wss://sfu.local',
      callJoinToken: 'jwt-$roomId',
      expiresInSecs: BigInt.from(300),
      participantUserIds: peers,
      canPublish: true,
      canScreenShare: true,
    );

Future<k.SfuJoinInfoDto> _err(er.CoreErrorCode code, String key) =>
    Future.error(er.CoreError(code: code, isRetryable: false, userHintKey: key));

const _session = AuthSessionDto(
  user: UserProfileDto(id: 'u-me', username: 'minh', displayName: 'Minh Nguyễn'),
  deviceId: 'dev-me',
);
const _s = ScreenShareSourceInfo(sourceId: 'w', title: 'I', isWindow: false, dpiScalePercent: 150);
const _view = ActiveScreenShareView(
  sharerUserId: 'u-me',
  sharerDisplayName: 'Minh',
  sourceId: 'w',
  sourceTitle: 'IDE',
  dpiScalePercent: 150,
  textureId: 11,
  isLocal: true,
);
const _aux = ['callkit', 'android_call', 'desktop_notify'];
const _chs = ['webrtc_media', 'screen_share', 'screen_share_events', ..._aux];
void _noop([Object? _]) {}
const _winSrcDlg = ScreenShareSourceDialog(sources: [_s], onRefresh: _noop, onStartShare: _noop);
const _winStg = ScreenShareStage(
  activeShare: _view,
  speakerStrip: [],
  onSwitchToGrid: _noop,
  onTogglePin: _noop,
);

class _FakeApi extends Fake implements g.RustLibApi {
  _FakeApi(this.ctrl);
  final StreamController<ev.CoreEventEnvelope> ctrl;
  bool failJoin = false;
  bool failUpgrade = false;
  final controls = <String>[];
  final vpCalls = <({String roomId, List<String> producers, bool minimized})>[];

  @override
  Stream<ev.CoreEventEnvelope> crateApiSystemSubscribeEvents() => ctrl.stream;
  @override
  Future<void> crateApiSystemOnAppLifecycleChanged({required d.AppLifecyclePhase state}) async {}
  @override
  Future<List<c.ConversationSummaryDto>> crateApiConversationsListConversations({
    required int limit,
    PlatformInt64? beforeMs,
  }) async =>
      [
        _conv('conv-g1', true, 'Nhóm SFU 3-16'),
        _conv('conv-p2p', false, 'Alice Trần'),
        _conv('conv-3', false, 'Charlie Lê'),
      ];
  @override
  Future<c.ConversationDetailDto> crateApiConversationsGetConversationDetails({
    required String convId,
  }) async =>
      c.ConversationDetailDto(summary: _conv(convId, true, 'Nhóm SFU 3-16'), members: const []);
  @override
  Future<List<c.MessageDto>> crateApiMessagesGetMessagesPage({
    required String convId,
    PlatformInt64? anchorRowid,
    required c.PageDirectionDto direction,
    required int limit,
  }) async =>
      const [];
  @override
  Future<k.IceServersConfigDto> crateApiCallsGetIceServers() async =>
      k.IceServersConfigDto(ttlSecs: BigInt.from(3600), iceServers: const []);
  @override
  Future<String> crateApiCallsCallStart1To1({
    required String convId,
    required k.CallMediaKindDto mediaKind,
    required String sdpOffer,
  }) async =>
      'call-p2p-1';
  @override
  Future<void> crateApiCallsCallUpdateMediaState({
    required String callId,
    required k.CallMediaStateDto state,
  }) async {}
  @override
  Future<k.SfuJoinInfoDto> crateApiCallsCallJoinGroupSfu({
    required String conversationId,
    required bool videoEnabled,
  }) =>
      failJoin
          ? _err(er.CoreErrorCode.roomCapacityReached, 'error.call.room_capacity_reached')
          : Future.value(_join('sfu-conv-g1', 'sfu-conv-g1', const ['u-me', 'u-bob', 'u-c']));
  @override
  Future<k.SfuJoinInfoDto> crateApiCallsCallUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  }) =>
      failUpgrade
          ? _err(er.CoreErrorCode.conflict, 'error.common.conflict')
          : Future.value(_join('call-p2p-1', 'sfu-mbb-1', const ['u-me', 'conv-p2p', 'conv-3']));
  @override
  Future<String> crateApiCallsSfuSendControl({
    required String roomId,
    required String action,
    required String jsonParams,
  }) async {
    controls.add('$roomId:$action');
    return '{"ok":true}';
  }

  @override
  Future<void> crateApiCallsSfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  }) async =>
      vpCalls.add((roomId: roomId, producers: visibleProducerIds, minimized: isAppMinimized));
  @override
  Future<void> crateApiCallsCallLeaveGroupSfu({required String roomId}) async {}
}

void main() {
  final messenger = TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  MethodChannel ch(String s) => MethodChannel('chat.videocall/$s');
  Override bridgeFor(TargetPlatform p) =>
      screenShareBridgeProvider.overrideWithValue(ScreenShareBridge(platformOverride: p));
  void hasKey(String kStr) => expect(find.text(L10nKeys.resolve(kStr)), findsOneWidget);
  void setSize(WidgetTester t, Size s) {
    t.view.physicalSize = s;
    t.view.devicePixelRatio = 1.0;
    addTearDown(t.view.resetPhysicalSize);
    addTearDown(t.view.resetDevicePixelRatio);
  }

  tearDown(() {
    for (final n in _chs) {
      messenger.setMockMethodCallHandler(ch(n), null);
    }
  });
  Future<void> tapSettle(WidgetTester t, Finder f) => t.tap(f).then((_) => t.pumpAndSettle());
  Future<void> pumpApp(
    WidgetTester t,
    _FakeApi api,
    StreamController<ev.CoreEventEnvelope> ctrl, {
    Size size = const Size(1280, 800),
    List<Override> extra = const [],
    Widget? home,
  }) async {
    var tex = 10;
    messenger.setMockMethodCallHandler(
      ch('webrtc_media'),
      (call) async => call.method == 'createRendererTexture'
          ? tex++
          : (call.method == 'getIceServers' ? <Object?>[] : null),
    );
    for (final n in _aux) {
      messenger.setMockMethodCallHandler(ch(n), (_) async => null);
    }
    setSize(t, size);
    await t.pumpWidget(
      ProviderScope(
        overrides: [
          buildFrbChatCoreSdkOverride(api: api),
          initialAuthSessionProvider.overrideWithValue(_session),
          ...extra,
        ],
        child: home != null ? MaterialApp(home: Scaffold(body: home)) : const ChatClientApp(),
      ),
    );
    await (home == null ? t.pumpAndSettle() : t.pump());
    if (home == null) {
      ctrl.add(
        const ev.CoreEventEnvelope(
          kind: ev.CoreEventKind.connectionStateChanged,
          state: d.ConnectionStateDto.connected,
        ),
      );
      await t.pumpAndSettle();
    }
  }

  ({StreamController<ev.CoreEventEnvelope> ctrl, _FakeApi api}) mkEnv() {
    final sc = StreamController<ev.CoreEventEnvelope>.broadcast();
    addTearDown(sc.close);
    return (ctrl: sc, api: _FakeApi(sc));
  }

  testWidgets(
    'UI-D1 Mobile vs Desktop, Group SFU 3-16, 250ms debounce & minimize, PEER_KICKED',
    (t) async {
      final env = mkEnv();
      await pumpApp(t, env.api, env.ctrl, size: const Size(390, 844));
      expect(find.byType(ConversationListPage), findsOneWidget);
      expect(find.byType(GroupInspectorPanel), findsNothing);
      setSize(t, const Size(1280, 800));
      await t.pumpAndSettle();
      expect(find.byType(AdaptiveWorkspaceShell), findsOneWidget);
      await tapSettle(t, find.text('Nhóm SFU 3-16').first);
      expect(find.byType(GroupInspectorPanel), findsOneWidget);
      await tapSettle(t, find.text('Họp nhóm SFU').first);
      expect(find.byType(GroupCallPage), findsOneWidget);
      expect(find.byType(SfuVideoGrid), findsOneWidget);
      expect(env.api.controls, contains('sfu-conv-g1:JOIN'));
      env.api.vpCalls.clear();
      final gc = ProviderScope.containerOf(t.element(find.byType(GroupCallPage)))
          .read(groupCallControllerProvider.notifier);
      gc.setViewportProfile(SfuViewportProfile.mobile);
      await t.pump(const Duration(milliseconds: 100));
      expect(env.api.vpCalls, isEmpty);
      gc.setViewportProfile(SfuViewportProfile.desktop);
      await t.pump(const Duration(milliseconds: 300));
      expect(env.api.vpCalls, hasLength(1));
      final lc = t.binding.handleAppLifecycleStateChanged;
      lc(AppLifecycleState.inactive);
      lc(AppLifecycleState.hidden);
      lc(AppLifecycleState.paused);
      await t.pump(const Duration(milliseconds: 300));
      expect(env.api.vpCalls.last.minimized, isTrue);
      lc(AppLifecycleState.hidden);
      lc(AppLifecycleState.inactive);
      lc(AppLifecycleState.resumed);
      await t.pump();
      env.ctrl.add(
        const ev.CoreEventEnvelope(
          kind: ev.CoreEventKind.sfuEventReceived,
          roomId: 'sfu-conv-g1',
          sfuEventType: 'PEER_KICKED',
          sfuPeerUserId: 'u-me',
          sfuJsonPayload: '{}',
        ),
      );
      await t.pumpAndSettle();
      expect(find.byType(GroupCallPage), findsNothing);
      hasKey(L10nKeys.callGroupPeerKickedNotice);
    },
  );
  testWidgets(
    'ROOM_CAPACITY_REACHED (409) & Make-Before-Break P2P->SFU rollback vs upgrade',
    (t) async {
      final env = mkEnv();
      env.api.failJoin = true;
      await pumpApp(t, env.api, env.ctrl);
      await tapSettle(t, find.text('Nhóm SFU 3-16').first);
      await tapSettle(t, find.text('Họp nhóm SFU').first);
      hasKey(L10nKeys.errorRoomCapacityReached);
      await tapSettle(t, find.text('Alice Trần').first);
      await tapSettle(t, find.byTooltip('Gọi video 1-1'));
      env.ctrl.add(
        const ev.CoreEventEnvelope(
          kind: ev.CoreEventKind.callSignalReceived,
          callEvent: k.CallSignalEventDto(
            callId: 'call-p2p-1',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-ans"}',
          ),
        ),
      );
      await t.pumpAndSettle();
      expect(find.byType(CallPage), findsOneWidget);
      for (final fail in [true, false]) {
        env.api.failUpgrade = fail;
        await tapSettle(t, find.byIcon(Icons.person_add_alt_1_outlined));
        await t.tap(find.text('Charlie Lê'));
        await t.pump();
        await tapSettle(t, find.text(L10nKeys.resolve(L10nKeys.callGroupInviteSendAndUpgrade)));
        expect(find.byType(fail ? CallPage : GroupCallPage), findsOneWidget);
        if (fail) hasKey(L10nKeys.callGroupUpgradeFallbackP2p);
      }
    },
  );
  testWidgets(
    'Screen Share 5 OS (macOS TCC, Linux cancel/portal, Windows DPI/close, Android)',
    (t) async {
      final env = mkEnv();
      var mode = 'mac';
      messenger.setMockMethodCallHandler(
        ch('screen_share'),
        (call) async => switch (call.method) {
          'preflightPermission' => mode == 'mac'
              ? {'granted': false, 'requiresRestart': true, 'canOpenSettings': true}
              : {'granted': true},
          'requestPermission' => {'granted': true},
          'startScreenShare' => switch (mode) {
              'lxCancel' => {'canceled': true},
              'lxPortal' => {
                  'errorCode': 'LINUX_PORTAL_UNAVAILABLE',
                  'missingPackages': ['pipewire'],
                },
              _ => {'producerId': 'scr-1', 'fps': 12, 'bitrateKbps': 450},
            },
          _ => null,
        },
      );
      await pumpApp(t, env.api, env.ctrl, extra: [bridgeFor(TargetPlatform.macOS)]);
      await tapSettle(t, find.text('Nhóm SFU 3-16').first);
      await tapSettle(t, find.text('Họp nhóm SFU').first);
      await t.sendKeyEvent(LogicalKeyboardKey.keyS);
      await t.pumpAndSettle();
      expect(find.byType(MacosTccPreflightDialog), findsOneWidget);
      hasKey(L10nKeys.screenShareMacosTccOpenSettings);
      hasKey(L10nKeys.screenShareMacosTccRestartApp);
      final lx = ProviderContainer(
        overrides: [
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
      mode = 'android';
      await pumpApp(
        t,
        env.api,
        env.ctrl,
        extra: [bridgeFor(TargetPlatform.android)],
        home: const Column(
          children: [SizedBox(height: 300, child: _winSrcDlg), Expanded(child: _winStg)],
        ),
      );
      expect(find.textContaining('150% DPI'), findsWidgets);
      final andC = ProviderScope.containerOf(t.element(find.byType(ScreenShareStage)));
      await andC
          .read(groupCallControllerProvider.notifier)
          .joinOrStartGroupCall(conversationId: 'conv-g1', roomTitle: 'SFU');
      final andSc = andC.read(screenShareControllerProvider.notifier);
      expect(await andSc.beginScreenShareFlow(), ScreenShareUiStatus.active);
      await messenger.handlePlatformMessage(
        'chat.videocall/screen_share_events',
        const StandardMethodCodec().encodeSuccessEnvelope(
          {'type': 'screen_share_stopped', 'reason': 'source_closed'},
        ),
        _noop,
      );
      await t.pump();
      expect(andC.read(screenShareControllerProvider).status, ScreenShareUiStatus.idle);
      expect(andC.read(groupCallControllerProvider).isLiveSession, isTrue);
    },
  );
}
