import 'dart:async';

import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/pages/chat/fts_search_page.dart';
import 'package:chat_client/pages/contacts/contacts_page.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:chat_client/widgets/chat/conversation_master_tiles.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

/// Mobile root shell (`< 720px`) with 4-tab [NavigationBar] and Telegram-style conversation list.
class ConversationListPage extends ConsumerStatefulWidget {
  const ConversationListPage({
    this.embeddedMode = false,
    this.selectedConversationId,
    this.onSelectConversation,
    super.key,
  });

  final bool embeddedMode;
  final String? selectedConversationId;
  final ValueChanged<ConversationSummaryDto>? onSelectConversation;

  @override
  ConsumerState<ConversationListPage> createState() => _ConversationListPageState();
}

class _ConversationListPageState extends ConsumerState<ConversationListPage> {
  final _filterController = TextEditingController();
  int _navIndex = 0;
  String _filterQuery = '';

  @override
  void dispose() {
    _filterController.dispose();
    super.dispose();
  }

  void _openConversation(ConversationSummaryDto conv) {
    if (widget.onSelectConversation != null) {
      widget.onSelectConversation!(conv);
      return;
    }
    if (GoRouter.maybeOf(context) != null) {
      unawaited(context.push(AppRoutes.chatRoomPath(conv.id, isGroup: conv.isGroup)));
    }
  }

  Future<void> _showCreateConversationDialog() async {
    final result = await showDialog<({bool isGroup, String? title, List<String> memberIds})>(
      context: context,
      builder: (_) => const CreateConversationDialog(),
    );
    if (result == null || !mounted) return;
    final created = await ref.read(conversationListProvider.notifier).createConversation(
          isGroup: result.isGroup,
          memberUserIds: result.memberIds,
          title: result.title,
        );
    if (created != null && mounted) _openConversation(created);
  }

  Future<void> _showConversationMenu(ConversationSummaryDto conv, Offset? globalPosition) async {
    final selected = await showAdaptiveActionMenu(
      context: context,
      globalPosition: globalPosition,
      sheetTitle: safeConversationTitle(title: conv.title, isGroup: conv.isGroup),
      actions: const <AdaptiveActionItem>[
        AdaptiveActionItem(id: 'open', label: 'Mở hội thoại', icon: Icons.chat_bubble_outline),
        AdaptiveActionItem(id: 'details', label: 'Xem thông tin phòng', icon: Icons.info_outline),
      ],
    );
    if (selected == null || !mounted) return;
    if (selected == 'open') {
      _openConversation(conv);
    } else if (selected == 'details' && GoRouter.maybeOf(context) != null) {
      unawaited(context.push(AppRoutes.groupDetailsPath(conv.id)));
    }
  }

  List<ConversationSummaryDto> _filterConversations(List<ConversationSummaryDto> all) {
    if (_filterQuery.isEmpty) return all;
    return all.where((item) {
      final safeTitle = safeConversationTitle(title: item.title, isGroup: item.isGroup);
      final previewMatch = item.lastMessagePreview?.toLowerCase().contains(_filterQuery) ?? false;
      return safeTitle.toLowerCase().contains(_filterQuery) || previewMatch;
    }).toList();
  }

  @override
  Widget build(BuildContext context) {
    final conversationsAsync = ref.watch(conversationListProvider);
    final connectionState = ref.watch(connectionStateProvider);
    final totalUnread = conversationsAsync.asData?.value.fold<int>(
          0,
          (sum, item) => sum + (item.unreadCount > 0 ? item.unreadCount : 0),
        ) ??
        0;

    if (widget.embeddedMode) {
      return Scaffold(body: _buildChatTabBody(context, conversationsAsync, connectionState));
    }

    final body = switch (_navIndex) {
      1 => ContactsPage(embeddedMode: true, onOpenConversation: _openConversation),
      2 => const FtsSearchPage(embeddedMode: true),
      3 => const SettingsPage(embeddedMode: true),
      _ => _buildChatTabBody(context, conversationsAsync, connectionState),
    };
    final badgeText = Text(
      totalUnread > 99 ? '99+' : '$totalUnread',
      style: const TextStyle(fontFeatures: <FontFeature>[FontFeature.tabularFigures()]),
    );

    return Scaffold(
      appBar: _navIndex == 0 ? _buildChatAppBar(context, connectionState) : null,
      body: body,
      floatingActionButton: _navIndex == 0
          ? FloatingActionButton(
              tooltip: 'Tạo hội thoại mới',
              onPressed: () => unawaited(_showCreateConversationDialog()),
              child: const Icon(Icons.add_comment),
            )
          : null,
      bottomNavigationBar: NavigationBar(
        selectedIndex: _navIndex,
        onDestinationSelected: (idx) => setState(() => _navIndex = idx),
        destinations: <NavigationDestination>[
          NavigationDestination(
            icon: Badge(
              isLabelVisible: totalUnread > 0,
              label: badgeText,
              child: const Icon(Icons.chat_bubble_outline),
            ),
            selectedIcon: Badge(
              isLabelVisible: totalUnread > 0,
              label: badgeText,
              child: const Icon(Icons.chat_bubble),
            ),
            label: 'Chat',
          ),
          const NavigationDestination(
            icon: Icon(Icons.contacts_outlined),
            selectedIcon: Icon(Icons.contacts),
            label: 'Danh bạ',
          ),
          const NavigationDestination(icon: Icon(Icons.search), label: 'Tìm kiếm'),
          const NavigationDestination(
            icon: Icon(Icons.settings_outlined),
            selectedIcon: Icon(Icons.settings),
            label: 'Cài đặt',
          ),
        ],
      ),
    );
  }

  PreferredSizeWidget _buildChatAppBar(BuildContext context, ConnectionStateDto status) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final (label, icon, bg, fg) = switch (status) {
      ConnectionStateDto.connected => (
          'Trực tuyến',
          Icons.circle,
          semantic.successContainer,
          semantic.onSuccessContainer,
        ),
      ConnectionStateDto.connecting => (
          'Đang kết nối',
          Icons.sync,
          colors.secondaryContainer,
          colors.onSecondaryContainer,
        ),
      ConnectionStateDto.offline => (
          'Ngoại tuyến',
          Icons.wifi_off,
          colors.errorContainer,
          colors.onErrorContainer,
        ),
      ConnectionStateDto.draining => (
          'Bảo trì',
          Icons.warning_amber,
          semantic.warningContainer,
          semantic.onWarningContainer,
        ),
    };

    return AppBar(
      title: Row(
        children: <Widget>[
          Flexible(
            child: Text(
              L10nKeys.resolve(L10nKeys.appTitle),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: AppSpacing.sm),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: 3),
            decoration:
                BoxDecoration(color: bg, borderRadius: BorderRadius.circular(AppRadii.pill)),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(icon, size: 10, color: fg),
                const SizedBox(width: 4),
                Text(label, style: Theme.of(context).textTheme.labelSmall?.copyWith(color: fg)),
              ],
            ),
          ),
        ],
      ),
      actions: <Widget>[
        IconButton(
          tooltip: 'Tạo hội thoại mới',
          onPressed: () => unawaited(_showCreateConversationDialog()),
          icon: const Icon(Icons.add_comment_outlined),
        ),
      ],
    );
  }

  Widget _buildChatTabBody(
    BuildContext context,
    AsyncValue<List<ConversationSummaryDto>> conversationsAsync,
    ConnectionStateDto connectionState,
  ) {
    final colors = Theme.of(context).colorScheme;
    final pillBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(AppRadii.pill),
      borderSide: BorderSide.none,
    );

    return Column(
      children: <Widget>[
        Padding(
          padding:
              const EdgeInsets.fromLTRB(AppSpacing.md, AppSpacing.xs, AppSpacing.md, AppSpacing.sm),
          child: TextField(
            controller: _filterController,
            decoration: InputDecoration(
              hintText: 'Tìm cuộc trò chuyện...',
              prefixIcon: const Icon(Icons.search, size: 20),
              suffixIcon: _filterQuery.isNotEmpty
                  ? IconButton(
                      tooltip: 'Xóa lọc',
                      onPressed: () {
                        _filterController.clear();
                        setState(() => _filterQuery = '');
                      },
                      icon: const Icon(Icons.close, size: 18),
                    )
                  : null,
              border: pillBorder,
              enabledBorder: pillBorder,
              focusedBorder: pillBorder.copyWith(
                borderSide: BorderSide(color: colors.primary, width: 1.4),
              ),
              contentPadding: const EdgeInsets.symmetric(
                horizontal: AppSpacing.md,
                vertical: AppSpacing.sm,
              ),
              isDense: true,
            ),
            onChanged: (value) => setState(() => _filterQuery = value.trim().toLowerCase()),
          ),
        ),
        if (connectionState == ConnectionStateDto.offline ||
            connectionState == ConnectionStateDto.draining)
          MasterDegradedBanner(status: connectionState),
        Expanded(
          child: switch (conversationsAsync) {
            AsyncLoading() => const ConversationSkeletonList(),
            AsyncError(:final error) => Center(
                child: Padding(
                  padding: const EdgeInsets.all(AppSpacing.lg),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(resolveCoreErrorMessage(error), textAlign: TextAlign.center),
                      const SizedBox(height: AppSpacing.md),
                      FilledButton(
                        onPressed: () => ref.read(conversationListProvider.notifier).refresh(),
                        child: const Text('Thử lại'),
                      ),
                    ],
                  ),
                ),
              ),
            AsyncData(:final value) => _buildConversationList(context, value),
          },
        ),
      ],
    );
  }

  Widget _buildConversationList(BuildContext context, List<ConversationSummaryDto> all) {
    if (all.isEmpty) {
      return RefreshIndicator(
        onRefresh: () => ref.read(conversationListProvider.notifier).refresh(),
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          children: <Widget>[
            SizedBox(
              height: 320,
              child: Center(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    const Text('Chưa có cuộc trò chuyện nào.'),
                    const SizedBox(height: AppSpacing.md),
                    FilledButton.icon(
                      onPressed: () => unawaited(_showCreateConversationDialog()),
                      icon: const Icon(Icons.add_comment),
                      label: const Text('Tạo hội thoại'),
                    ),
                    const SizedBox(height: AppSpacing.sm),
                    TextButton.icon(
                      onPressed: () => ref.read(conversationListProvider.notifier).refresh(),
                      icon: const Icon(Icons.refresh),
                      label: const Text('Làm mới'),
                    ),
                  ],
                ),
              ),
            ),
          ],
        ),
      );
    }

    final filtered = _filterConversations(all);
    if (filtered.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.lg),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              const Text('Không tìm thấy cuộc trò chuyện phù hợp.'),
              const SizedBox(height: AppSpacing.sm),
              TextButton.icon(
                onPressed: () => setState(() => _navIndex = 2),
                icon: const Icon(Icons.manage_search),
                label: const Text('Tìm trong nội dung tin nhắn'),
              ),
            ],
          ),
        ),
      );
    }

    return AdaptiveScrollbar(
      builder: (context, scrollController) => RefreshIndicator(
        onRefresh: () => ref.read(conversationListProvider.notifier).refresh(),
        child: ListView.builder(
          controller: scrollController,
          physics: AppBreakpoints.scrollPhysicsFor(context),
          padding: const EdgeInsets.symmetric(vertical: AppSpacing.xs),
          itemCount: filtered.length,
          itemBuilder: (context, index) {
            final conv = filtered[index];
            return ConversationMasterTile(
              conversation: conv,
              isSelected: conv.id == widget.selectedConversationId,
              onTap: () => _openConversation(conv),
              onSecondaryTapUp: (d) => unawaited(_showConversationMenu(conv, d.globalPosition)),
              onLongPress: () => unawaited(_showConversationMenu(conv, null)),
            );
          },
        ),
      ),
    );
  }
}
