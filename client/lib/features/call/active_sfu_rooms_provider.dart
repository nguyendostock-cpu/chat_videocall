import 'dart:async';
import 'dart:convert';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Live SFU group calls eligible for voluntary rejoin (`ACTIVE_SFU_ROOM_AVAILABLE`).
///
/// Strictly never triggers automatic joining so microphone and camera remain user-initiated.
final activeSfuRoomsProvider =
    NotifierProvider<ActiveSfuRoomsController, List<ActiveSfuRoomPrompt>>(
  ActiveSfuRoomsController.new,
);

class ActiveSfuRoomsController extends Notifier<List<ActiveSfuRoomPrompt>> {
  final Set<String> _dismissedRoomIds = <String>{};

  @override
  List<ActiveSfuRoomPrompt> build() {
    final sub = ref.watch(chatCallSdkProvider).watchCallEvents().listen(_handleSignalEvent);
    ref.listen<GroupCallSessionState>(groupCallControllerProvider, (_, next) {
      if (next.isLiveSession) {
        _removeLiveGroupRoom(next);
      }
    });
    ref.listen<AuthSessionDto?>(authSessionProvider, (_, next) {
      if (next == null) {
        _dismissedRoomIds.clear();
        state = const <ActiveSfuRoomPrompt>[];
      }
    });
    ref.onDispose(() {
      unawaited(sub.cancel());
    });
    return const <ActiveSfuRoomPrompt>[];
  }

  /// Dismisses a room prompt for the current session without affecting the remote SFU room.
  void dismiss(String roomId) {
    if (roomId.isEmpty) return;
    _dismissedRoomIds.add(roomId);
    state = <ActiveSfuRoomPrompt>[
      for (final room in state)
        if (room.roomId != roomId) room,
    ];
  }

  /// Removes a room prompt once the user has joined it.
  void removeRoom(String roomId) {
    if (roomId.isEmpty) return;
    state = <ActiveSfuRoomPrompt>[
      for (final room in state)
        if (room.roomId != roomId) room,
    ];
  }

  /// Marks whether a rejoin attempt is currently in progress to prevent double-tap joins.
  void setJoining(String roomId, bool isJoining) {
    if (roomId.isEmpty) return;
    state = <ActiveSfuRoomPrompt>[
      for (final room in state)
        if (room.roomId == roomId) room.copyWith(isJoining: isJoining) else room,
    ];
  }

  /// Applies an `ACTIVE_SFU_ROOM_AVAILABLE` JSON payload (`{"rooms": [...]}`) directly.
  void applyRoomsPayload(String payloadJson) {
    final parsed = parseActiveSfuRoomPrompts(payloadJson);
    final activeIds = <String>{for (final room in parsed) room.roomId};
    _dismissedRoomIds.retainAll(activeIds);

    final joiningById = <String, bool>{
      for (final existing in state) existing.roomId: existing.isJoining,
    };
    final groupState = ref.read(groupCallControllerProvider);
    final next = <ActiveSfuRoomPrompt>[];
    for (final room in parsed) {
      if (_dismissedRoomIds.contains(room.roomId)) continue;
      if (_matchesLiveGroupRoom(groupState, room)) continue;
      final isJoining = joiningById[room.roomId] ?? false;
      next.add(isJoining ? room.copyWith(isJoining: true) : room);
    }
    state = next;
  }

  void _handleSignalEvent(CallSignalEventDto event) {
    if (!ref.mounted) return;
    if (event.eventType.trim().toUpperCase() != 'ACTIVE_SFU_ROOM_AVAILABLE') {
      return;
    }
    applyRoomsPayload(event.payloadJson);
  }

  void _removeLiveGroupRoom(GroupCallSessionState groupState) {
    if (state.isEmpty) return;
    final filtered = <ActiveSfuRoomPrompt>[
      for (final room in state)
        if (!_matchesLiveGroupRoom(groupState, room)) room,
    ];
    if (filtered.length != state.length) {
      state = filtered;
    }
  }

  bool _matchesLiveGroupRoom(GroupCallSessionState groupState, ActiveSfuRoomPrompt room) {
    if (!groupState.isLiveSession) return false;
    if (groupState.roomId.isNotEmpty && groupState.roomId == room.roomId) return true;
    return room.conversationId.isNotEmpty && groupState.conversationId == room.conversationId;
  }
}

/// Parses `ACTIVE_SFU_ROOM_AVAILABLE` JSON safely without `dynamic` calls.
List<ActiveSfuRoomPrompt> parseActiveSfuRoomPrompts(String payloadJson) {
  final trimmed = payloadJson.trim();
  if (trimmed.isEmpty || !trimmed.startsWith('{')) {
    return const <ActiveSfuRoomPrompt>[];
  }
  try {
    final decoded = jsonDecode(trimmed);
    if (decoded is! Map<Object?, Object?>) {
      return const <ActiveSfuRoomPrompt>[];
    }
    final rawRooms = decoded['rooms'];
    if (rawRooms is! List<Object?>) {
      return const <ActiveSfuRoomPrompt>[];
    }
    final prompts = <ActiveSfuRoomPrompt>[];
    for (final item in rawRooms) {
      if (item is! Map<Object?, Object?>) continue;
      final roomId = _readNonEmptyString(item, 'room_id') ?? _readNonEmptyString(item, 'roomId');
      if (roomId == null) continue;
      final count = _readInt(item, 'participant_count') ?? _readInt(item, 'participantCount') ?? 0;
      if (count <= 0) continue;
      final conversationId = _readNonEmptyString(item, 'conversation_id') ??
          _readNonEmptyString(item, 'conversationId') ??
          '';
      final rawTitle =
          _readNonEmptyString(item, 'room_title') ?? _readNonEmptyString(item, 'roomTitle');
      final sframeRequired =
          _readBool(item, 'sframe_required') ?? _readBool(item, 'sframeRequired') ?? false;
      prompts.add(
        ActiveSfuRoomPrompt(
          roomId: roomId,
          conversationId: conversationId,
          roomTitle: safeConversationTitle(title: rawTitle, isGroup: true),
          participantCount: count,
          sframeRequired: sframeRequired,
        ),
      );
    }
    return prompts;
  } on FormatException {
    return const <ActiveSfuRoomPrompt>[];
  }
}

String? _readNonEmptyString(Map<Object?, Object?> map, String key) {
  final value = map[key];
  return value is String && value.isNotEmpty ? value : null;
}

bool? _readBool(Map<Object?, Object?> map, String key) {
  final value = map[key];
  return value is bool ? value : null;
}

int? _readInt(Map<Object?, Object?> map, String key) {
  final value = map[key];
  if (value is int) return value;
  if (value is num) return value.toInt();
  return null;
}
