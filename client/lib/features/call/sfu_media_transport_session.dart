import 'dart:convert';

import 'package:chat_client/entities/call/sfu_call_gateway.dart';

final RegExp _kSfuUuidPattern = RegExp(
  r'^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$',
);

/// Returns `true` when [value] is a valid RFC-4122 UUID accepted by `chat-sfu-node`.
bool isValidSfuUuid(String? value) => value != null && _kSfuUuidPattern.hasMatch(value.trim());

/// Normalized media track source for SFU producers (`camera`, `screen_share`, `audio`).
enum SfuTrackSource {
  audio,
  camera,
  screenShare,
}

/// Resolves [SfuTrackSource] honoring `source_kind` (`"screen_share"` / `"camera"` / `"microphone"`)
/// first and falling back to `kind` (`"audio"` / `"video"` / legacy `"screen_share"`).
SfuTrackSource resolveSfuTrackSource({String? kind, String? sourceKind}) {
  final normalizedSource = sourceKind?.trim().toLowerCase();
  if (normalizedSource != null && normalizedSource.isNotEmpty) {
    if (normalizedSource == 'screen_share' ||
        normalizedSource == 'screenshare' ||
        normalizedSource == 'screen') {
      return SfuTrackSource.screenShare;
    }
    if (normalizedSource == 'microphone' ||
        normalizedSource == 'audio' ||
        normalizedSource == 'opus' ||
        normalizedSource == 'opus_audio') {
      return SfuTrackSource.audio;
    }
    if (normalizedSource == 'camera') {
      return SfuTrackSource.camera;
    }
  }
  final normalizedKind = kind?.trim().toLowerCase();
  if (normalizedKind == 'screen_share' ||
      normalizedKind == 'screenshare' ||
      normalizedKind == 'screen') {
    return SfuTrackSource.screenShare;
  }
  if (normalizedKind == 'audio' ||
      normalizedKind == 'opus' ||
      normalizedKind == 'opus_audio' ||
      normalizedKind == 'microphone') {
    return SfuTrackSource.audio;
  }
  return SfuTrackSource.camera;
}

/// Remote producer entry returned inside `JOIN` `active_producers`.
class SfuActiveProducerDescriptor {
  const SfuActiveProducerDescriptor({
    required this.producerId,
    required this.userId,
    required this.source,
    this.sourceTitle,
  });

  final String producerId;
  final String userId;
  final SfuTrackSource source;
  final String? sourceTitle;
}

/// Decodes a JSON object string returned by `sfuSendControl`, returning an empty map on error.
Map<String, Object?> decodeSfuJsonObject(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return const <String, Object?>{};
  try {
    final decoded = jsonDecode(trimmed);
    if (decoded is Map) {
      return <String, Object?>{
        for (final entry in decoded.entries) entry.key.toString(): entry.value,
      };
    }
  } on FormatException {
    // Ignore malformed control payload.
  }
  return const <String, Object?>{};
}

/// Parses `active_producers` returned by `JOIN` (`chat-sfu-node` `ProducerInfoView`).
List<SfuActiveProducerDescriptor> parseActiveProducersFromJoin(String rawJson) {
  final root = decodeSfuJsonObject(rawJson);
  final rawList = root['active_producers'] ?? root['activeProducers'];
  if (rawList is! List) return const <SfuActiveProducerDescriptor>[];
  final result = <SfuActiveProducerDescriptor>[];
  for (final item in rawList) {
    if (item is! Map) continue;
    final map = <String, Object?>{
      for (final entry in item.entries) entry.key.toString(): entry.value,
    };
    final pid = _readNonEmpty(map, const <String>['producer_id', 'producerId']);
    final uid = _readNonEmpty(map, const <String>['user_id', 'userId', 'peer_user_id']);
    if (pid == null || uid == null || !isValidSfuUuid(pid)) continue;
    final kind = _readNonEmpty(map, const <String>['kind']);
    final sourceKind = _readNonEmpty(map, const <String>['source_kind', 'sourceKind']);
    final title = _readNonEmpty(map, const <String>['source_title', 'sourceTitle', 'title']);
    result.add(
      SfuActiveProducerDescriptor(
        producerId: pid,
        userId: uid,
        source: resolveSfuTrackSource(kind: kind, sourceKind: sourceKind),
        sourceTitle: title,
      ),
    );
  }
  return result;
}

/// Tracks per-room SFU `recv`/`send` transport UUIDs, real `CONSUME` UUIDs, and local screen-share
/// `PRODUCE` UUIDs (`BLK-G3-P3-02`, `MED-G3-P3-01`).
class SfuMediaTransportSession {
  String _roomId = '';
  String? _recvTransportId;
  String? _sendTransportId;
  String? _localCameraProducerId;
  String? _localScreenShareProducerId;
  final Map<String, String> _producerToConsumer = <String, String>{};
  final Map<String, SfuTrackSource> _producerSources = <String, SfuTrackSource>{};

  String? get recvTransportId => _recvTransportId;
  String? get sendTransportId => _sendTransportId;
  String? get localCameraProducerId => _localCameraProducerId;
  String? get localScreenShareProducerId => _localScreenShareProducerId;

  SfuTrackSource? trackSourceForProducer(String producerId) => _producerSources[producerId];

  void bindRoom(String roomId) {
    if (roomId.isEmpty || _roomId == roomId) return;
    reset();
    _roomId = roomId;
  }

  void reset() {
    _roomId = '';
    _recvTransportId = null;
    _sendTransportId = null;
    _localCameraProducerId = null;
    _localScreenShareProducerId = null;
    _producerToConsumer.clear();
    _producerSources.clear();
  }

  void recordProducerSource(String producerId, SfuTrackSource source) {
    if (producerId.isNotEmpty) {
      _producerSources[producerId] = source;
    }
  }

  void setLocalCameraProducerId(String? producerId) {
    _localCameraProducerId = producerId;
    if (producerId != null && producerId.isNotEmpty) {
      _producerSources[producerId] = SfuTrackSource.camera;
    }
  }

  String? takeLocalCameraProducerId() {
    final existing = _localCameraProducerId;
    _localCameraProducerId = null;
    if (existing != null) {
      _producerSources.remove(existing);
    }
    return existing;
  }

  void forgetProducer(String producerId) {
    _producerToConsumer.remove(producerId);
    _producerSources.remove(producerId);
  }

  String? takeLocalScreenShareProducerId() {
    final existing = _localScreenShareProducerId;
    _localScreenShareProducerId = null;
    if (existing != null) {
      _producerSources.remove(existing);
    }
    return existing;
  }

  /// Ensures a single `recv` or `send` transport exists for [roomId] via `CREATE_TRANSPORT`.
  Future<String?> ensureTransport({
    required SfuCallGateway gateway,
    required String roomId,
    required String direction,
  }) async {
    if (roomId.isEmpty) return null;
    bindRoom(roomId);
    final cached = direction == 'recv' ? _recvTransportId : _sendTransportId;
    if (isValidSfuUuid(cached)) return cached;
    try {
      final raw = await gateway.sfuSendControl(
        roomId: roomId,
        action: 'CREATE_TRANSPORT',
        params: <String, Object?>{'direction': direction},
      );
      final parsed = decodeSfuJsonObject(raw);
      final transportId = _readNonEmpty(parsed, const <String>['transport_id', 'transportId']);
      if (!isValidSfuUuid(transportId)) return null;
      if (direction == 'recv') {
        _recvTransportId = transportId;
      } else {
        _sendTransportId = transportId;
      }
      return transportId;
    } on Object {
      return null;
    }
  }

  /// Consumes a remote [producerId] UUID on the room's `recv` transport and returns the real UUID.
  Future<String?> consumeProducer({
    required SfuCallGateway gateway,
    required String roomId,
    required String producerId,
    SfuTrackSource? source,
  }) async {
    if (roomId.isEmpty || !isValidSfuUuid(producerId)) return null;
    bindRoom(roomId);
    if (source != null) {
      _producerSources[producerId] = source;
    }
    final cached = _producerToConsumer[producerId];
    if (isValidSfuUuid(cached)) return cached;
    final transportId = await ensureTransport(
      gateway: gateway,
      roomId: roomId,
      direction: 'recv',
    );
    if (transportId == null) return null;
    try {
      final raw = await gateway.sfuSendControl(
        roomId: roomId,
        action: 'CONSUME',
        params: <String, Object?>{
          'transport_id': transportId,
          'producer_id': producerId,
        },
      );
      final parsed = decodeSfuJsonObject(raw);
      final consumerId = _readNonEmpty(parsed, const <String>['consumer_id', 'consumerId']);
      if (!isValidSfuUuid(consumerId)) return null;
      _producerToConsumer[producerId] = consumerId!;
      return consumerId;
    } on Object {
      return null;
    }
  }

  /// Publishes a local screen-share video stream (`source_kind: "screen_share"`) on `send` transport.
  Future<String?> produceScreenShare({
    required SfuCallGateway gateway,
    required String roomId,
  }) async {
    if (roomId.isEmpty) return null;
    bindRoom(roomId);
    final transportId = await ensureTransport(
      gateway: gateway,
      roomId: roomId,
      direction: 'send',
    );
    if (transportId == null) return null;
    try {
      final raw = await gateway.sfuSendControl(
        roomId: roomId,
        action: 'PRODUCE',
        params: <String, Object?>{
          'transport_id': transportId,
          'kind': 'video',
          'source_kind': 'screen_share',
        },
      );
      final parsed = decodeSfuJsonObject(raw);
      final producerId = _readNonEmpty(parsed, const <String>['producer_id', 'producerId']);
      if (producerId == null) return null;
      _localScreenShareProducerId = producerId;
      _producerSources[producerId] = SfuTrackSource.screenShare;
      return producerId;
    } on Object {
      return null;
    }
  }
}

String? _readNonEmpty(Map<String, Object?> map, List<String> keys) {
  for (final key in keys) {
    final raw = map[key];
    if (raw is String && raw.trim().isNotEmpty) {
      return raw.trim();
    }
  }
  return null;
}

/// Parses a `CALL_UPGRADE_TO_SFU` envelope into [SfuJoinInfo], returning `null` if incomplete.
SfuJoinInfo? parseInboundUpgradeJoinInfo(SfuEventEnvelope event) {
  final roomId = event.roomId.trim();
  if (roomId.isEmpty) return null;
  final payload = event.payload;
  final endpoint = _readNonEmpty(payload, const <String>['sfu_signaling_endpoint', 'sfuEndpoint']);
  final token = _readNonEmpty(payload, const <String>['call_join_token', 'callJoinToken']);
  if (endpoint == null || token == null) return null;
  final callId = _readNonEmpty(payload, const <String>['call_id', 'callId']) ?? roomId;
  final rawPeers = payload['participant_user_ids'];
  final peers = rawPeers is List
      ? <String>[
          for (final item in rawPeers)
            if (item != null && item.toString().trim().isNotEmpty) item.toString().trim(),
        ]
      : const <String>[];
  return SfuJoinInfo(
    callId: callId,
    roomId: roomId,
    sfuSignalingEndpoint: endpoint,
    callJoinToken: token,
    participantUserIds: peers,
    expiresInSecs: (payload['expires_in_secs'] as num?)?.toInt() ?? 300,
    canPublish: payload['can_publish'] as bool? ?? true,
    canScreenShare: payload['can_screen_share'] as bool? ?? true,
    sframeRequired:
        payload['sframe_required'] as bool? ?? payload['sframeRequired'] as bool? ?? false,
  );
}
