import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/chat/chat_room_banners.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/chat/chat_room_app_bar.dart';
import 'package:chat_client/widgets/chat/chat_room_attachment_coordinator.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
import 'package:chat_client/widgets/chat/message_composer_bar.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ChatRoomPage extends ConsumerStatefulWidget {
  const ChatRoomPage({
    required this.conversationId,
    this.anchorRowId,
    this.isGroup = false,
    this.onStartGroupSfuCall,
    this.onToggleInspector,
    this.onOpenSearch,
    this.onBackPressed,
    this.embeddedMode = false,
    this.showLowStorageBanner = true,
    super.key,
  });

  final String conversationId;
  final int? anchorRowId;
  final bool isGroup;
  final VoidCallback? onStartGroupSfuCall;
  final VoidCallback? onToggleInspector;
  final VoidCallback? onOpenSearch;
  final VoidCallback? onBackPressed;
  final bool embeddedMode;
  final bool showLowStorageBanner;

  @override
  ConsumerState<ChatRoomPage> createState() => _ChatRoomPageState();
}

class _ChatRoomPageState extends ConsumerState<ChatRoomPage> {
  final _messageController = TextEditingController();
  ComposerAttachmentDraft? _draft;
  bool _isSendingMedia = false;

  ChatRoomArgs get _args =>
      ChatRoomArgs(conversationId: widget.conversationId, anchorRowId: widget.anchorRowId);

  @override
  void initState() {
    super.initState();
    _syncActiveConversation();
  }

  @override
  void didUpdateWidget(covariant ChatRoomPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.conversationId != widget.conversationId) {
      _clearDraft();
      _syncActiveConversation();
    }
  }

  void _syncActiveConversation() => WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        ref.read(activeConversationIdProvider.notifier).setActive(widget.conversationId);
      });

  @override
  void dispose() {
    _draft?.cleanupStagingIfNeeded(ref.read(mediaPickerBridgeProvider));
    _messageController.dispose();
    super.dispose();
  }

  void _pushCallPathIfNeeded(String targetPath) {
    final router = GoRouter.maybeOf(context);
    if (router != null && currentRouterUri(router).path != Uri.parse(targetPath).path) {
      unawaited(router.push(targetPath));
    }
  }

  bool _guardExistingCall() => handleActiveCallGuard(
        context,
        callState: ref.read(callControllerProvider),
        groupState: ref.read(groupCallControllerProvider),
        conversationId: widget.conversationId,
        onNavigateCall: _pushCallPathIfNeeded,
      );

  Future<void> _startCall(CallMediaKind kind, String peerDisplayName) async {
    if (_guardExistingCall()) return;
    var peerUserId = '';
    try {
      final detail =
          await ref.read(chatCoreSdkProvider).getConversationDetails(widget.conversationId);
      peerUserId = findDirectPeerUserId(
            detail: detail,
            localUserId: ref.read(authSessionProvider)?.user.id ?? '',
          ) ??
          '';
    } on Object {
      // Keep empty peerUserId rather than misusing conversationId as userId.
    }
    if (!mounted) return;
    final callId = await ref.read(callControllerProvider.notifier).startOutgoingCall(
          conversationId: widget.conversationId,
          peerUserId: peerUserId,
          peerDisplayName: peerDisplayName,
          mediaKind: kind,
        );
    if (mounted && callId != null) _pushCallPathIfNeeded(AppRoutes.callPath(callId));
  }

  Future<void> _handleGroupSfuCall(String roomTitle) async {
    if (widget.onStartGroupSfuCall != null) {
      widget.onStartGroupSfuCall!();
      return;
    }
    if (_guardExistingCall()) return;
    final joined = await ref
        .read(groupCallControllerProvider.notifier)
        .joinOrStartGroupCall(conversationId: widget.conversationId, roomTitle: roomTitle);
    final errMsg = !joined ? ref.read(groupCallControllerProvider).errorMessage : null;
    if (mounted && errMsg != null && errMsg.isNotEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(errMsg)));
    }
  }

  ConversationSummaryDto? _findConversation(AsyncValue<List<ConversationSummaryDto>> async) =>
      async.asData?.value.where((item) => item.id == widget.conversationId).firstOrNull;

  String _resolveConversationTitle(AsyncValue<List<ConversationSummaryDto>> async) =>
      safeConversationTitle(title: _findConversation(async)?.title, isGroup: widget.isGroup);

  Map<String, String> _resolveMemberNames() {
    final p = groupDetailsProvider(widget.conversationId);
    final members = ref.exists(p) ? ref.watch(p).asData?.value.members : null;
    if (members == null || members.isEmpty) return const <String, String>{};
    return <String, String>{
      for (final m in members)
        if (m.displayName.trim().isNotEmpty) m.userId: m.displayName.trim(),
    };
  }

  Future<void> _openReportDialog({String? messageId, String? targetUserId}) => showDialog<void>(
        context: context,
        builder: (_) => ReportAbuseDialog(
          onSubmitReport: (reason, details) async {
            final notifier = ref.read(safetyControllerProvider.notifier);
            final id = await notifier.submitReport(
              reason: reason,
              conversationId: widget.conversationId,
              messageId: messageId,
              targetUserId: targetUserId,
              details: details,
            );
            return id != null
                ? null
                : (ref.read(safetyControllerProvider).errorMessage ?? 'Không thể gửi báo cáo.');
          },
        ),
      );

  void _clearDraft({bool cleanupStaging = true}) {
    final prev = _draft;
    if (prev == null) return;
    _draft = null;
    if (mounted) setState(() {});
    if (cleanupStaging) prev.cleanupStagingIfNeeded(ref.read(mediaPickerBridgeProvider));
  }

  Future<void> _sendComposer() async {
    final draft = _draft;
    final text = _messageController.text;
    if (draft == null) {
      if (text.trim().isEmpty) return;
      _messageController.clear();
      await ref.read(chatRoomProvider(_args).notifier).sendTextMessage(text);
      return;
    }
    if (_isSendingMedia || !draft.canSend) return;
    _messageController.clear();
    _isSendingMedia = true;
    _clearDraft(cleanupStaging: false);
    try {
      await draft.dispatchSend(
        send: ref.read(chatRoomProvider(_args).notifier).sendMediaFile,
        bridge: ref.read(mediaPickerBridgeProvider),
        rawCaption: text,
      );
    } finally {
      if (mounted) setState(() => _isSendingMedia = false);
    }
  }

  Future<void> _pickAttachment() async {
    final picked = await pickAttachmentCandidate(
      context: context,
      ref: ref,
      configuredPathPicker: ref.read(mediaFilePathPickerProvider),
    );
    if (!mounted || picked == null) return;
    _clearDraft();
    setState(() => _draft = ComposerAttachmentDraft.fromFile(picked));
  }

  Future<void> _openEditDialog(MessageDto msg) async {
    if (msg.serverMsgId == null) return;
    final body = await showDialog<String>(
      context: context,
      builder: (_) => EditMessageDialog(initialBody: msg.bodyText ?? ''),
    );
    if (mounted && body != null) {
      await ref.read(chatRoomProvider(_args).notifier).editMessage(msg.serverMsgId!, body);
    }
  }

  Future<void> _openMediaViewer(MessageDto msg) async {
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    if (mediaId == null) return;
    final room = ref.read(chatRoomProvider(_args));
    final cached = room.downloadedMediaPaths[mediaId];
    final localPath =
        cached ?? await ref.read(chatRoomProvider(_args).notifier).downloadMedia(mediaId);
    if (!mounted) return;
    if (cached == null && localPath != null) {
      unawaited(ref.read(storagePressureControllerProvider.notifier).refresh());
    }
    await openMediaViewerForMessage(
      context: context,
      message: msg,
      isExpired: ref.read(chatRoomProvider(_args)).mediaExpiredIds.contains(mediaId),
      localPath: localPath,
      bridge: ref.read(mediaPickerBridgeProvider),
    );
  }

  @override
  Widget build(BuildContext context) {
    final room = ref.watch(chatRoomProvider(_args));
    final connectionState = ref.watch(connectionStateProvider);
    final roomTitle = ref.watch(conversationListProvider.select(_resolveConversationTitle));
    final e2eeState = ref.watch(e2eeControllerProvider(widget.conversationId));

    return LayoutBuilder(
      builder: (context, constraints) => Scaffold(
        appBar: ChatRoomAppBar(
          conversationId: widget.conversationId,
          roomTitle: roomTitle,
          isGroup: widget.isGroup,
          embeddedMode: widget.embeddedMode,
          isCompactApple: AppBreakpoints.isApplePlatform(Theme.of(context).platform) &&
              constraints.maxWidth < AppBreakpoints.mediumMinWidth,
          showFullGroupCallLabel: constraints.maxWidth >= 480,
          conversationRemoved: room.conversationRemoved,
          connectionState: connectionState,
          e2eeEnabled: e2eeState.enabled,
          hasKeyChangeWarning: e2eeState.hasUnverifiedKeyChange,
          onOpenSafetyNumber: () => unawaited(
            showSafetyNumberDialog(context: context, conversationId: widget.conversationId),
          ),
          onBackPressed: widget.onBackPressed,
          onStartGroupSfuCall: () => unawaited(_handleGroupSfuCall(roomTitle)),
          onStartAudioCall: () => unawaited(_startCall(CallMediaKind.audio, roomTitle)),
          onStartVideoCall: () => unawaited(_startCall(CallMediaKind.video, roomTitle)),
          onOpenSearch: widget.onOpenSearch ??
              () => unawaited(
                    context.push(AppRoutes.searchPath(conversationId: widget.conversationId)),
                  ),
          onOpenReport: () => unawaited(_openReportDialog()),
          onToggleInspector: widget.onToggleInspector ??
              () => unawaited(context.push(AppRoutes.groupDetailsPath(widget.conversationId))),
        ),
        body: _buildRoomBody(context, room, roomTitle),
      ),
    );
  }

  Widget _buildRoomBody(BuildContext context, ChatRoomState room, String roomTitle) {
    final roomNotifier = ref.read(chatRoomProvider(_args).notifier);
    final e2eeProvider = e2eeControllerProvider(widget.conversationId);
    final e2eeState = ref.watch(e2eeProvider);
    final storageHealth = ref.watch(storagePressureControllerProvider);
    final storageNotifier = ref.read(storagePressureControllerProvider.notifier);
    final myRole = ref.watch(conversationListProvider.select((v) => _findConversation(v)?.myRole));
    final draft = _draft;

    return Column(
      children: <Widget>[
        ChatRoomNoticeBanners(
          room: room,
          e2eeState: e2eeState,
          storageHealth: storageHealth,
          showLowStorageBanner: widget.showLowStorageBanner,
          onQuickClearMediaCache: () => unawaited(storageNotifier.quickClearMediaCache()),
          onRefreshStorage: () => unawaited(storageNotifier.refresh()),
          onVerifySafetyNumber: (peerId) => unawaited(
            showSafetyNumberDialog(
              context: context,
              conversationId: widget.conversationId,
              peerUserId: peerId,
            ),
          ),
          onAcceptNewKey: (peerId) =>
              unawaited(ref.read(e2eeProvider.notifier).acceptKeyChange(peerId)),
          onBackPressed: widget.onBackPressed ?? () => context.pop(),
        ),
        Expanded(
          child: room.isLoading
              ? ColoredBox(
                  color: AppSemanticColors.of(context).chatCanvasSurface,
                  child: const Center(child: AdaptiveLoadingIndicator()),
                )
              : MessageBubbleList(
                  messages: room.messages,
                  currentUserId: ref.watch(authSessionProvider)?.user.id,
                  currentUserRole: myRole,
                  isGroup: widget.isGroup,
                  roomTitle: roomTitle,
                  conversationId: widget.conversationId,
                  anchorRowId: widget.anchorRowId,
                  memberNamesById: _resolveMemberNames(),
                  highlightedRowId: room.highlightedRowId,
                  mediaExpiredIds: room.mediaExpiredIds,
                  mediaProgress: room.mediaProgress,
                  downloadedMediaPaths: room.downloadedMediaPaths,
                  thumbnailPaths: room.thumbnailPaths,
                  failedMediaIds: room.failedMediaIds,
                  hasMoreOlder: room.hasMoreOlder,
                  isLoadingMore: room.isLoadingMore,
                  desyncMessageIds: e2eeState.desyncMessageIds,
                  resyncingMessageIds: e2eeState.resyncingMessageIds,
                  onRetryDesync: (id) =>
                      unawaited(ref.read(e2eeProvider.notifier).requestResync(id)),
                  onLoadOlder: () => unawaited(roomNotifier.loadOlderMessages()),
                  onRetryOutbox: (id) => unawaited(roomNotifier.retryOutboxMessage(id)),
                  onEditMessage: (msg) => unawaited(_openEditDialog(msg)),
                  onRevokeMessage: (id) => unawaited(roomNotifier.revokeMessage(id)),
                  onOpenMedia: (msg) => unawaited(_openMediaViewer(msg)),
                  onCancelMediaTransfer: (id) => unawaited(roomNotifier.cancelMediaTransfer(id)),
                  onRequestThumbnail: (id) => unawaited(roomNotifier.loadMediaThumbnail(id)),
                  onReportMessage: (msg) => unawaited(
                    _openReportDialog(messageId: msg.serverMsgId, targetUserId: msg.senderId),
                  ),
                ),
        ),
        MessageComposerBar(
          controller: _messageController,
          enabled: !room.conversationRemoved,
          hasPendingAttachment: draft != null,
          canSendPendingAttachment: (draft?.canSend ?? false) && !_isSendingMedia,
          attachmentTray: draft == null
              ? null
              : ComposerAttachmentTray.fromDraft(
                  draft: draft,
                  e2eeEnabled: e2eeState.enabled,
                  onPreserveOriginalChanged: (v) =>
                      setState(() => _draft = draft.withPreserveOriginal(v)),
                  onRemove: _clearDraft,
                ),
          onAttachMedia: () => unawaited(_pickAttachment()),
          onSendText: () => unawaited(_sendComposer()),
        ),
      ],
    );
  }
}
