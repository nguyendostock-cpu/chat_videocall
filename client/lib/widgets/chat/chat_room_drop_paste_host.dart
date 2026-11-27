import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/chat_room_attachment_coordinator.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/message_composer_bar.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// FSD Layer 4 host wrapping a chat room timeline & composer with native desktop DnD overlay
/// (`primaryContainer` alpha `0.88`, `0` blur), `Ctrl/Cmd+V` paste, and `<= 5` staging tray.
class ChatRoomDropPasteHost extends ConsumerStatefulWidget {
  const ChatRoomDropPasteHost({
    required this.conversationId,
    required this.enabled,
    required this.e2eeEnabled,
    required this.onSendText,
    required this.onSendMedia,
    required this.content,
    super.key,
  });

  final String conversationId;
  final bool enabled;
  final bool e2eeEnabled;
  final Future<void> Function(String text) onSendText;
  final Future<bool> Function(String path, {String? caption, bool preserveOriginalQuality})
      onSendMedia;
  final Widget content;

  @override
  ConsumerState<ChatRoomDropPasteHost> createState() => _ChatRoomDropPasteHostState();
}

class _ChatRoomDropPasteHostState extends ConsumerState<ChatRoomDropPasteHost> {
  final _messageController = TextEditingController();
  StreamSubscription<DesktopDropEvent>? _dropSub;
  MediaPickerBridge? _subscribedBridge;
  List<ComposerAttachmentDraft> _drafts = const <ComposerAttachmentDraft>[];
  final Set<ComposerAttachmentDraft> _inFlightDrafts = Set<ComposerAttachmentDraft>.identity();
  bool _isSendingMedia = false;
  bool _isDraggingOver = false;
  int _sendEpoch = 0;

  @override
  void initState() {
    super.initState();
    _bindDropStream();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _bindDropStream();
  }

  @override
  void didUpdateWidget(covariant ChatRoomDropPasteHost oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.conversationId != widget.conversationId) {
      _sendEpoch++;
      _clearAllDrafts();
      _isSendingMedia = false;
      _messageController.clear();
    }
    if ((!widget.enabled || _isSendingMedia) && _isDraggingOver) {
      setState(() => _isDraggingOver = false);
    }
  }

  @override
  void dispose() {
    unawaited(_dropSub?.cancel());
    final bridge = _subscribedBridge ?? MediaPickerBridge();
    for (final draft in _drafts) {
      if (!_inFlightDrafts.contains(draft)) {
        draft.cleanupStagingIfNeeded(bridge);
      }
    }
    _messageController.dispose();
    super.dispose();
  }

  void _bindDropStream() {
    final bridge = ref.read(mediaPickerBridgeProvider);
    if (identical(_subscribedBridge, bridge)) return;
    unawaited(_dropSub?.cancel());
    _subscribedBridge = bridge;
    _dropSub = bridge.dropEvents.listen(_handleDropEvent);
  }

  void _handleDropEvent(DesktopDropEvent event) {
    if (!mounted) return;
    final accept = widget.enabled && !_isSendingMedia;
    switch (event.type) {
      case DesktopDropEventType.dragEntered:
        if (accept && !_isDraggingOver) setState(() => _isDraggingOver = true);
      case DesktopDropEventType.dragExited:
        if (_isDraggingOver) setState(() => _isDraggingOver = false);
      case DesktopDropEventType.filesDropped:
        if (_isDraggingOver) setState(() => _isDraggingOver = false);
        if (accept && event.files.isNotEmpty) _stageIncomingFiles(event.files);
    }
  }

  void _clearAllDrafts() {
    if (_drafts.isEmpty) return;
    final prev = _drafts;
    _drafts = const <ComposerAttachmentDraft>[];
    if (mounted) setState(() {});
    final bridge = ref.read(mediaPickerBridgeProvider);
    for (final draft in prev) {
      if (!_inFlightDrafts.contains(draft)) {
        draft.cleanupStagingIfNeeded(bridge);
      }
    }
  }

  void _removeDraftAt(int index) {
    if (_isSendingMedia || index < 0 || index >= _drafts.length) return;
    final removed = _drafts[index];
    setState(() => _drafts = List<ComposerAttachmentDraft>.of(_drafts)..removeAt(index));
    removed.cleanupStagingIfNeeded(ref.read(mediaPickerBridgeProvider));
  }

  void _stageIncomingFiles(List<PickedMediaFile> incoming) {
    if (_isSendingMedia || incoming.isEmpty) return;
    final merged = mergeStagedAttachments(existing: _drafts, incoming: incoming);
    setState(() => _drafts = merged.drafts);
    if (merged.truncatedCount > 0) {
      final bridge = ref.read(mediaPickerBridgeProvider);
      for (final excess in merged.droppedExcess) {
        if (excess.isStaging) unawaited(bridge.cleanupStagingFile(excess.path));
      }
      final locale = resolveAppLocale(context);
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(
          SnackBar(
            behavior: SnackBarBehavior.floating,
            margin: const EdgeInsets.fromLTRB(AppSpacing.lg, 0, AppSpacing.lg, 80),
            content: Text(
              L10nMediaMessages.resolve(L10nMediaMessages.multiDropLimitNotice, locale: locale),
            ),
          ),
        );
    }
  }

  Future<void> _pickAttachment() async {
    if (_isSendingMedia) return;
    final picked = await pickAttachmentCandidate(
      context: context,
      ref: ref,
      configuredPathPicker: ref.read(mediaFilePathPickerProvider),
    );
    if (mounted && picked != null) _stageIncomingFiles(<PickedMediaFile>[picked]);
  }

  Future<void> _sendComposer() async {
    final text = _messageController.text;
    if (_drafts.isEmpty) {
      if (text.trim().isEmpty) return;
      _messageController.clear();
      await widget.onSendText(text);
      return;
    }
    if (_isSendingMedia || !_drafts.every((d) => d.canSend)) return;
    final originConversationId = widget.conversationId;
    final bridge = ref.read(mediaPickerBridgeProvider);
    final extendedSdk = ref.read(chatMediaExtendedSdkProvider);
    final coreSdk = ref.read(chatCoreSdkProvider);
    final trimmed = text.trim();
    final firstCaption = trimmed.isEmpty ? null : trimmed;
    final batch = List<ComposerAttachmentDraft>.of(_drafts);
    final sendEpoch = _sendEpoch;
    _inFlightDrafts.addAll(batch);
    setState(() => _isSendingMedia = true);
    var sentCount = 0;
    try {
      for (var i = 0; i < batch.length; i++) {
        final draft = batch[i];
        final itemCaption = i == 0 ? firstCaption : null;
        final sent = (mounted && widget.conversationId == originConversationId)
            ? await widget.onSendMedia(
                draft.file.path,
                caption: itemCaption,
                preserveOriginalQuality: draft.preserveOriginalQuality,
              )
            : await sendMediaAttachmentToConversation(
                conversationId: originConversationId,
                draft: draft,
                extendedSdk: extendedSdk,
                coreSdk: coreSdk,
                caption: itemCaption,
              );
        if (!sent) break;
        sentCount++;
        _inFlightDrafts.remove(draft);
        draft.cleanupStagingIfNeeded(bridge);
      }
    } finally {
      final remaining = batch.sublist(sentCount);
      _inFlightDrafts.removeAll(remaining);
      if (mounted && widget.conversationId == originConversationId && _sendEpoch == sendEpoch) {
        setState(() {
          _isSendingMedia = false;
          _drafts = remaining;
          if (sentCount > 0 || remaining.isEmpty) _messageController.clear();
        });
      } else {
        for (final draft in remaining) {
          draft.cleanupStagingIfNeeded(bridge);
        }
      }
    }
  }

  void _handleComposerPaste() => unawaited(
        handleComposerClipboardPaste(
          context: context,
          bridge: ref.read(mediaPickerBridgeProvider),
          textController: _messageController,
          onImagePasted: (file) => _stageIncomingFiles(<PickedMediaFile>[file]),
        ),
      );

  KeyEventResult _handleHostKeyEvent(FocusNode node, KeyEvent event) {
    if (!widget.enabled || _isSendingMedia || event is! KeyDownEvent) {
      return KeyEventResult.ignored;
    }
    if (event.logicalKey != LogicalKeyboardKey.keyV) return KeyEventResult.ignored;
    final isApple = AppBreakpoints.isApplePlatform(Theme.of(context).platform);
    final keys = HardwareKeyboard.instance.logicalKeysPressed;
    final hasMod = isApple
        ? (keys.contains(LogicalKeyboardKey.metaLeft) ||
            keys.contains(LogicalKeyboardKey.metaRight))
        : (keys.contains(LogicalKeyboardKey.controlLeft) ||
            keys.contains(LogicalKeyboardKey.controlRight));
    final hasExtra = keys.contains(LogicalKeyboardKey.altLeft) ||
        keys.contains(LogicalKeyboardKey.altRight) ||
        keys.contains(LogicalKeyboardKey.shiftLeft) ||
        keys.contains(LogicalKeyboardKey.shiftRight);
    if (!hasMod || hasExtra) return KeyEventResult.ignored;
    unawaited(_pasteOutsideTextField());
    return KeyEventResult.handled;
  }

  Future<void> _pasteOutsideTextField() async {
    final locale = resolveAppLocale(context);
    try {
      final image = await ref.read(mediaPickerBridgeProvider).readClipboardImage();
      if (mounted && image != null) _stageIncomingFiles(<PickedMediaFile>[image]);
    } on MediaPickerException catch (error) {
      if (mounted) {
        ScaffoldMessenger.of(context)
          ..hideCurrentSnackBar()
          ..showSnackBar(
            SnackBar(
              behavior: SnackBarBehavior.floating,
              margin: const EdgeInsets.fromLTRB(AppSpacing.lg, 0, AppSpacing.lg, 80),
              content: Text(L10nMediaMessages.resolve(error.messageKey, locale: locale)),
            ),
          );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final canSendDrafts = _drafts.isNotEmpty && _drafts.every((d) => d.canSend) && !_isSendingMedia;
    return Focus(
      canRequestFocus: false,
      onKeyEvent: _handleHostKeyEvent,
      child: Stack(
        fit: StackFit.expand,
        children: <Widget>[
          Column(
            children: <Widget>[
              Expanded(child: widget.content),
              MessageComposerBar(
                controller: _messageController,
                enabled: widget.enabled,
                attachEnabled: !_isSendingMedia,
                hasPendingAttachment: _drafts.isNotEmpty,
                canSendPendingAttachment: canSendDrafts,
                onPasteShortcut: _handleComposerPaste,
                attachmentTray: _drafts.isEmpty
                    ? null
                    : ComposerAttachmentTray.fromDrafts(
                        drafts: _drafts,
                        e2eeEnabled: widget.e2eeEnabled,
                        isSending: _isSendingMedia,
                        onPreserveOriginalChanged: (v) => setState(
                          () => _drafts = _drafts.map((d) => d.withPreserveOriginal(v)).toList(),
                        ),
                        onRemoveAt: _removeDraftAt,
                      ),
                onAttachMedia: () => unawaited(_pickAttachment()),
                onSendText: () => unawaited(_sendComposer()),
              ),
            ],
          ),
          if (_isDraggingOver && widget.enabled && !_isSendingMedia) _buildDropOverlay(context),
        ],
      ),
    );
  }

  Widget _buildDropOverlay(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final locale = resolveAppLocale(context);
    return Positioned.fill(
      child: IgnorePointer(
        child: ColoredBox(
          color: colors.primaryContainer.withValues(alpha: 0.88),
          child: Center(
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.xl),
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: colors.surfaceContainerLowest,
                  borderRadius: BorderRadius.circular(AppRadii.lg),
                  border: Border.all(color: colors.primary, width: 2),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppSpacing.xxl,
                    vertical: AppSpacing.xl,
                  ),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Icon(Icons.file_upload_outlined, size: 44, color: colors.primary),
                      const SizedBox(height: AppSpacing.sm),
                      Text(
                        L10nMediaMessages.resolve(
                          L10nMediaMessages.dndOverlayTitle,
                          locale: locale,
                        ),
                        textAlign: TextAlign.center,
                        style: theme.textTheme.titleMedium?.copyWith(color: colors.onSurface),
                      ),
                      const SizedBox(height: AppSpacing.xs),
                      Text(
                        L10nMediaMessages.resolve(
                          L10nMediaMessages.dndOverlaySubtitle,
                          locale: locale,
                        ),
                        textAlign: TextAlign.center,
                        style: theme.textTheme.bodySmall?.copyWith(
                          color: colors.onSurfaceVariant,
                          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
