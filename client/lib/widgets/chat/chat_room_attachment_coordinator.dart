import 'dart:async';

import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/media_cache_state.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/group_inspector_media_section.dart';
import 'package:chat_client/widgets/chat/media_lightbox_page.dart';
import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

const String _kVisual = 'visual_media';
const String _kDocument = 'document';
const String _kCapture = 'capture_photo';
const String _kSave = 'save';
const String _kShare = 'share';
const String _kOpen = 'open_external';

/// Default Option P1 native picker implementation for `mediaFilePathPickerProvider`.
Future<String?> defaultNativeMediaPathPicker(BuildContext context) async {
  final picked = await showAttachmentSourcePicker(
    context: context,
    bridge: _readBridgeOrFallback(context),
  );
  return picked?.path;
}

/// Resolves an attachment candidate from native Option P1 picker or a test-overridden
/// `mediaFilePathPickerProvider` callback.
Future<PickedMediaFile?> pickAttachmentCandidate({
  required BuildContext context,
  required WidgetRef ref,
  required Future<String?> Function(BuildContext) configuredPathPicker,
  Offset? desktopAnchorPosition,
}) async {
  if (identical(configuredPathPicker, defaultNativeMediaPathPicker)) {
    return showAttachmentSourcePicker(
      context: context,
      bridge: ref.read(mediaPickerBridgeProvider),
      desktopAnchorPosition: desktopAnchorPosition,
    );
  }
  final rawPath = await configuredPathPicker(context);
  return (rawPath == null || rawPath.trim().isEmpty)
      ? null
      : PickedMediaFile.fromLocalPath(rawPath.trim());
}

/// Filters active (non-revoked, non-desynced) media messages from a conversation timeline.
List<MessageDto> filterActiveMediaMessages(
  List<MessageDto> messages, {
  Set<String> desyncMessageIds = const <String>{},
}) {
  return messages
      .where((m) => isActiveMediaMessage(m, desyncMessageIds: desyncMessageIds))
      .toList();
}

/// Pure result of merging incoming attachments into the staging tray (`<= 5` files).
class StagingBatchMergeResult {
  const StagingBatchMergeResult({
    required this.drafts,
    required this.droppedExcess,
  });

  final List<ComposerAttachmentDraft> drafts;
  final List<PickedMediaFile> droppedExcess;

  int get truncatedCount => droppedExcess.length;
}

/// Merges [incoming] files into [existing] staging drafts, capping at [maxCount] (`5`).
StagingBatchMergeResult mergeStagedAttachments({
  required List<ComposerAttachmentDraft> existing,
  required List<PickedMediaFile> incoming,
  int maxCount = kMaxBatchAttachmentCount,
}) {
  final preserveOriginal =
      existing.any((d) => d.file.isImage && d.validation.isValid && d.preserveOriginalQuality);
  final next = List<ComposerAttachmentDraft>.of(existing);
  final excess = <PickedMediaFile>[];
  for (final file in incoming) {
    if (next.length < maxCount) {
      next.add(ComposerAttachmentDraft.fromFile(file, preserveOriginalQuality: preserveOriginal));
    } else {
      excess.add(file);
    }
  }
  return StagingBatchMergeResult(drafts: next, droppedExcess: excess);
}

/// Attempts to paste an image from OS clipboard via [bridge]; falls back to pasting plain text into
/// [textController] when clipboard holds no image.
Future<void> handleComposerClipboardPaste({
  required BuildContext context,
  required MediaPickerBridge bridge,
  required TextEditingController textController,
  required ValueChanged<PickedMediaFile> onImagePasted,
}) async {
  final locale = resolveAppLocale(context);
  try {
    final image = await bridge.readClipboardImage();
    if (!context.mounted) return;
    if (image != null) {
      onImagePasted(image);
      return;
    }
  } on MediaPickerException catch (error) {
    if (context.mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(L10nMediaMessages.resolve(error.messageKey, locale: locale))),
      );
    }
    return;
  }
  final clipData = await Clipboard.getData(Clipboard.kTextPlain);
  if (!context.mounted) return;
  final pastedText = clipData?.text;
  if (pastedText == null || pastedText.isEmpty) return;
  final value = textController.value;
  final sel = value.selection;
  final start = sel.isValid ? sel.start : value.text.length;
  final end = sel.isValid ? sel.end : value.text.length;
  textController.value = TextEditingValue(
    text: value.text.replaceRange(start, end, pastedText),
    selection: TextSelection.collapsed(offset: start + pastedText.length),
  );
}

/// Sends a single [draft] directly to [conversationId] via [extendedSdk] or [coreSdk].
Future<bool> sendMediaAttachmentToConversation({
  required String conversationId,
  required ComposerAttachmentDraft draft,
  required ChatMediaExtendedSdk? extendedSdk,
  required ChatCoreSdk coreSdk,
  String? caption,
}) async {
  try {
    if (extendedSdk != null) {
      await extendedSdk.sendMediaFileWithOptions(
        conversationId: conversationId,
        localFilePath: draft.file.path,
        caption: caption,
        preserveOriginalQuality: draft.preserveOriginalQuality,
      );
    } else {
      await coreSdk.sendMediaFile(
        conversationId: conversationId,
        localFilePath: draft.file.path,
        caption: caption,
      );
    }
    return true;
  } on Object {
    return false;
  }
}

/// Downloads (if not cached) and opens a media message from ChatRoom, Desktop Inspector,
/// or Mobile GroupDetailsPage.
Future<void> openConversationMediaItem({
  required BuildContext context,
  required WidgetRef ref,
  required ChatRoomArgs roomArgs,
  required MessageDto message,
}) async {
  final mediaId = message.mediaId ?? message.media?.mediaId;
  if (mediaId == null) return;
  final room = ref.read(chatRoomProvider(roomArgs));
  final rawCached = room.downloadedMediaPaths[mediaId];
  final cached = (rawCached != null && !isEvictedLocalMediaPath(rawCached)) ? rawCached : null;
  final localPath =
      cached ?? await ref.read(chatRoomProvider(roomArgs).notifier).downloadMedia(mediaId);
  if (!context.mounted) return;
  if (cached == null && localPath != null) {
    unawaited(ref.read(storagePressureControllerProvider.notifier).refresh());
  }
  await openMediaViewerForMessage(
    context: context,
    message: message,
    isExpired: ref.read(chatRoomProvider(roomArgs)).mediaExpiredIds.contains(mediaId),
    localPath: localPath,
    bridge: ref.read(mediaPickerBridgeProvider),
  );
}

/// Presents responsive attachment source selection (`< 720px` bottom sheet, `>= 720px` popover).
Future<PickedMediaFile?> showAttachmentSourcePicker({
  required BuildContext context,
  required MediaPickerBridge bridge,
  Offset? desktopAnchorPosition,
  int maxBytes = kMaxMediaAttachmentBytes,
}) async {
  final locale = resolveAppLocale(context);
  final size = MediaQuery.sizeOf(context);
  final selectedAction = await showAdaptiveActionMenu(
    context: context,
    sheetTitle: L10nMediaMessages.resolve(L10nMediaMessages.pickerLimitNote, locale: locale),
    globalPosition: size.width >= AppBreakpoints.mediumMinWidth
        ? (desktopAnchorPosition ?? Offset(AppSpacing.lg, size.height - 120))
        : null,
    actions: <AdaptiveActionItem>[
      AdaptiveActionItem(
        id: _kVisual,
        label: L10nMediaMessages.resolve(L10nMediaMessages.pickerVisualMedia, locale: locale),
        icon: Icons.photo_library_outlined,
      ),
      AdaptiveActionItem(
        id: _kDocument,
        label: L10nMediaMessages.resolve(L10nMediaMessages.pickerDocument, locale: locale),
        icon: Icons.insert_drive_file_outlined,
      ),
      AdaptiveActionItem(
        id: _kCapture,
        label: L10nMediaMessages.resolve(L10nMediaMessages.pickerCapturePhoto, locale: locale),
        icon: Icons.photo_camera_outlined,
      ),
    ],
  );
  if (selectedAction == null || !context.mounted) return null;
  try {
    return switch (selectedAction) {
      _kVisual => await bridge.pickVisualMedia(maxBytes: maxBytes),
      _kDocument => await bridge.pickDocument(maxBytes: maxBytes),
      _kCapture => await bridge.capturePhoto(maxBytes: maxBytes),
      _ => null,
    };
  } on MediaPickerException catch (error) {
    if (context.mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(L10nMediaMessages.resolve(error.messageKey, locale: locale))),
      );
    }
    return null;
  }
}

/// Opens [MediaLightboxPage] for images, a clean file action sheet (zero path leak) for other
/// attachments, or an expired-media dialog when [isExpired] is `true`.
Future<void> openMediaViewerForMessage({
  required BuildContext context,
  required MessageDto message,
  required bool isExpired,
  required String? localPath,
  MediaPickerBridge? bridge,
}) async {
  final locale = resolveAppLocale(context);
  final cleanName = _resolveCleanMessageFileName(message, locale: locale);
  if (isExpired) {
    await _showNoticeDialog(
      context,
      cleanName,
      L10nKeys.resolve(L10nKeys.errorMediaExpired, locale: locale),
      locale: locale,
    );
    return;
  }
  if (localPath == null || localPath.trim().isEmpty) {
    await _showNoticeDialog(
      context,
      cleanName,
      L10nMediaMessages.resolve(L10nMediaMessages.errorDownloadFailed, locale: locale),
      locale: locale,
    );
    return;
  }

  final effectiveBridge = bridge ?? _readBridgeOrFallback(context);
  final mime = message.media?.mimeType;
  if (mime?.toLowerCase().startsWith('image/') ?? false) {
    await Navigator.of(context).push<void>(
      MaterialPageRoute<void>(
        builder: (_) => MediaLightboxPage(
          localFilePath: localPath,
          fileName: cleanName,
          mimeType: mime,
          caption: message.bodyText,
          bridge: effectiveBridge,
        ),
      ),
    );
    return;
  }
  final sizeBytes = message.media?.sizeBytes ?? 0;
  final action = await showAdaptiveActionMenu(
    context: context,
    sheetTitle: sizeBytes > 0 ? '$cleanName (${formatFileSize(sizeBytes)})' : cleanName,
    actions: <AdaptiveActionItem>[
      AdaptiveActionItem(
        id: _kSave,
        label: L10nMediaMessages.resolve(L10nMediaMessages.actionSave, locale: locale),
        icon: Icons.download_outlined,
      ),
      AdaptiveActionItem(
        id: _kShare,
        label: L10nMediaMessages.resolve(L10nMediaMessages.actionShare, locale: locale),
        icon: Icons.share_outlined,
      ),
      AdaptiveActionItem(
        id: _kOpen,
        label: L10nMediaMessages.resolve(L10nMediaMessages.actionOpenExternal, locale: locale),
        icon: Icons.open_in_new,
      ),
    ],
  );
  if (action == _kSave) {
    unawaited(
      effectiveBridge.saveAsFile(
        sourcePath: localPath,
        suggestedFileName: cleanName,
        mimeType: mime,
      ),
    );
  } else if (action == _kShare) {
    unawaited(effectiveBridge.shareFile(path: localPath, mimeType: mime, title: cleanName));
  } else if (action == _kOpen) {
    unawaited(effectiveBridge.openWithSystemApp(path: localPath, mimeType: mime));
  }
}

Future<void> _showNoticeDialog(
  BuildContext context,
  String title,
  String content, {
  required String locale,
}) {
  final isApple = AppBreakpoints.isApplePlatform(Theme.of(context).platform);
  final closeLabel = L10nMediaMessages.resolve(L10nMediaMessages.actionClose, locale: locale);
  return showAdaptiveDialog<void>(
    context: context,
    builder: (dialogContext) => AlertDialog.adaptive(
      title: Text(title),
      content: Text(content),
      actions: <Widget>[
        if (isApple)
          CupertinoDialogAction(
            isDefaultAction: true,
            onPressed: () => Navigator.of(dialogContext).pop(),
            child: Text(closeLabel),
          )
        else
          TextButton(onPressed: () => Navigator.of(dialogContext).pop(), child: Text(closeLabel)),
      ],
    ),
  );
}

String _resolveCleanMessageFileName(MessageDto message, {required String locale}) {
  final clean = extractCleanFileName(message.media?.fileName ?? '');
  return clean.isNotEmpty && !looksLikeRawUuid(clean)
      ? clean
      : L10nMediaMessages.resolve(L10nMediaMessages.bubbleDefaultFileName, locale: locale);
}

MediaPickerBridge _readBridgeOrFallback(BuildContext context) {
  try {
    return ProviderScope.containerOf(context, listen: false).read(mediaPickerBridgeProvider);
  } on Object {
    return MediaPickerBridge();
  }
}
