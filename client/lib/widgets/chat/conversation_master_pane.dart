import 'dart:async';

import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/conversation_master_tiles.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Master conversation list pane (`320dp` on desktop) with quick search (`Ctrl/Cmd+K`),
/// hover highlight, right-click context menu, keyboard arrows, and 5 UI states.
class ConversationMasterPane extends StatefulWidget {
  const ConversationMasterPane({
    required this.conversationsAsync,
    required this.connectionState,
    required this.onSelectConversation,
    required this.onCreateConversation,
    required this.onRefresh,
    this.selectedConversationId,
    this.searchFocusNode,
    this.searchController,
    this.onOpenFtsSearch,
    this.onOpenInviteRedeem,
    this.onStartCallFromMenu,
    this.onOpenRoomDetails,
    this.transportStatus,
    super.key,
  });

  final AsyncValue<List<ConversationSummaryDto>> conversationsAsync;
  final ConnectionStateDto connectionState;
  final ValueChanged<ConversationSummaryDto> onSelectConversation;
  final VoidCallback onCreateConversation;
  final Future<void> Function() onRefresh;
  final String? selectedConversationId;
  final FocusNode? searchFocusNode;
  final TextEditingController? searchController;
  final ValueChanged<String>? onOpenFtsSearch;
  final VoidCallback? onOpenInviteRedeem;
  final ValueChanged<ConversationSummaryDto>? onStartCallFromMenu;
  final ValueChanged<ConversationSummaryDto>? onOpenRoomDetails;
  final TransportRegionStatus? transportStatus;

  @override
  State<ConversationMasterPane> createState() => _ConversationMasterPaneState();
}

class _ConversationMasterPaneState extends State<ConversationMasterPane> {
  TextEditingController? _ownedController;
  String _filterQuery = '';
  int _focusedIndex = -1;

  TextEditingController get _controller =>
      widget.searchController ?? (_ownedController ??= TextEditingController());

  @override
  void initState() {
    super.initState();
    _filterQuery = _controller.text.trim().toLowerCase();
  }

  @override
  void dispose() {
    _ownedController?.dispose();
    super.dispose();
  }

  List<ConversationSummaryDto> _filter(List<ConversationSummaryDto> all) {
    if (_filterQuery.isEmpty) return all;
    return all.where((item) {
      final safeTitle = safeConversationTitle(
        title: item.title,
        isGroup: item.isGroup,
      ).toLowerCase();
      final previewMatch = item.lastMessagePreview?.toLowerCase().contains(_filterQuery) ?? false;
      return safeTitle.contains(_filterQuery) || previewMatch;
    }).toList();
  }

  KeyEventResult _handleArrowNavigation(
    List<ConversationSummaryDto> items,
    KeyEvent event,
  ) {
    if (event is! KeyDownEvent || items.isEmpty) return KeyEventResult.ignored;
    if (event.logicalKey == LogicalKeyboardKey.arrowDown) {
      setState(() => _focusedIndex = (_focusedIndex + 1).clamp(0, items.length - 1));
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.arrowUp) {
      setState(() => _focusedIndex = (_focusedIndex - 1).clamp(0, items.length - 1));
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.enter &&
        _focusedIndex >= 0 &&
        _focusedIndex < items.length) {
      widget.onSelectConversation(items[_focusedIndex]);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Future<void> _showConversationMenu(
    BuildContext context,
    ConversationSummaryDto conv,
    Offset? globalPosition,
  ) async {
    final safeTitle = safeConversationTitle(title: conv.title, isGroup: conv.isGroup);
    final selected = await showAdaptiveActionMenu(
      context: context,
      globalPosition: globalPosition,
      sheetTitle: safeTitle,
      actions: <AdaptiveActionItem>[
        const AdaptiveActionItem(
          id: 'open',
          label: 'Mở hội thoại',
          icon: Icons.chat_bubble_outline,
        ),
        AdaptiveActionItem(
          id: 'call',
          label: conv.isGroup ? 'Họp nhóm SFU' : 'Gọi video 1-1',
          icon: conv.isGroup ? Icons.video_call : Icons.videocam_outlined,
        ),
        const AdaptiveActionItem(
          id: 'details',
          label: 'Xem thông tin phòng',
          icon: Icons.info_outline,
        ),
      ],
    );
    if (selected == null) return;
    switch (selected) {
      case 'open':
        widget.onSelectConversation(conv);
      case 'call':
        widget.onStartCallFromMenu?.call(conv);
      case 'details':
        widget.onOpenRoomDetails?.call(conv);
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    final isDesktop = AppBreakpoints.isDesktopContext(context);

    return ColoredBox(
      color: colors.surface,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Padding(
            padding: const EdgeInsets.fromLTRB(
              AppSpacing.lg,
              AppSpacing.md,
              AppSpacing.sm,
              AppSpacing.sm,
            ),
            child: Row(
              children: <Widget>[
                Expanded(child: Text('Hội thoại', style: textTheme.titleMedium)),
                if (isDesktop)
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                    decoration: BoxDecoration(
                      color: colors.surfaceContainerHigh,
                      borderRadius: BorderRadius.circular(AppRadii.xs),
                    ),
                    child: Text('Ctrl+K', style: textTheme.labelSmall),
                  ),
                IconButton(
                  tooltip: 'Tạo hội thoại mới',
                  onPressed: widget.onCreateConversation,
                  icon: const Icon(Icons.add_comment_outlined),
                ),
              ],
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(AppSpacing.md, 0, AppSpacing.md, AppSpacing.sm),
            child: TextField(
              controller: _controller,
              focusNode: widget.searchFocusNode,
              decoration: InputDecoration(
                hintText: 'Tìm nhanh (Ctrl+K)...',
                prefixIcon: const Icon(Icons.search, size: 20),
                suffixIcon: _filterQuery.isNotEmpty
                    ? IconButton(
                        tooltip: 'Xóa tìm kiếm',
                        onPressed: () {
                          _controller.clear();
                          setState(() => _filterQuery = '');
                        },
                        icon: const Icon(Icons.close, size: 18),
                      )
                    : null,
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(AppRadii.pill),
                  borderSide: BorderSide.none,
                ),
                enabledBorder: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(AppRadii.pill),
                  borderSide: BorderSide.none,
                ),
                focusedBorder: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(AppRadii.pill),
                  borderSide: BorderSide(color: colors.primary, width: 1.4),
                ),
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: AppSpacing.md,
                  vertical: AppSpacing.sm,
                ),
                isDense: true,
              ),
              onChanged: (value) => setState(() => _filterQuery = value.trim().toLowerCase()),
              onSubmitted: (value) => widget.onOpenFtsSearch?.call(value.trim()),
            ),
          ),
          if (widget.connectionState == ConnectionStateDto.offline ||
              widget.connectionState == ConnectionStateDto.draining)
            MasterDegradedBanner(status: widget.connectionState),
          Expanded(
            child: switch (widget.conversationsAsync) {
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
                          onPressed: () => unawaited(widget.onRefresh()),
                          child: const Text('Thử lại'),
                        ),
                      ],
                    ),
                  ),
                ),
              AsyncData(:final value) => _buildPopulatedOrEmpty(context, value),
            },
          ),
          MasterConnectionFooter(
            status: widget.connectionState,
            transportStatus: widget.transportStatus,
          ),
        ],
      ),
    );
  }

  Widget _buildPopulatedOrEmpty(
    BuildContext context,
    List<ConversationSummaryDto> allConversations,
  ) {
    if (allConversations.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.lg),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              const Text('Chưa có cuộc trò chuyện nào.'),
              const SizedBox(height: AppSpacing.md),
              FilledButton.icon(
                onPressed: widget.onCreateConversation,
                icon: const Icon(Icons.add_comment),
                label: const Text('Tạo hội thoại'),
              ),
              const SizedBox(height: AppSpacing.sm),
              TextButton.icon(
                onPressed: () => unawaited(widget.onRefresh()),
                icon: const Icon(Icons.refresh),
                label: const Text('Làm mới'),
              ),
              if (widget.onOpenInviteRedeem != null) ...<Widget>[
                const SizedBox(height: AppSpacing.sm),
                OutlinedButton.icon(
                  onPressed: widget.onOpenInviteRedeem,
                  icon: const Icon(Icons.qr_code),
                  label: const Text('Nhập mã mời'),
                ),
              ],
            ],
          ),
        ),
      );
    }

    final filtered = _filter(allConversations);
    if (filtered.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.lg),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              const Text('Không khớp phòng cục bộ.'),
              if (widget.onOpenFtsSearch != null) ...<Widget>[
                const SizedBox(height: AppSpacing.sm),
                TextButton.icon(
                  onPressed: () => widget.onOpenFtsSearch!(_controller.text.trim()),
                  icon: const Icon(Icons.manage_search),
                  label: const Text('Tìm sâu trong tin nhắn FTS5'),
                ),
              ],
            ],
          ),
        ),
      );
    }

    return Focus(
      onKeyEvent: (_, event) => _handleArrowNavigation(filtered, event),
      child: AdaptiveScrollbar(
        builder: (context, scrollController) => RefreshIndicator(
          onRefresh: widget.onRefresh,
          child: ListView.builder(
            controller: scrollController,
            physics: AppBreakpoints.scrollPhysicsFor(context),
            padding: const EdgeInsets.symmetric(vertical: AppSpacing.xs),
            itemCount: filtered.length,
            itemBuilder: (context, index) {
              final conv = filtered[index];
              final isSelected = conv.id == widget.selectedConversationId || index == _focusedIndex;
              return ConversationMasterTile(
                conversation: conv,
                isSelected: isSelected,
                onTap: () => widget.onSelectConversation(conv),
                onSecondaryTapUp: (details) =>
                    unawaited(_showConversationMenu(context, conv, details.globalPosition)),
                onLongPress: () => unawaited(_showConversationMenu(context, conv, null)),
              );
            },
          ),
        ),
      ),
    );
  }
}
