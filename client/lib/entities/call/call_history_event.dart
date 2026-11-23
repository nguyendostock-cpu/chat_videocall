import 'dart:convert';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';

/// Outcome status of a persisted `MESSAGE_TYPE_CALL_EVENT` timeline record (`US-017`).
enum CallHistoryOutcome {
  missed,
  canceled,
  rejected,
  completed,
}

/// Parsed metadata for a `MESSAGE_TYPE_CALL_EVENT` chat timeline entry.
class CallHistoryEventMeta {
  const CallHistoryEventMeta({
    required this.outcome,
    required this.mediaKind,
    this.durationSecs = 0,
  });

  final CallHistoryOutcome outcome;
  final CallMediaKind mediaKind;
  final int durationSecs;

  /// Parses JSON or delimited `MESSAGE_TYPE_CALL_EVENT` body payloads safely.
  factory CallHistoryEventMeta.parse(String? rawBody) {
    final trimmed = rawBody?.trim() ?? '';
    if (trimmed.isEmpty) {
      return const CallHistoryEventMeta(
        outcome: CallHistoryOutcome.missed,
        mediaKind: CallMediaKind.audio,
      );
    }
    if (trimmed.startsWith('{')) {
      return _parseJson(trimmed);
    }
    return _parseText(trimmed);
  }

  /// Formats a human-readable localized summary string (e.g. `Cuộc gọi · 02:05`).
  String formatSummary({String locale = L10nKeys.localeVi}) {
    final base = switch (outcome) {
      CallHistoryOutcome.missed => L10nKeys.resolve(L10nKeys.callEventMissed, locale: locale),
      CallHistoryOutcome.canceled => L10nKeys.resolve(L10nKeys.callEventCanceled, locale: locale),
      CallHistoryOutcome.rejected => L10nKeys.resolve(L10nKeys.callEventRejected, locale: locale),
      CallHistoryOutcome.completed => L10nKeys.resolve(L10nKeys.callEventCompleted, locale: locale),
    };
    if (outcome == CallHistoryOutcome.completed && durationSecs > 0) {
      return '$base · ${formatDurationSecs(durationSecs)}';
    }
    return base;
  }

  static String formatDurationSecs(int totalSecs) {
    final safeSecs = totalSecs < 0 ? 0 : totalSecs;
    final hours = safeSecs ~/ 3600;
    final mins = (safeSecs % 3600) ~/ 60;
    final secs = safeSecs % 60;
    final mm = mins.toString().padLeft(2, '0');
    final ss = secs.toString().padLeft(2, '0');
    if (hours > 0) {
      return '$hours:$mm:$ss';
    }
    return '$mm:$ss';
  }

  static CallHistoryEventMeta _parseJson(String rawJson) {
    try {
      final decoded = jsonDecode(rawJson);
      if (decoded is! Map<Object?, Object?>) {
        return _parseText(rawJson);
      }
      final rawOutcome = decoded['outcome'] ?? decoded['status'] ?? decoded['reason'];
      final rawKind = decoded['media_kind'] ?? decoded['mediaKind'];
      final rawDuration = decoded['duration_secs'] ?? decoded['durationSecs'];
      final duration = switch (rawDuration) {
        final int v => v < 0 ? 0 : v,
        final num v => v < 0 ? 0 : v.toInt(),
        final String s => int.tryParse(s) ?? 0,
        _ => 0,
      };
      return CallHistoryEventMeta(
        outcome: _parseOutcome(rawOutcome is String ? rawOutcome : ''),
        mediaKind: _parseMediaKind(rawKind is String ? rawKind : ''),
        durationSecs: duration,
      );
    } on FormatException {
      return _parseText(rawJson);
    }
  }

  static CallHistoryEventMeta _parseText(String raw) {
    final upper = raw.toUpperCase();
    final parts = raw.split(':');
    var duration = 0;
    for (final part in parts) {
      final parsed = int.tryParse(part.trim());
      if (parsed != null && parsed >= 0) {
        duration = parsed;
      }
    }
    return CallHistoryEventMeta(
      outcome: _parseOutcome(upper),
      mediaKind: _parseMediaKind(upper),
      durationSecs: duration,
    );
  }

  static CallHistoryOutcome _parseOutcome(String raw) {
    final upper = raw.trim().toUpperCase();
    if (upper.contains('CANCEL')) {
      return CallHistoryOutcome.canceled;
    }
    if (upper.contains('REJECT') || upper.contains('DECLIN') || upper.contains('DND')) {
      return CallHistoryOutcome.rejected;
    }
    if (upper.contains('COMPLET') || upper.contains('NORMAL') || upper.contains('ENDED')) {
      return CallHistoryOutcome.completed;
    }
    return CallHistoryOutcome.missed;
  }

  static CallMediaKind _parseMediaKind(String raw) {
    return raw.trim().toUpperCase().contains('VIDEO') ? CallMediaKind.video : CallMediaKind.audio;
  }
}
