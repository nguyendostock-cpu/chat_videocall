import 'package:chat_client/entities/call/sfu_call_entities.dart';

/// Priority ordering with 1.5s Active Speaker hysteresis and safe SFU JSON payload readers.
class SfuParticipantSorter {
  SfuParticipantSorter({
    this.hysteresisMs = 1500,
    int Function()? nowMs,
  }) : _nowMs = nowMs ?? _defaultNowMs;

  final int hysteresisMs;
  final int Function() _nowMs;
  final Map<String, int> _lastSpokeAtMs = <String, int>{};

  static int _defaultNowMs() => DateTime.now().millisecondsSinceEpoch;

  /// Records the latest Active Speaker user IDs (`<= 4`) and stamps hysteresis timestamps.
  List<String> recordActiveSpeakers(List<String> speakerIds) {
    final now = _nowMs();
    final deduped = <String>[];
    for (final raw in speakerIds) {
      final id = raw.trim();
      if (id.isNotEmpty && !deduped.contains(id)) {
        deduped.add(id);
        _lastSpokeAtMs[id] = now;
        if (deduped.length >= kMaxActiveSpeakerPriority) {
          break;
        }
      }
    }
    _lastSpokeAtMs.removeWhere((_, ts) => now - ts > hysteresisMs * 2);
    return deduped;
  }

  /// Sorts participants: Pinned -> Active/Recent Speakers -> Camera On -> Other remote -> Local.
  List<SfuParticipantView> sort({
    required List<SfuParticipantView> participants,
    required List<String> activeSpeakerIds,
    String? pinnedUserId,
  }) {
    final now = _nowMs();
    final indexed = participants.asMap().entries.toList();
    indexed.sort((a, b) {
      final rankA = _rank(a.value, activeSpeakerIds, pinnedUserId, now);
      final rankB = _rank(b.value, activeSpeakerIds, pinnedUserId, now);
      if (rankA != rankB) {
        return rankA.compareTo(rankB);
      }
      return a.key.compareTo(b.key);
    });
    return <SfuParticipantView>[for (final entry in indexed) entry.value];
  }

  int _rank(
    SfuParticipantView participant,
    List<String> activeSpeakerIds,
    String? pinnedUserId,
    int now,
  ) {
    if (pinnedUserId != null && participant.userId == pinnedUserId) {
      return 0;
    }
    final activeIdx = activeSpeakerIds.indexOf(participant.userId);
    if (activeIdx >= 0) {
      return 10 + activeIdx;
    }
    final recentSpokeAt = _lastSpokeAtMs[participant.userId];
    if (recentSpokeAt != null && now - recentSpokeAt <= hysteresisMs) {
      return 20;
    }
    if (participant.isLocal) {
      return 50;
    }
    if (participant.cameraEnabled && !participant.isAudioFirst) {
      return 30;
    }
    return 40;
  }

  void clear() => _lastSpokeAtMs.clear();
}

/// Safe non-dynamic payload field extraction for `SfuEventEnvelope.payload`.
abstract final class SfuPayloadReader {
  static String? readString(Map<String, Object?> payload, List<String> keys) {
    for (final key in keys) {
      final raw = payload[key];
      if (raw is String && raw.trim().isNotEmpty) {
        return raw.trim();
      }
    }
    return null;
  }

  static bool? readBool(Map<String, Object?> payload, List<String> keys) {
    for (final key in keys) {
      final raw = payload[key];
      if (raw is bool) return raw;
    }
    return null;
  }

  static int? readInt(Map<String, Object?> payload, List<String> keys) {
    for (final key in keys) {
      final raw = payload[key];
      if (raw is int) return raw;
      if (raw is num) return raw.toInt();
    }
    return null;
  }

  static List<String> readStringList(Map<String, Object?> payload, List<String> keys) {
    for (final key in keys) {
      final raw = payload[key];
      if (raw is List<Object?>) {
        return <String>[
          for (final item in raw)
            if (item is String && item.trim().isNotEmpty) item.trim(),
        ];
      }
    }
    return const <String>[];
  }
}
