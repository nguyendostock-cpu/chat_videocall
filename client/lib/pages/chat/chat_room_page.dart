import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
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
    super.key,
  });

  final String conversationId;
  final int? anchorRowId;
  final bool isGroup;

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
    final callId = await ref.read(callControllerProvider.notifier).startOutgoingCall(
          conversationId: widget.conversationId,
          peerUserId: widget.conversationId,
          peerDisplayName: peerDisplayName,
          mediaKind: kind,
        );
    if (!mounted || callId == null) return;
    await context.push(AppRoutes.callPath(callId));
  }

  String _resolveConversationTitle(AsyncValue<List<ConversationSummaryDto>> conversationsAsync) {
    final conversations = conversationsAsync.asData?.value;
    if (conversations != null) {
      for (final item in conversations) {
        if (item.id == widget.conversationId) {
          final trimmed = item.title.trim();
          if (trimmed.isNotEmpty) {
            return trimmed;
          }
        }
      }
    }
    return 'Phòng ${widget.conversationId}';
  }

  Future<void> _openReportDialog() async {
    await showDialog<void>(
      context: context,
      builder: (_) => ReportAbuseDialog(
        onSubmitReport: (reason, details) async {
          final reportId = await ref.read(safetyControllerProvider.notifier).submitReport(
                reason: reason,
                conversationId: widget.conversationId,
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
    final roomTitle = ref.watch(conversationListProvider.select(_resolveConversationTitle));

    return Scaffold(
      appBar: AppBar(
        title: Text(roomTitle),
        actions: <Widget>[
          if (!widget.isGroup) ...<Widget>[
            IconButton(
              tooltip: 'Gọi thoại 1-1',
              onPressed: () => unawaited(_startCall(CallMediaKind.audio, roomTitle)),
              icon: const Icon(Icons.call),
            ),
            IconButton(
              tooltip: 'Gọi video 1-1',
              onPressed: () => unawaited(_startCall(CallMediaKind.video, roomTitle)),
              icon: const Icon(Icons.videocam),
            ),
          ],
          IconButton(
            tooltip: 'Tìm trong phòng',
            onPressed: () {
              unawaited(
                context.push(AppRoutes.searchPath(conversationId: widget.conversationId)),
              );
            },
            icon: const Icon(Icons.search),
          ),
          IconButton(
            tooltip: 'Báo cáo vi phạm',
            onPressed: () => unawaited(_openReportDialog()),
            icon: const Icon(Icons.flag_outlined),
          ),
          IconButton(
            tooltip: 'Chi tiết nhóm',
            onPressed: () {
              unawaited(context.push(AppRoutes.groupDetailsPath(widget.conversationId)));
            },
            icon: const Icon(Icons.info_outline),
          ),
        ],
      ),
      body: Column(
        children: <Widget>[
          if (conversationRemoved)
            MaterialBanner(
              content: const Text('Bạn không còn là thành viên của cuộc trò chuyện này.'),
              actions: <Widget>[
                TextButton(
                  onPressed: () => context.pop(),
                  child: const Text('Quay lại'),
                ),
              ],
            ),
          if (errorMessage != null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              child: Text(
                errorMessage,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          Expanded(
            child: isLoading
                ? const Center(child: CircularProgressIndicator())
                : MessageBubbleList(
                    messages: messages,
                    currentUserId: currentUserId,
                    highlightedRowId: highlightedRowId,
                    mediaExpiredIds: mediaExpiredIds,
                    hasMoreOlder: hasMoreOlder,
                    isLoadingMore: isLoadingMore,
                    onLoadOlder: () {
                      unawaited(ref.read(provider.notifier).loadOlderMessages());
                    },
                    onRetryOutbox: (clientMsgId) {
                      unawaited(ref.read(provider.notifier).retryOutboxMessage(clientMsgId));
                    },
                    onEditMessage: (msg) {
                      unawaited(_openEditDialog(msg));
                    },
                    onRevokeMessage: (serverMsgId) {
                      unawaited(ref.read(provider.notifier).revokeMessage(serverMsgId));
                    },
                    onOpenMedia: (msg) {
                      unawaited(_openMediaViewer(msg));
                    },
                  ),
          ),
          MessageComposerBar(
            controller: _messageController,
            enabled: !conversationRemoved,
            onAttachMedia: () {
              unawaited(_pickAndSendMedia());
            },
            onSendText: () {
              unawaited(_sendText());
            },
          ),
        ],
      ),
    );
  }
}
