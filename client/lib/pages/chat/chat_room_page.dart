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
import 'package:chat_client/widgets/chat/chat_room_drop_paste_host.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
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
      _syncActiveConversation();
    }
  }

  void _syncActiveConversation() => WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) {
          ref.read(activeConversationIdProvider.notifier).setActive(widget.conversationId);
        }
      });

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
            final id = await ref.read(safetyControllerProvider.notifier).submitReport(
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

    return ChatRoomDropPasteHost(
      conversationId: widget.conversationId,
      enabled: !room.conversationRemoved,
      e2eeEnabled: e2eeState.enabled,
      onSendText: roomNotifier.sendTextMessage,
      onSendMedia: roomNotifier.sendMediaFile,
      content: Column(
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
                    onOpenMedia: (msg) => unawaited(
                      openConversationMediaItem(
                        context: context,
                        ref: ref,
                        roomArgs: _args,
                        message: msg,
                      ),
                    ),
                    onCancelMediaTransfer: (id) => unawaited(roomNotifier.cancelMediaTransfer(id)),
                    onRequestThumbnail: (id) => unawaited(roomNotifier.loadMediaThumbnail(id)),
                    onReportMessage: (msg) => unawaited(
                      _openReportDialog(messageId: msg.serverMsgId, targetUserId: msg.senderId),
                    ),
                  ),
          ),
        ],
      ),
    );
  }
}
