import 'dart:async';

import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Canonical actions available on a chat message bubble.
enum MessageMenuAction {
  edit,
  revoke,
  copy,
  report,
}

const int _editWindowMs = 24 * 60 * 60 * 1000;

/// Builds the permission-filtered list of [AdaptiveActionItem]s for [message].
List<AdaptiveActionItem> buildMessageActionItems({
  required MessageDto message,
  required bool isMine,
  MemberRoleDto? myRole,
  DateTime? now,
}) {
  if (message.revokedAtMs != null) {
    return const <AdaptiveActionItem>[];
  }
  final currentMs = (now ?? DateTime.now()).millisecondsSinceEpoch;
  final within24h = (currentMs - message.createdAtMs) <= _editWindowMs;
  final hasServerId = message.serverMsgId != null;
  final canEdit = isMine && message.msgType == MessageTypeDto.text && hasServerId && within24h;
  final canRevoke =
      hasServerId && (isMine || myRole == MemberRoleDto.owner || myRole == MemberRoleDto.admin);
  final canCopy = message.bodyText != null && message.bodyText!.isNotEmpty;
  final canReport = !isMine;

  return <AdaptiveActionItem>[
    if (canEdit)
      AdaptiveActionItem(
        id: MessageMenuAction.edit.name,
        label: 'Chỉnh sửa',
        icon: Icons.edit_outlined,
      ),
    if (canRevoke)
      AdaptiveActionItem(
        id: MessageMenuAction.revoke.name,
        label: 'Thu hồi',
        icon: Icons.undo,
        isDestructive: true,
      ),
    if (canCopy)
      AdaptiveActionItem(
        id: MessageMenuAction.copy.name,
        label: 'Sao chép',
        icon: Icons.copy_outlined,
      ),
    if (canReport)
      AdaptiveActionItem(
        id: MessageMenuAction.report.name,
        label: 'Báo cáo',
        icon: Icons.flag_outlined,
        isDestructive: true,
        showDividerBefore: true,
      ),
  ];
}

/// Opens the desktop right-click context menu or mobile `>= 48dp` action sheet for [message].
Future<void> showMessageContextMenu({
  required BuildContext context,
  required MessageDto message,
  required bool isMine,
  required ValueChanged<MessageDto> onEditMessage,
  required ValueChanged<String> onRevokeMessage,
  MemberRoleDto? myRole,
  ValueChanged<MessageDto>? onReportMessage,
  ValueChanged<MessageDto>? onCopyMessage,
  Offset? globalPosition,
  DateTime? now,
}) async {
  final items = buildMessageActionItems(
    message: message,
    isMine: isMine,
    myRole: myRole,
    now: now,
  );
  if (items.isEmpty) return;

  final selectedId = await showAdaptiveActionMenu(
    context: context,
    actions: items,
    globalPosition: globalPosition,
    sheetTitle: 'Tùy chọn tin nhắn',
  );
  if (selectedId == null || !context.mounted) return;

  final action = MessageMenuAction.values.firstWhere(
    (value) => value.name == selectedId,
    orElse: () => MessageMenuAction.copy,
  );
  await dispatchMessageMenuAction(
    context: context,
    action: action,
    message: message,
    onEditMessage: onEditMessage,
    onRevokeMessage: onRevokeMessage,
    onReportMessage: onReportMessage,
    onCopyMessage: onCopyMessage,
  );
}

/// Executes a selected [MessageMenuAction] consistently across hover toolbar, menu, and sheet.
Future<void> dispatchMessageMenuAction({
  required BuildContext context,
  required MessageMenuAction action,
  required MessageDto message,
  required ValueChanged<MessageDto> onEditMessage,
  required ValueChanged<String> onRevokeMessage,
  ValueChanged<MessageDto>? onReportMessage,
  ValueChanged<MessageDto>? onCopyMessage,
}) async {
  switch (action) {
    case MessageMenuAction.edit:
      onEditMessage(message);
    case MessageMenuAction.revoke:
      final serverMsgId = message.serverMsgId;
      if (serverMsgId != null) {
        onRevokeMessage(serverMsgId);
      }
    case MessageMenuAction.copy:
      final text = message.bodyText;
      if (text != null && text.isNotEmpty) {
        unawaited(_copyTextToClipboard(text));
        if (onCopyMessage != null) {
          onCopyMessage(message);
        } else if (context.mounted) {
          ScaffoldMessenger.maybeOf(context)?.showSnackBar(
            const SnackBar(content: Text('Đã sao chép nội dung tin nhắn')),
          );
        }
      }
    case MessageMenuAction.report:
      onReportMessage?.call(message);
  }
}

Future<void> _copyTextToClipboard(String text) async {
  try {
    await Clipboard.setData(ClipboardData(text: text));
  } on Object {
    // Clipboard platform channel may be unavailable in headless tests or restricted shells.
  }
}
