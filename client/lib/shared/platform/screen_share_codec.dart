import 'package:chat_client/shared/platform/screen_share_models.dart';

export 'package:chat_client/shared/platform/screen_share_models.dart'
    show
        ScreenShareNativeEvent,
        ScreenShareNativeEventKind,
        ScreenSharePayloadParser,
        ScreenSharePreflightResult,
        ScreenShareSourceDescriptor,
        ScreenShareStartResult;

const int kMinScreenShareFps = 5;
const int kMaxScreenShareFps = 15;
const int kMinScreenShareBitrateKbps = 200;
const int kMaxScreenShareBitrateKbps = 800;

/// MethodChannel payload parsers separated from [ScreenShareBridge] to keep files concise.
abstract final class ScreenShareChannelCodec {
  static ScreenSharePreflightResult parsePreflightResult(
    Object? raw,
    String platformName, {
    required bool isMacOs,
  }) {
    if (raw is bool) {
      return ScreenSharePreflightResult(
        granted: raw,
        requiresRestart: !raw && isMacOs,
        canOpenSettings: !raw,
        platform: platformName,
      );
    }
    if (raw is Map<Object?, Object?>) {
      final granted = ScreenSharePayloadParser.readBool(raw, 'granted') ??
          ScreenSharePayloadParser.readBool(raw, 'allowed') ??
          false;
      return ScreenSharePreflightResult(
        granted: granted,
        requiresRestart:
            ScreenSharePayloadParser.readBool(raw, 'requiresRestart') ?? (!granted && isMacOs),
        canOpenSettings: ScreenSharePayloadParser.readBool(raw, 'canOpenSettings') ?? !granted,
        platform: ScreenSharePayloadParser.readString(raw, 'platform') ?? platformName,
        errorCode: ScreenSharePayloadParser.readString(raw, 'errorCode'),
        missingPackages: ScreenSharePayloadParser.readStringList(raw, 'missingPackages'),
        detail: ScreenSharePayloadParser.readString(raw, 'detail'),
      );
    }
    return ScreenSharePreflightResult(granted: !isMacOs, platform: platformName);
  }

  static List<ScreenShareSourceDescriptor> parseSourceList(Object? raw) {
    final listRaw = raw is List<Object?>
        ? raw
        : (raw is Map<Object?, Object?> ? raw['sources'] as List<Object?>? : null);
    if (listRaw == null) return const <ScreenShareSourceDescriptor>[];
    final sources = <ScreenShareSourceDescriptor>[];
    for (final item in listRaw) {
      if (item is! Map<Object?, Object?>) continue;
      final id = ScreenSharePayloadParser.readString(item, 'sourceId') ??
          ScreenSharePayloadParser.readString(item, 'source_id') ??
          ScreenSharePayloadParser.readString(item, 'id');
      if (id == null) continue;
      final kind = ScreenSharePayloadParser.readString(item, 'kind')?.toLowerCase();
      final isWindow = ScreenSharePayloadParser.readBool(item, 'isWindow') ??
          ScreenSharePayloadParser.readBool(item, 'is_window') ??
          (kind == 'window');
      sources.add(
        ScreenShareSourceDescriptor(
          sourceId: id,
          title: ScreenSharePayloadParser.readString(item, 'title') ??
              ScreenSharePayloadParser.readString(item, 'name') ??
              id,
          isWindow: isWindow,
          width: ScreenSharePayloadParser.readInt(item, 'width') ?? 0,
          height: ScreenSharePayloadParser.readInt(item, 'height') ?? 0,
          dpiScalePercent: ScreenSharePayloadParser.readDpiPercent(item),
          isPrimary: ScreenSharePayloadParser.readBool(item, 'isPrimary') ??
              ScreenSharePayloadParser.readBool(item, 'is_primary') ??
              false,
        ),
      );
    }
    return sources;
  }

  static ScreenShareStartResult? parseStartResult(
    Object? raw, {
    required String fallbackSourceId,
    required int fallbackFps,
    required int fallbackBitrate,
  }) {
    if (raw == null) return null;
    if (raw is int) {
      return ScreenShareStartResult(
        sourceId: fallbackSourceId,
        textureId: raw,
        fps: fallbackFps,
        bitrateKbps: fallbackBitrate,
      );
    }
    if (raw is! Map<Object?, Object?>) return null;
    return ScreenShareStartResult(
      textureId: ScreenSharePayloadParser.readInt(raw, 'textureId') ??
          ScreenSharePayloadParser.readInt(raw, 'texture_id'),
      sourceId: ScreenSharePayloadParser.readString(raw, 'sourceId') ??
          ScreenSharePayloadParser.readString(raw, 'source_id') ??
          fallbackSourceId,
      title: ScreenSharePayloadParser.readString(raw, 'title'),
      width: ScreenSharePayloadParser.readInt(raw, 'width') ?? 0,
      height: ScreenSharePayloadParser.readInt(raw, 'height') ?? 0,
      dpiScalePercent: ScreenSharePayloadParser.readDpiPercent(raw),
      fps: (ScreenSharePayloadParser.readInt(raw, 'fps') ?? fallbackFps)
          .clamp(kMinScreenShareFps, kMaxScreenShareFps),
      bitrateKbps: (ScreenSharePayloadParser.readInt(raw, 'bitrateKbps') ?? fallbackBitrate)
          .clamp(kMinScreenShareBitrateKbps, kMaxScreenShareBitrateKbps),
      awaitingPortal: ScreenSharePayloadParser.readBool(raw, 'awaitingPortal') ?? false,
      canceled: ScreenSharePayloadParser.readBool(raw, 'canceled') ?? false,
      errorCode: ScreenSharePayloadParser.readString(raw, 'errorCode'),
      missingPackages: ScreenSharePayloadParser.readStringList(raw, 'missingPackages'),
      installCommand: ScreenSharePayloadParser.readString(raw, 'installCommand'),
    );
  }
}
