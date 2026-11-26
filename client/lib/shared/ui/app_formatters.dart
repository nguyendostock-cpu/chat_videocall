final RegExp _hyphenUuidPattern = RegExp(
  r'[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}',
);
final RegExp _compactHexUuidPattern = RegExp(r'^[0-9a-fA-F]{32}$');

/// Returns `true` when [value] is or embeds a raw UUID/32-hex identifier.
bool looksLikeRawUuid(String value) {
  final trimmed = value.trim();
  if (trimmed.isEmpty) return false;
  if (_compactHexUuidPattern.hasMatch(trimmed)) return true;
  return _hyphenUuidPattern.hasMatch(trimmed);
}

/// Returns a human-friendly conversation title, never leaking raw UUIDs.
String safeConversationTitle({
  required String? title,
  required bool isGroup,
  String fallbackIfEmpty = 'Cuộc trò chuyện',
}) {
  final trimmed = title?.trim() ?? '';
  if (trimmed.isEmpty || looksLikeRawUuid(trimmed)) {
    return isGroup ? 'Nhóm chat' : fallbackIfEmpty;
  }
  return trimmed;
}

/// Formats conversation list timestamps (`HH:mm`, `Hôm qua`, `dd/MM`, `dd/MM/yy`).
String formatConversationTime(int? timestampMs, {DateTime? now}) {
  if (timestampMs == null || timestampMs <= 0) return '';
  final dt = DateTime.fromMillisecondsSinceEpoch(timestampMs).toLocal();
  final ref = (now ?? DateTime.now()).toLocal();
  if (_isSameYmd(dt, ref)) {
    return '${_twoDigits(dt.hour)}:${_twoDigits(dt.minute)}';
  }
  final yesterday = DateTime(ref.year, ref.month, ref.day - 1);
  if (_isSameYmd(dt, yesterday)) {
    return 'Hôm qua';
  }
  if (dt.year == ref.year) {
    return '${_twoDigits(dt.day)}/${_twoDigits(dt.month)}';
  }
  return '${_twoDigits(dt.day)}/${_twoDigits(dt.month)}/'
      '${_twoDigits(dt.year % 100)}';
}

/// Formats a message timestamp as `HH:mm` in local time.
String formatMessageClockTime(int timestampMs) {
  if (timestampMs <= 0) return '';
  final dt = DateTime.fromMillisecondsSinceEpoch(timestampMs).toLocal();
  return '${_twoDigits(dt.hour)}:${_twoDigits(dt.minute)}';
}

/// Formats timeline date separators (`Hôm nay`, `Hôm qua`, `dd/MM/yyyy`).
String formatDateSeparator(int timestampMs, {DateTime? now}) {
  final dt = DateTime.fromMillisecondsSinceEpoch(timestampMs).toLocal();
  final ref = (now ?? DateTime.now()).toLocal();
  if (_isSameYmd(dt, ref)) {
    return 'Hôm nay';
  }
  final yesterday = DateTime(ref.year, ref.month, ref.day - 1);
  if (_isSameYmd(dt, yesterday)) {
    return 'Hôm qua';
  }
  return '${_twoDigits(dt.day)}/${_twoDigits(dt.month)}/${dt.year}';
}

/// Returns `true` when [aMs] and [bMs] fall on the same local calendar day.
bool isSameCalendarDay(int aMs, int bMs) {
  final a = DateTime.fromMillisecondsSinceEpoch(aMs).toLocal();
  final b = DateTime.fromMillisecondsSinceEpoch(bMs).toLocal();
  return _isSameYmd(a, b);
}

/// Formats call duration as `mm:ss` or `hh:mm:ss`.
String formatCallDuration(Duration duration) {
  if (duration.isNegative) return '00:00';
  final totalSeconds = duration.inSeconds;
  final hours = totalSeconds ~/ 3600;
  final minutes = (totalSeconds % 3600) ~/ 60;
  final seconds = totalSeconds % 60;
  if (hours > 0) {
    return '${_twoDigits(hours)}:${_twoDigits(minutes)}:'
        '${_twoDigits(seconds)}';
  }
  return '${_twoDigits(minutes)}:${_twoDigits(seconds)}';
}

/// Formats non-negative preview durations as `MM:SS` or `H:MM:SS`.
String formatPreviewDurationSecs(int totalSecs) {
  final safeSecs = totalSecs < 0 ? 0 : totalSecs;
  final hours = safeSecs ~/ 3600;
  final minutes = (safeSecs % 3600) ~/ 60;
  final seconds = safeSecs % 60;
  final mm = _twoDigits(minutes);
  final ss = _twoDigits(seconds);
  if (hours > 0) {
    return '$hours:$mm:$ss';
  }
  return '$mm:$ss';
}

/// Formats byte sizes as `B`, `KB`, or `MB`.
String formatFileSize(int bytes) {
  if (bytes <= 0) return '0 B';
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) {
    return '${(bytes / 1024).toStringAsFixed(1)} KB';
  }
  return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
}

bool _isSameYmd(DateTime a, DateTime b) {
  return a.year == b.year && a.month == b.month && a.day == b.day;
}

String _twoDigits(int value) => value.toString().padLeft(2, '0');
