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
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_app_bar.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
import 'package:chat_client/widgets/chat/message_composer_bar.dart';
import 'package:chat_client/widgets/e2ee/e2ee_key_change_banner.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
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

  ChatRoomArgs get _args => ChatRoomArgs(
        conversationId: widget.conversationId,
        anchorRowId: widget.anchorRowId,
      );

  @override
  void initState() {
    super.initState();
    _syncActiveConversation();
  }

  @override
  void didUpdateWidget(covariant ChatRoomPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.conversationId != widget.conversationId) {
      _syncActiveConversation();
    }
  }

  void _syncActiveConversation() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      ref.read(activeConversationIdProvider.notifier).setActive(widget.conversationId);
    });
  }

  @override
  void dispose() {
    _messageController.dispose();
    super.dispose();
  }

  Future<void> _startCall(CallMediaKind kind, String peerDisplayName) async {
    var peerUserId = '';
    try {
      final detail = await ref.read(chatCoreSdkProvider).getConversationDetails(
            widget.conversationId,
          );
      final localUserId = ref.read(authSessionProvider)?.user.id ?? '';
      peerUserId = findDirectPeerUserId(detail: detail, localUserId: localUserId) ?? '';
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
    if (!mounted || callId == null) return;
    await context.push(AppRoutes.callPath(callId));
  }

  Future<void> _handleGroupSfuCall(String roomTitle) async {
    final overrideCallback = widget.onStartGroupSfuCall;
    if (overrideCallback != null) {
      overrideCallback();
      return;
    }
    final joined = await ref.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
          conversationId: widget.conversationId,
          roomTitle: roomTitle,
        );
    if (!mounted) return;
    final groupState = ref.read(groupCallControllerProvider);
    if (!joined) {
      final errMsg = groupState.errorMessage;
      if (errMsg != null && errMsg.isNotEmpty) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(errMsg)));
      }
    }
  }

  ConversationSummaryDto? _findConversation(
    AsyncValue<List<ConversationSummaryDto>> conversationsAsync,
  ) {
    final conversations = conversationsAsync.asData?.value;
    if (conversations == null) return null;
    for (final item in conversations) {
      if (item.id == widget.conversationId) return item;
    }
    return null;
  }

  String _resolveConversationTitle(AsyncValue<List<ConversationSummaryDto>> conversationsAsync) {
    final conv = _findConversation(conversationsAsync);
    final trimmed = conv?.title.trim();
    if (trimmed != null && trimmed.isNotEmpty) return trimmed;
    return 'Phòng ${widget.conversationId}';
  }

  Future<void> _openReportDialog({String? messageId, String? targetUserId}) async {
    await showDialog<void>(
      context: context,
      builder: (_) => ReportAbuseDialog(
        onSubmitReport: (reason, details) async {
          final reportId = await ref.read(safetyControllerProvider.notifier).submitReport(
                reason: reason,
                conversationId: widget.conversationId,
                messageId: messageId,
                targetUserId: targetUserId,
                details: details,
              );
          if (reportId != null) return null;
          return ref.read(safetyControllerProvider).errorMessage ?? 'Không thể gửi báo cáo.';
        },
      ),
    );
  }

  Future<void> _sendText() async {
    final text = _messageController.text;
    if (text.trim().isEmpty) return;
    _messageController.clear();
    await ref.read(chatRoomProvider(_args).notifier).sendTextMessage(text);
  }

  Future<void> _pickAndSendMedia() async {
    final picker = ref.read(mediaFilePathPickerProvider);
    final filePath = await picker(context);
    if (!mounted || filePath == null || filePath.trim().isEmpty) return;
    await ref.read(chatRoomProvider(_args).notifier).sendMediaFile(filePath.trim());
  }

  Future<void> _openEditDialog(MessageDto msg) async {
    final serverMsgId = msg.serverMsgId;
    if (serverMsgId == null) return;
    final newBody = await showDialog<String>(
      context: context,
      builder: (_) => EditMessageDialog(initialBody: msg.bodyText ?? ''),
    );
    if (!mounted || newBody == null) return;
    await ref.read(chatRoomProvider(_args).notifier).editMessage(serverMsgId, newBody);
  }

  Future<void> _openMediaViewer(MessageDto msg) async {
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    if (mediaId == null) return;
    final localPath = await ref.read(chatRoomProvider(_args).notifier).downloadMedia(mediaId);
    if (!mounted) return;
    if (localPath != null) {
      unawaited(ref.read(storagePressureControllerProvider.notifier).refresh());
    }
    final isExpired = ref.read(chatRoomProvider(_args)).mediaExpiredIds.contains(mediaId);
    await showMediaViewerDialog(
      context: context,
      message: msg,
      isExpired: isExpired,
      localPath: localPath,
    );
  }

  @override
  Widget build(BuildContext context) {
    final provider = chatRoomProvider(_args);
    final isLoading = ref.watch(provider.select((s) => s.isLoading));
    final messages = ref.watch(provider.select((s) => s.messages));
    final errorMessage = ref.watch(provider.select((s) => s.errorMessage));
    final highlightedRowId = ref.watch(provider.select((s) => s.highlightedRowId));
    final conversationRemoved = ref.watch(provider.select((s) => s.conversationRemoved));
    final mediaExpiredIds = ref.watch(provider.select((s) => s.mediaExpiredIds));
    final hasMoreOlder = ref.watch(provider.select((s) => s.hasMoreOlder));
    final isLoadingMore = ref.watch(provider.select((s) => s.isLoadingMore));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;
    final connectionState = ref.watch(connectionStateProvider);
    final roomTitle = ref.watch(conversationListProvider.select(_resolveConversationTitle));
    final myRole = ref.watch(conversationListProvider.select((v) => _findConversation(v)?.myRole));
    final e2eeState = ref.watch(e2eeControllerProvider(widget.conversationId));
    final storageHealth = ref.watch(storagePressureControllerProvider);

    return LayoutBuilder(
      builder: (context, constraints) {
        final showFullGroupCallLabel = constraints.maxWidth >= 480;
        final isCompactApple = AppBreakpoints.isApplePlatform(Theme.of(context).platform) &&
            constraints.maxWidth < AppBreakpoints.mediumMinWidth;

        return Scaffold(
          appBar: ChatRoomAppBar(
            roomTitle: roomTitle,
            isGroup: widget.isGroup,
            embeddedMode: widget.embeddedMode,
            isCompactApple: isCompactApple,
            showFullGroupCallLabel: showFullGroupCallLabel,
            conversationRemoved: conversationRemoved,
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
          body: Column(
            children: <Widget>[
              if (widget.showLowStorageBanner && storageHealth.isLowStorage)
                LowStorageBanner(
                  health: storageHealth,
                  onQuickClearMediaCache: () => unawaited(
                    ref.read(storagePressureControllerProvider.notifier).quickClearMediaCache(),
                  ),
                  onRefresh: () => unawaited(
                    ref.read(storagePressureControllerProvider.notifier).refresh(),
                  ),
                ),
              if (e2eeState.activeKeyChanges.isNotEmpty)
                E2eeKeyChangeBanner(
                  notice: e2eeState.activeKeyChanges.first,
                  onVerifySafetyNumber: () => unawaited(
                    showSafetyNumberDialog(
                      context: context,
                      conversationId: widget.conversationId,
                      peerUserId: e2eeState.activeKeyChanges.first.peerUserId,
                    ),
                  ),
                  onAcceptNewKey: () => unawaited(
                    ref
                        .read(e2eeControllerProvider(widget.conversationId).notifier)
                        .acceptKeyChange(e2eeState.activeKeyChanges.first.peerUserId),
                  ),
                ),
              if (conversationRemoved)
                MaterialBanner(
                  content: const Text('Bạn không còn là thành viên của cuộc trò chuyện này.'),
                  actions: <Widget>[
                    TextButton(
                      onPressed: widget.onBackPressed ?? () => context.pop(),
                      child: const Text('Quay lại'),
                    ),
                  ],
                ),
              if (errorMessage != null)
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppSpacing.lg,
                    vertical: AppSpacing.sm,
                  ),
                  child: Text(
                    errorMessage,
                    style: TextStyle(color: Theme.of(context).colorScheme.error),
                  ),
                ),
              Expanded(
                child: isLoading
                    ? const Center(child: AdaptiveLoadingIndicator())
                    : MessageBubbleList(
                        messages: messages,
                        currentUserId: currentUserId,
                        currentUserRole: myRole,
                        highlightedRowId: highlightedRowId,
                        mediaExpiredIds: mediaExpiredIds,
                        hasMoreOlder: hasMoreOlder,
                        isLoadingMore: isLoadingMore,
                        desyncMessageIds: e2eeState.desyncMessageIds,
                        resyncingMessageIds: e2eeState.resyncingMessageIds,
                        onRetryDesync: (msgId) => unawaited(
                          ref
                              .read(e2eeControllerProvider(widget.conversationId).notifier)
                              .requestResync(msgId),
                        ),
                        onLoadOlder: () =>
                            unawaited(ref.read(provider.notifier).loadOlderMessages()),
                        onRetryOutbox: (clientMsgId) =>
                            unawaited(ref.read(provider.notifier).retryOutboxMessage(clientMsgId)),
                        onEditMessage: (msg) => unawaited(_openEditDialog(msg)),
                        onRevokeMessage: (serverMsgId) =>
                            unawaited(ref.read(provider.notifier).revokeMessage(serverMsgId)),
                        onOpenMedia: (msg) => unawaited(_openMediaViewer(msg)),
                        onReportMessage: (msg) => unawaited(
                          _openReportDialog(
                            messageId: msg.serverMsgId,
                            targetUserId: msg.senderId,
                          ),
                        ),
                      ),
              ),
              MessageComposerBar(
                controller: _messageController,
                enabled: !conversationRemoved,
                onAttachMedia: () => unawaited(_pickAndSendMedia()),
                onSendText: () => unawaited(_sendText()),
              ),
            ],
          ),
        );
      },
    );
  }
}
