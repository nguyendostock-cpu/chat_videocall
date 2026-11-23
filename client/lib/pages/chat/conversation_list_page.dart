import 'dart:async';

import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ConversationListPage extends ConsumerWidget {
  const ConversationListPage({
    this.embeddedMode = false,
    this.selectedConversationId,
    this.onSelectConversation,
    super.key,
  });

  final bool embeddedMode;
  final String? selectedConversationId;
  final ValueChanged<ConversationSummaryDto>? onSelectConversation;

  Future<void> _showCreateConversationDialog(
    BuildContext context,
    WidgetRef ref,
  ) async {
    final result = await showDialog<({bool isGroup, String? title, List<String> memberIds})>(
      context: context,
      builder: (_) => const CreateConversationDialog(),
    );
    if (result == null || !context.mounted) return;
    final created = await ref.read(conversationListProvider.notifier).createConversation(
          isGroup: result.isGroup,
          memberUserIds: result.memberIds,
          title: result.title,
        );
    if (created != null && context.mounted) {
      if (onSelectConversation != null) {
        onSelectConversation!(created);
      } else {
        unawaited(context.push(AppRoutes.chatRoomPath(created.id, isGroup: created.isGroup)));
      }
    }
  }

  Future<void> _showConversationMenu(
    BuildContext context,
    ConversationSummaryDto conv,
    Offset? globalPosition,
  ) async {
    final selected = await showAdaptiveActionMenu(
      context: context,
      globalPosition: globalPosition,
      sheetTitle: conv.title,
      actions: const <AdaptiveActionItem>[
        AdaptiveActionItem(
          id: 'open',
          label: 'Mở hội thoại',
          icon: Icons.chat_bubble_outline,
        ),
        AdaptiveActionItem(
          id: 'details',
          label: 'Xem thông tin phòng',
          icon: Icons.info_outline,
        ),
      ],
    );
    if (selected == null || !context.mounted) return;
    if (selected == 'open') {
      if (onSelectConversation != null) {
        onSelectConversation!(conv);
      } else {
        unawaited(context.push(AppRoutes.chatRoomPath(conv.id, isGroup: conv.isGroup)));
      }
    } else if (selected == 'details') {
      unawaited(context.push(AppRoutes.groupDetailsPath(conv.id)));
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
    final semantic = AppSemanticColors.of(context);
    final colors = Theme.of(context).colorScheme;

    return Scaffold(
      appBar: embeddedMode
          ? null
          : AppBar(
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
        AsyncLoading() => const Center(child: AdaptiveLoadingIndicator()),
        AsyncError(:final error) => Center(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(resolveCoreErrorMessage(error)),
                const SizedBox(height: AppSpacing.md),
                FilledButton(
                  onPressed: () => ref.read(conversationListProvider.notifier).refresh(),
                  child: const Text('Thử lại'),
                ),
              ],
            ),
          ),
        AsyncData(:final value) => value.isEmpty
            ? const Center(child: Text('Chưa có cuộc trò chuyện nào.'))
            : AdaptiveScrollbar(
                builder: (context, scrollController) => RefreshIndicator(
                  onRefresh: () => ref.read(conversationListProvider.notifier).refresh(),
                  child: ListView.separated(
                    controller: scrollController,
                    physics: AppBreakpoints.scrollPhysicsFor(context),
                    itemCount: value.length,
                    separatorBuilder: (_, __) => const Divider(height: 1),
                    itemBuilder: (context, index) {
                      final conv = value[index];
                      final isSelected = conv.id == selectedConversationId;
                      return GestureDetector(
                        onSecondaryTapUp: (details) => unawaited(
                          _showConversationMenu(context, conv, details.globalPosition),
                        ),
                        child: ListTile(
                          selected: isSelected,
                          selectedTileColor: colors.secondaryContainer,
                          hoverColor: semantic.hoverSurface,
                          leading: CircleAvatar(
                            child: Icon(conv.isGroup ? Icons.group : Icons.person),
                          ),
                          title: Text(
                            conv.title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          subtitle: Text(
                            conv.lastMessagePreview ??
                                (conv.isGroup ? 'Nhóm chat' : 'Trò chuyện 1-1'),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          trailing: conv.unreadCount > 0
                              ? CircleAvatar(
                                  radius: 12,
                                  child: Text(
                                    '${conv.unreadCount}',
                                    style: const TextStyle(
                                      fontSize: 11,
                                      fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                                    ),
                                  ),
                                )
                              : null,
                          onTap: () {
                            if (onSelectConversation != null) {
                              onSelectConversation!(conv);
                            } else {
                              unawaited(
                                context.push(
                                  AppRoutes.chatRoomPath(conv.id, isGroup: conv.isGroup),
                                ),
                              );
                            }
                          },
                          onLongPress: () => unawaited(_showConversationMenu(context, conv, null)),
                        ),
                      );
                    },
                  ),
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
