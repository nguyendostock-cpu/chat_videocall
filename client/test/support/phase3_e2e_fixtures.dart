import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:chat_client/widgets/call/screen_share_source_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_stage.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show PlatformInt64;
import 'package:flutter_test/flutter_test.dart';

const AuthSessionDto phase3TestSession = AuthSessionDto(
  user: UserProfileDto(id: 'u-me', username: 'minh', displayName: 'Minh Nguyễn'),
  deviceId: 'dev-me',
);

const ScreenShareSourceInfo phase3DpiSource = ScreenShareSourceInfo(
  sourceId: 'w',
  title: 'I',
  isWindow: false,
  dpiScalePercent: 150,
);

const ActiveScreenShareView phase3ActiveShareView = ActiveScreenShareView(
  sharerUserId: 'u-me',
  sharerDisplayName: 'Minh',
  sourceId: 'w',
  sourceTitle: 'IDE',
  dpiScalePercent: 150,
  textureId: 11,
  isLocal: true,
);

const List<String> phase3AuxChannels = <String>['callkit', 'android_call', 'desktop_notify'];
const List<String> phase3AllChannels = <String>[
  'webrtc_media',
  'screen_share',
  'screen_share_events',
  ...phase3AuxChannels,
];

void phase3Noop([Object? _]) {}

const ScreenShareSourceDialog phase3SourceDialog = ScreenShareSourceDialog(
  sources: <ScreenShareSourceInfo>[phase3DpiSource],
  onRefresh: phase3Noop,
  onStartShare: phase3Noop,
);

const ScreenShareStage phase3ShareStage = ScreenShareStage(
  activeShare: phase3ActiveShareView,
  speakerStrip: <SfuParticipantView>[],
  onSwitchToGrid: phase3Noop,
  onTogglePin: phase3Noop,
);

frb_chat.ConversationSummaryDto _phase3Conv(String id, bool isGroup, String title) =>
    frb_chat.ConversationSummaryDto(
      id: id,
      isGroup: isGroup,
      title: title,
      unreadCount: 0,
      lastMessageAtMs: 1700000100,
      myRole: isGroup ? frb_chat.MemberRoleDto.owner : null,
      lastMessagePreview: 'Ping',
      currentEpoch: 1,
      serverHeadSeq: BigInt.from(1),
      lastReadSeqId: BigInt.from(1),
    );

frb_calls.SfuJoinInfoDto _phase3Join(String callId, String roomId, List<String> peers) =>
    frb_calls.SfuJoinInfoDto(
      callId: callId,
      roomId: roomId,
      sfuEndpoint: 'wss://sfu.local',
      callJoinToken: 'jwt-$roomId',
      expiresInSecs: BigInt.from(300),
      participantUserIds: peers,
      canPublish: true,
      canScreenShare: true,
      sframeRequired: false,
    );

Future<frb_calls.SfuJoinInfoDto> _phase3Err(frb_err.CoreErrorCode code, String key) =>
    Future<frb_calls.SfuJoinInfoDto>.error(
      frb_err.CoreError(code: code, isRetryable: false, userHintKey: key),
    );

/// Fake FRB API driving Phase 3 Group SFU, Make-Before-Break, and Adaptive UI E2E tests.
class Phase3FakeRustLibApi extends Fake implements frb_gen.RustLibApi {
  Phase3FakeRustLibApi(this.ctrl);

  final StreamController<frb_events.CoreEventEnvelope> ctrl;
  bool failJoin = false;
  bool failUpgrade = false;
  final List<String> controls = <String>[];
  List<String> lastUpgradeInviteUserIds = const <String>[];
  final List<({String roomId, List<String> producers, bool minimized})> vpCalls =
      <({String roomId, List<String> producers, bool minimized})>[];

  @override
  Stream<frb_events.CoreEventEnvelope> crateApiSystemSubscribeEvents() => ctrl.stream;

  @override
  Future<void> crateApiSystemOnAppLifecycleChanged({
    required frb_dto.AppLifecyclePhase state,
  }) async {}

  @override
  Future<List<frb_chat.ConversationSummaryDto>> crateApiConversationsListConversations({
    required int limit,
    PlatformInt64? beforeMs,
  }) async =>
      <frb_chat.ConversationSummaryDto>[
        _phase3Conv('conv-g1', true, 'Nhóm SFU 3-16'),
        _phase3Conv('conv-p2p', false, 'Alice Trần'),
        _phase3Conv('conv-3', false, 'Charlie Lê'),
      ];

  @override
  Future<frb_chat.ConversationDetailDto> crateApiConversationsGetConversationDetails({
    required String convId,
  }) async {
    return switch (convId) {
      'conv-p2p' => frb_chat.ConversationDetailDto(
          summary: _phase3Conv('conv-p2p', false, 'Alice Trần'),
          members: const <frb_chat.ConversationMemberDto>[
            frb_chat.ConversationMemberDto(
              userId: 'u-me',
              username: 'minh',
              displayName: 'Minh Nguyễn',
              role: frb_chat.MemberRoleDto.member,
            ),
            frb_chat.ConversationMemberDto(
              userId: 'u-alice',
              username: 'alice',
              displayName: 'Alice Trần',
              role: frb_chat.MemberRoleDto.member,
            ),
          ],
        ),
      'conv-3' => frb_chat.ConversationDetailDto(
          summary: _phase3Conv('conv-3', false, 'Charlie Lê'),
          members: const <frb_chat.ConversationMemberDto>[
            frb_chat.ConversationMemberDto(
              userId: 'u-me',
              username: 'minh',
              displayName: 'Minh Nguyễn',
              role: frb_chat.MemberRoleDto.member,
            ),
            frb_chat.ConversationMemberDto(
              userId: 'u-charlie',
              username: 'charlie',
              displayName: 'Charlie Lê',
              role: frb_chat.MemberRoleDto.member,
            ),
          ],
        ),
      _ => frb_chat.ConversationDetailDto(
          summary: _phase3Conv(convId, true, 'Nhóm SFU 3-16'),
          members: const <frb_chat.ConversationMemberDto>[
            frb_chat.ConversationMemberDto(
              userId: 'u-me',
              username: 'minh',
              displayName: 'Minh Nguyễn',
              role: frb_chat.MemberRoleDto.owner,
            ),
            frb_chat.ConversationMemberDto(
              userId: 'u-bob',
              username: 'bob',
              displayName: 'Bob Phạm',
              role: frb_chat.MemberRoleDto.member,
            ),
          ],
        ),
    };
  }

  @override
  Future<frb_chat.ConversationDetailDto> crateApiConversationsAddConversationMembers({
    required String convId,
    required List<String> userIds,
  }) =>
      crateApiConversationsGetConversationDetails(convId: convId);

  @override
  Future<List<frb_chat.MessageDto>> crateApiMessagesGetMessagesPage({
    required String convId,
    required frb_chat.PageDirectionDto direction,
    required int limit,
    PlatformInt64? anchorRowid,
  }) async =>
      const <frb_chat.MessageDto>[];

  @override
  Future<frb_calls.IceServersConfigDto> crateApiCallsGetIceServers() async =>
      frb_calls.IceServersConfigDto(
        ttlSecs: BigInt.from(3600),
        iceServers: const <frb_calls.IceServerDto>[],
      );

  @override
  Future<String> crateApiCallsCallStart1To1({
    required String convId,
    required frb_calls.CallMediaKindDto mediaKind,
    required String sdpOffer,
  }) async =>
      'call-p2p-1';

  @override
  Future<void> crateApiCallsCallUpdateMediaState({
    required String callId,
    required frb_calls.CallMediaStateDto state,
  }) async {}

  @override
  Future<frb_calls.SfuJoinInfoDto> crateApiCallsCallJoinGroupSfu({
    required String conversationId,
    required bool videoEnabled,
  }) =>
      failJoin
          ? _phase3Err(
              frb_err.CoreErrorCode.roomCapacityReached,
              'error.call.room_capacity_reached',
            )
          : Future<frb_calls.SfuJoinInfoDto>.value(
              _phase3Join('sfu-conv-g1', 'sfu-conv-g1', const <String>['u-me', 'u-bob', 'u-c']),
            );

  @override
  Future<frb_calls.SfuJoinInfoDto> crateApiCallsCallUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  }) {
    lastUpgradeInviteUserIds = List<String>.of(inviteUserIds);
    return failUpgrade
        ? _phase3Err(frb_err.CoreErrorCode.conflict, 'error.common.conflict')
        : Future<frb_calls.SfuJoinInfoDto>.value(
            _phase3Join(
              'call-p2p-1',
              'sfu-mbb-1',
              <String>['u-me', 'u-alice', ...inviteUserIds],
            ),
          );
  }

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
