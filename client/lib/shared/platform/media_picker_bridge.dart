import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

const String kMediaPickerChannelName = 'chat.videocall/media_picker';
const String kMediaActionsChannelName = 'chat.videocall/media_actions';
const int kMaxMediaAttachmentBytes = 25 * 1024 * 1024;
const int kMaxAvatarBytes = 5 * 1024 * 1024;
const int kMaxBatchAttachmentCount = 5;

const Set<String> kAllowedAvatarExtensions = <String>{'.jpg', '.jpeg', '.png', '.webp'};
const Set<String> kAllowedAvatarMimes = <String>{'image/jpeg', 'image/png', 'image/webp'};

final Set<String> kForbiddenAttachmentExtensions = Set<String>.unmodifiable(
  '.exe .com .bat .cmd .ps1 .psm1 .vbs .vbe .js .jse .wsf .wsh .hta .msi .msp .scr .pif .lnk '
          '.url .scf .reg .cpl .msc .jar .py .sh .desktop .command .terminal .pkg .dmg .app '
          '.appimage .run .bin .elf .dll .so .dylib .html .htm .svg .wasm'
      .split(' '),
);

const Set<String> _kForbiddenMimes = <String>{
  'image/svg+xml',
  'text/html',
  'application/javascript',
  'text/javascript',
  'application/wasm',
  'application/x-msdownload',
  'application/x-executable',
};

enum MediaPickerErrorCode {
  payloadTooLarge,
  permissionDenied,
  unavailable,
  blockedExecutableType,
  alreadyActive,
  platformError,
}

class MediaPickerException implements Exception {
  const MediaPickerException(this.code, [this.message]);

  final MediaPickerErrorCode code;
  final String? message;

  String get messageKey => switch (code) {
        MediaPickerErrorCode.payloadTooLarge => L10nMediaMessages.errorTooLarge,
        MediaPickerErrorCode.permissionDenied => L10nMediaMessages.errorPermissionDenied,
        MediaPickerErrorCode.unavailable => L10nMediaMessages.errorUnavailable,
        MediaPickerErrorCode.blockedExecutableType => L10nMediaMessages.errorBlockedExecutable,
        MediaPickerErrorCode.alreadyActive => L10nMediaMessages.errorPickerAlreadyActive,
        MediaPickerErrorCode.platformError => L10nMediaMessages.errorInvalidFile,
      };
}

class PickedMediaFile {
  const PickedMediaFile({
    required this.path,
    required this.fileName,
    required this.mimeType,
    required this.sizeBytes,
    this.isStaging = false,
  });

  factory PickedMediaFile.fromLocalPath(
    String localPath, {
    int sizeBytes = 0,
    bool isStaging = false,
  }) {
    final trimmed = localPath.trim();
    final name = extractCleanFileName(trimmed);
    return PickedMediaFile(
      path: trimmed,
      fileName: name,
      mimeType: inferMimeTypeFromFileName(name),
      sizeBytes: sizeBytes,
      isStaging: isStaging,
    );
  }

  final String path;
  final String fileName;
  final String mimeType;
  final int sizeBytes;
  final bool isStaging;

  bool get isImage => mimeType.toLowerCase().startsWith('image/');
  String get cleanFileName => extractCleanFileName(fileName.isNotEmpty ? fileName : path);

  static PickedMediaFile? fromChannelMap(Map<Object?, Object?>? raw) {
    final path = raw?['path'];
    if (path is! String || path.trim().isEmpty) return null;
    final rawName = raw!['fileName'];
    final rawMime = raw['mimeType'];
    final rawSize = raw['sizeBytes'];
    final name = rawName is String && rawName.trim().isNotEmpty
        ? rawName.trim()
        : extractCleanFileName(path);
    final mime = rawMime is String && rawMime.trim().isNotEmpty
        ? rawMime.trim()
        : inferMimeTypeFromFileName(name);
    return PickedMediaFile(
      path: path.trim(),
      fileName: name,
      mimeType: mime,
      sizeBytes: rawSize is num && rawSize > 0 ? rawSize.toInt() : 0,
      isStaging: raw['isStaging'] == true,
    );
  }
}

enum DesktopDropEventType { dragEntered, dragExited, filesDropped }

class DesktopDropEvent {
  const DesktopDropEvent({required this.type, this.files = const <PickedMediaFile>[]});

  final DesktopDropEventType type;
  final List<PickedMediaFile> files;
}

enum AttachmentValidationIssue { none, invalidPath, tooLarge, forbiddenExtension }

class AttachmentValidationResult {
  const AttachmentValidationResult({required this.issue, this.messageKey});

  static const AttachmentValidationResult valid = AttachmentValidationResult(
    issue: AttachmentValidationIssue.none,
  );

  final AttachmentValidationIssue issue;
  final String? messageKey;
  bool get isValid => issue == AttachmentValidationIssue.none;
}

/// Validates a picked attachment candidate against size caps and forbidden executable/web formats.
AttachmentValidationResult validateAttachmentCandidate(
  PickedMediaFile candidate, {
  int maxBytes = kMaxMediaAttachmentBytes,
}) {
  if (candidate.path.trim().isEmpty) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.invalidPath,
      messageKey: L10nMediaMessages.errorInvalidFile,
    );
  }
  if (candidate.sizeBytes > maxBytes) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.tooLarge,
      messageKey: L10nMediaMessages.errorTooLarge,
    );
  }
  if (_kForbiddenMimes.contains(candidate.mimeType.trim().toLowerCase()) ||
      kForbiddenAttachmentExtensions.contains(_ext(candidate.cleanFileName)) ||
      kForbiddenAttachmentExtensions.contains(_ext(candidate.path))) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.forbiddenExtension,
      messageKey: L10nMediaMessages.errorForbiddenExtension,
    );
  }
  return AttachmentValidationResult.valid;
}

/// Validates an avatar candidate (`<= 5 MiB`, strictly JPEG/PNG/WebP; rejects GIF, video, exec).
AttachmentValidationResult validateAvatarCandidate(
  PickedMediaFile candidate, {
  int maxBytes = kMaxAvatarBytes,
}) {
  if (candidate.path.trim().isEmpty) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.invalidPath,
      messageKey: L10nMediaMessages.errorInvalidFile,
    );
  }
  final mime = candidate.mimeType.trim().toLowerCase();
  final nameExt = _ext(candidate.cleanFileName);
  final pathExt = _ext(candidate.path);
  if (_kForbiddenMimes.contains(mime) ||
      kForbiddenAttachmentExtensions.contains(nameExt) ||
      kForbiddenAttachmentExtensions.contains(pathExt)) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.forbiddenExtension,
      messageKey: L10nMediaMessages.errorForbiddenExtension,
    );
  }
  if (candidate.sizeBytes > maxBytes) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.tooLarge,
      messageKey: L10nMediaMessages.avatarErrorTooLarge,
    );
  }
  final hasAllowedExt =
      kAllowedAvatarExtensions.contains(nameExt) || kAllowedAvatarExtensions.contains(pathExt);
  final hasAllowedMime =
      kAllowedAvatarMimes.contains(mime) || (mime == 'application/octet-stream' && hasAllowedExt);
  if (!hasAllowedExt || !hasAllowedMime) {
    return const AttachmentValidationResult(
      issue: AttachmentValidationIssue.forbiddenExtension,
      messageKey: L10nMediaMessages.avatarErrorFormat,
    );
  }
  return AttachmentValidationResult.valid;
}

/// Extracts only the final filename segment, stripping any Unix/Windows directory prefixes.
String extractCleanFileName(String rawValue) {
  final normalized = rawValue.trim().replaceAll('\\', '/');
  final slash = normalized.lastIndexOf('/');
  return (slash >= 0 ? normalized.substring(slash + 1) : normalized).trim();
}

/// Best-effort MIME inference from filename extension for local paths.
String inferMimeTypeFromFileName(String fileName) => switch (_ext(fileName)) {
      '.jpg' || '.jpeg' => 'image/jpeg',
      '.png' => 'image/png',
      '.webp' => 'image/webp',
      '.gif' => 'image/gif',
      '.heic' || '.heif' => 'image/heic',
      '.mp4' || '.m4v' || '.mov' => 'video/mp4',
      '.webm' => 'video/webm',
      '.mp3' || '.m4a' || '.aac' || '.ogg' || '.wav' => 'audio/mpeg',
      '.pdf' => 'application/pdf',
      _ => 'application/octet-stream',
    };

String _ext(String fileName) {
  final clean = extractCleanFileName(fileName).toLowerCase();
  final dot = clean.lastIndexOf('.');
  return (dot <= 0 || dot >= clean.length - 1) ? '' : clean.substring(dot);
}

/// Native 5-OS MethodChannel bridge for `chat.videocall/media_picker` & `media_actions`.
class MediaPickerBridge {
  MediaPickerBridge({MethodChannel? pickerChannel, MethodChannel? actionsChannel})
      : _picker = pickerChannel ?? const MethodChannel(kMediaPickerChannelName),
        _actions = actionsChannel ?? const MethodChannel(kMediaActionsChannelName);

  final MethodChannel _picker;
  final MethodChannel _actions;
  final StreamController<DesktopDropEvent> _dropController =
      StreamController<DesktopDropEvent>.broadcast();
  bool _dropHandlerBound = false;

  /// Broadcast stream of native desktop drag-and-drop events on `chat.videocall/media_picker`.
  Stream<DesktopDropEvent> get dropEvents {
    if (!_dropHandlerBound) {
      _dropHandlerBound = true;
      _picker.setMethodCallHandler(_handleIncomingPickerCall);
    }
    return _dropController.stream;
  }

  Future<void> _handleIncomingPickerCall(MethodCall call) async {
    final controller = _dropController;
    if (controller.isClosed) return;
    switch (call.method) {
      case 'onDragEntered':
        controller.add(const DesktopDropEvent(type: DesktopDropEventType.dragEntered));
      case 'onDragExited':
        controller.add(const DesktopDropEvent(type: DesktopDropEventType.dragExited));
      case 'onFilesDropped':
        final rawArgs = call.arguments;
        if (rawArgs is! List<Object?>) return;
        final files = <PickedMediaFile>[];
        for (final entry in rawArgs) {
          if (entry is Map<Object?, Object?>) {
            final parsed = PickedMediaFile.fromChannelMap(entry);
            if (parsed != null) files.add(parsed);
          }
        }
        if (files.isNotEmpty) {
          controller.add(DesktopDropEvent(type: DesktopDropEventType.filesDropped, files: files));
        }
      default:
        break;
    }
  }

  void dispose() {
    if (_dropHandlerBound) {
      _dropHandlerBound = false;
      _picker.setMethodCallHandler(null);
    }
    if (!_dropController.isClosed) {
      unawaited(_dropController.close());
    }
  }

  Future<PickedMediaFile?> pickVisualMedia({
    int maxBytes = kMaxMediaAttachmentBytes,
    bool allowVideo = true,
  }) =>
      _pick('pickVisualMedia', <String, Object?>{'maxBytes': maxBytes, 'allowVideo': allowVideo});

  Future<PickedMediaFile?> pickDocument({int maxBytes = kMaxMediaAttachmentBytes}) =>
      _pick('pickDocument', <String, Object?>{'maxBytes': maxBytes});

  Future<PickedMediaFile?> capturePhoto({int maxBytes = kMaxMediaAttachmentBytes}) =>
      _pick('capturePhoto', <String, Object?>{'maxBytes': maxBytes});

  Future<PickedMediaFile?> readClipboardImage({int maxBytes = kMaxMediaAttachmentBytes}) async {
    try {
      return await _pick('readClipboardImage', <String, Object?>{'maxBytes': maxBytes});
    } on MediaPickerException catch (e) {
      if (e.code == MediaPickerErrorCode.unavailable) return null;
      rethrow;
    }
  }

  Future<bool> cleanupStagingFile(String path) =>
      _bool(_picker, 'cleanupStagingFile', path, <String, Object?>{'path': path});

  Future<bool> openWithSystemApp({required String path, String? mimeType}) => _bool(
        _actions,
        'openWithSystemApp',
        path,
        <String, Object?>{'path': path, 'mimeType': mimeType},
      );

  Future<String?> saveAsFile({
    required String sourcePath,
    required String suggestedFileName,
    String? mimeType,
  }) async {
    if (sourcePath.trim().isEmpty) return null;
    try {
      return await _actions.invokeMethod<String>('saveAsFile', <String, Object?>{
        'sourcePath': sourcePath,
        'suggestedFileName': extractCleanFileName(suggestedFileName),
        'mimeType': mimeType,
      });
    } on Object {
      return null;
    }
  }

  Future<bool> shareFile({required String path, String? mimeType, String? title}) => _bool(
        _actions,
        'shareFile',
        path,
        <String, Object?>{'path': path, 'mimeType': mimeType, 'title': title},
      );

  Future<PickedMediaFile?> _pick(String method, Map<String, Object?> args) async {
    try {
      return PickedMediaFile.fromChannelMap(
        await _picker.invokeMapMethod<Object?, Object?>(method, args),
      );
    } on MissingPluginException {
      throw const MediaPickerException(MediaPickerErrorCode.unavailable);
    } on PlatformException catch (error) {
      final code = switch (error.code) {
        'PAYLOAD_TOO_LARGE' => MediaPickerErrorCode.payloadTooLarge,
        'PERMISSION_DENIED' => MediaPickerErrorCode.permissionDenied,
        'UNAVAILABLE' => MediaPickerErrorCode.unavailable,
        'BLOCKED_EXECUTABLE_TYPE' => MediaPickerErrorCode.blockedExecutableType,
        'ALREADY_ACTIVE' => MediaPickerErrorCode.alreadyActive,
        _ => MediaPickerErrorCode.platformError,
      };
      throw MediaPickerException(code, error.message);
    }
  }

  Future<bool> _bool(
    MethodChannel ch,
    String method,
    String path,
    Map<String, Object?> args,
  ) async {
    if (path.trim().isEmpty) return false;
    try {
      return (await ch.invokeMethod<bool>(method, args)) ?? false;
    } on Object {
      return false;
    }
  }
}

final mediaPickerBridgeProvider = Provider<MediaPickerBridge>((ref) {
  final bridge = MediaPickerBridge();
  ref.onDispose(bridge.dispose);
  return bridge;
});
