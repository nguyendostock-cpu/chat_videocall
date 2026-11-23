import 'dart:async';

import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ConversationListPage extends ConsumerWidget {
  const ConversationListPage({super.key});

  Future<void> _showCreateConversationDialog(
    BuildContext context,
    WidgetRef ref,
  ) async {
    final result = await showDialog<({bool isGroup, String? title, List<String> memberIds})>(
      context: context,
      builder: (_) => const _CreateConversationDialog(),
    );
    if (result == null || !context.mounted) return;
    final created = await ref.read(conversationListProvider.notifier).createConversation(
          isGroup: result.isGroup,
          memberUserIds: result.memberIds,
          title: result.title,
        );
    if (created != null && context.mounted) {
      unawaited(context.push(AppRoutes.chatRoomPath(created.id, isGroup: created.isGroup)));
    }
  }

  String _connectionLabel(ConnectionStateDto status) {
    return switch (status) {
      ConnectionStateDto.connecting => 'Đang kết nối',
      ConnectionStateDto.connected => 'Trực tuyến',
      ConnectionStateDto.offline => 'Ngoại tuyến',
      ConnectionStateDto.draining => 'Đang bảo trì',
    };
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final conversationsAsync = ref.watch(conversationListProvider);
    final connectionState = ref.watch(connectionStateProvider);

    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(L10nKeys.resolve(L10nKeys.appTitle)),
            Text(
              _connectionLabel(connectionState),
              style: Theme.of(context).textTheme.labelSmall,
            ),
          ],
        ),
        actions: <Widget>[
          IconButton(
            tooltip: 'Tìm kiếm tin nhắn',
            onPressed: () => context.push(AppRoutes.search),
            icon: const Icon(Icons.search),
          ),
          IconButton(
            tooltip: 'Danh bạ & Chặn',
            onPressed: () => context.push(AppRoutes.contacts),
            icon: const Icon(Icons.contacts),
          ),
          IconButton(
            tooltip: 'Cài đặt',
            onPressed: () => context.push(AppRoutes.settings),
            icon: const Icon(Icons.settings),
          ),
        ],
      ),
      body: switch (conversationsAsync) {
        AsyncLoading() => const Center(child: CircularProgressIndicator()),
        AsyncError(:final error) => Center(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(resolveCoreErrorMessage(error)),
                const SizedBox(height: 12),
                FilledButton(
                  onPressed: () => ref.read(conversationListProvider.notifier).refresh(),
                  child: const Text('Thử lại'),
                ),
              ],
            ),
          ),
        AsyncData(:final value) => value.isEmpty
            ? const Center(child: Text('Chưa có cuộc trò chuyện nào.'))
            : RefreshIndicator(
                onRefresh: () => ref.read(conversationListProvider.notifier).refresh(),
                child: ListView.separated(
                  itemCount: value.length,
                  separatorBuilder: (_, __) => const Divider(height: 1),
                  itemBuilder: (context, index) {
                    final conv = value[index];
                    return ListTile(
                      leading: CircleAvatar(
                        child: Icon(conv.isGroup ? Icons.group : Icons.person),
                      ),
                      title: Text(conv.title),
                      subtitle: Text(
                        conv.lastMessagePreview ?? (conv.isGroup ? 'Nhóm chat' : 'Trò chuyện 1-1'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      trailing: conv.unreadCount > 0
                          ? CircleAvatar(
                              radius: 12,
                              child: Text(
                                '${conv.unreadCount}',
                                style: const TextStyle(fontSize: 11),
                              ),
                            )
                          : null,
                      onTap: () => context.push(
                        AppRoutes.chatRoomPath(conv.id, isGroup: conv.isGroup),
                      ),
                    );
                  },
                ),
              ),
      },
      floatingActionButton: FloatingActionButton(
        onPressed: () => _showCreateConversationDialog(context, ref),
        child: const Icon(Icons.add_comment),
      ),
    );
  }
}

class _CreateConversationDialog extends StatefulWidget {
  const _CreateConversationDialog();

  @override
  State<_CreateConversationDialog> createState() => _CreateConversationDialogState();
}

class _CreateConversationDialogState extends State<_CreateConversationDialog> {
  final _membersController = TextEditingController();
  final _titleController = TextEditingController();
  var _isGroup = false;

  @override
  void dispose() {
    _membersController.dispose();
    _titleController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Tạo cuộc trò chuyện'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          SwitchListTile(
            title: const Text('Nhóm chat'),
            value: _isGroup,
            onChanged: (value) {
              setState(() {
                _isGroup = value;
              });
            },
          ),
          if (_isGroup)
            TextField(
              controller: _titleController,
              decoration: const InputDecoration(labelText: 'Tên nhóm'),
            ),
          const SizedBox(height: 8),
          TextField(
            controller: _membersController,
            decoration: const InputDecoration(
              labelText: 'User ID thành viên (cách nhau bằng dấu phẩy)',
            ),
          ),
        ],
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final ids = _membersController.text
                .split(',')
                .map((e) => e.trim())
                .where((e) => e.isNotEmpty)
                .toList();
            if (ids.isEmpty) return;
            final title = _titleController.text.trim();
            Navigator.of(context).pop(
              (
                isGroup: _isGroup,
                title: _isGroup && title.isNotEmpty ? title : null,
                memberIds: ids,
              ),
            );
          },
          child: const Text('Tạo'),
        ),
      ],
    );
  }
}
