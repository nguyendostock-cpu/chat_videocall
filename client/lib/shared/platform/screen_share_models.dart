/// Event kinds emitted over `chat.videocall/screen_share_events` across 5 OSes (`US-028`, `US-029`).
enum ScreenShareNativeEventKind {
  started,
  stopped,
  portalCanceled,
  portalMissing,
}

/// Typed event forwarded from native OS screen-capture channels.
class ScreenShareNativeEvent {
  const ScreenShareNativeEvent({
    required this.kind,
    this.sourceId,
    this.title,
    this.textureId,
    this.width = 0,
    this.height = 0,
    this.dpiScalePercent = 100,
    this.reason,
    this.errorCode,
    this.missingPackages = const <String>[],
    this.installCommand,
    this.detail,
  });

  final ScreenShareNativeEventKind kind;
  final String? sourceId;
  final String? title;
  final int? textureId;
  final int width;
  final int height;
  final int dpiScalePercent;
  final String? reason;
  final String? errorCode;
  final List<String> missingPackages;
  final String? installCommand;
  final String? detail;
}

/// Result of checking OS-level screen capture permissions (e.g. macOS TCC `CGPreflightScreenCaptureAccess`).
class ScreenSharePreflightResult {
  const ScreenSharePreflightResult({
    required this.granted,
    this.requiresRestart = false,
    this.canOpenSettings = false,
    this.platform,
    this.errorCode,
    this.missingPackages = const <String>[],
    this.detail,
  });

  final bool granted;
  final bool requiresRestart;
  final bool canOpenSettings;
  final String? platform;
  final String? errorCode;
  final List<String> missingPackages;
  final String? detail;
}

/// Descriptor of an available display or window returned by `listSources`.
class ScreenShareSourceDescriptor {
  const ScreenShareSourceDescriptor({
    required this.sourceId,
    required this.title,
    required this.isWindow,
    this.width = 0,
    this.height = 0,
    this.dpiScalePercent = 100,
    this.isPrimary = false,
  });

  final String sourceId;
  final String title;
  final bool isWindow;
  final int width;
  final int height;
  final int dpiScalePercent;
  final bool isPrimary;
}

/// Result of `startScreenShare` carrying native GPU `textureId`, DPI scaling, and async Portal state.
class ScreenShareStartResult {
  const ScreenShareStartResult({
    required this.sourceId,
    this.textureId,
    this.title,
    this.width = 0,
    this.height = 0,
    this.dpiScalePercent = 100,
    this.fps = 12,
    this.bitrateKbps = 450,
    this.awaitingPortal = false,
    this.canceled = false,
    this.errorCode,
    this.missingPackages = const <String>[],
    this.installCommand,
  });

  final int? textureId;
  final String sourceId;
  final String? title;
  final int width;
  final int height;
  final int dpiScalePercent;
  final int fps;
  final int bitrateKbps;
  final bool awaitingPortal;
  final bool canceled;
  final String? errorCode;
  final List<String> missingPackages;
  final String? installCommand;
}

/// Safe typed map readers for parsing `ScreenShareBridge` MethodChannel/EventChannel payloads.
abstract final class ScreenSharePayloadParser {
  static String? readString(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is String && value.isNotEmpty ? value : null;
  }

  static bool? readBool(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is bool ? value : null;
  }

  static int? readInt(Map<Object?, Object?> map, String key) {
    final value = map[key];
    if (value is int) return value;
    if (value is num) return value.toInt();
    return null;
  }

  static int readDpiPercent(Map<Object?, Object?> map) {
    final pct = readInt(map, 'dpiScalePercent') ??
        readInt(map, 'dpi_scale_percent') ??
        readInt(map, 'dpi_scale_pct') ??
        readInt(map, 'dpiScalePct') ??
        100;
    return pct <= 0 ? 100 : pct;
  }

  static List<String> readStringList(Map<Object?, Object?> map, String key) {
    final raw = map[key];
    if (raw is! List<Object?>) return const <String>[];
    return <String>[
      for (final item in raw)
        if (item is String && item.isNotEmpty) item,
    ];
  }

  static List<String> extractStringList(Object? details, String key) {
    if (details is Map<Object?, Object?>) {
      return readStringList(details, key);
    }
    return const <String>[];
  }

  static String? extractString(Object? details, String key) {
    if (details is Map<Object?, Object?>) {
      return readString(details, key);
    }
    return null;
  }

  static ScreenShareNativeEvent? parseNativeEvent(Object? rawEvent) {
    if (rawEvent is! Map<Object?, Object?>) return null;
    final type = readString(rawEvent, 'type') ?? readString(rawEvent, 'event');
    if (type == null) return null;
    final normalized = type.trim().toLowerCase();
    return switch (normalized) {
      'screen_share_started' => ScreenShareNativeEvent(
          kind: ScreenShareNativeEventKind.started,
          sourceId: readString(rawEvent, 'sourceId') ?? readString(rawEvent, 'source_id'),
          title: readString(rawEvent, 'title'),
          textureId: readInt(rawEvent, 'textureId') ?? readInt(rawEvent, 'texture_id'),
          width: readInt(rawEvent, 'width') ?? 0,
          height: readInt(rawEvent, 'height') ?? 0,
          dpiScalePercent: readDpiPercent(rawEvent),
        ),
      'screen_share_stopped' || 'source_closed' => ScreenShareNativeEvent(
          kind: ScreenShareNativeEventKind.stopped,
          sourceId: readString(rawEvent, 'sourceId') ?? readString(rawEvent, 'source_id'),
          textureId: readInt(rawEvent, 'textureId') ?? readInt(rawEvent, 'texture_id'),
          reason: readString(rawEvent, 'reason') ??
              (normalized == 'source_closed' ? 'source_closed' : 'user_stopped'),
        ),
      'portal_canceled' || 'android_projection_denied' => ScreenShareNativeEvent(
          kind: ScreenShareNativeEventKind.portalCanceled,
          reason: readString(rawEvent, 'reason') ?? 'user_canceled',
        ),
      'portal_missing' || 'linux_portal_unavailable' => ScreenShareNativeEvent(
          kind: ScreenShareNativeEventKind.portalMissing,
          errorCode: readString(rawEvent, 'errorCode') ?? 'LINUX_PORTAL_UNAVAILABLE',
          missingPackages: readStringList(rawEvent, 'missingPackages'),
          installCommand: readString(rawEvent, 'installCommand'),
          detail: readString(rawEvent, 'detail'),
        ),
      _ => null,
    };
  }
}
