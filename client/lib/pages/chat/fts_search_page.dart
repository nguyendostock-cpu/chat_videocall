import 'dart:async';

import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/chat/fts_search_controller.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class FtsSearchPage extends ConsumerStatefulWidget {
  const FtsSearchPage({
    this.conversationId,
    this.initialQuery,
    this.embeddedMode = false,
    this.onSelectHit,
    this.onClose,
    super.key,
  });

  final String? conversationId;
  final String? initialQuery;
  final bool embeddedMode;
  final ValueChanged<FtsSearchHitDto>? onSelectHit;
  final VoidCallback? onClose;

  @override
  ConsumerState<FtsSearchPage> createState() => _FtsSearchPageState();
}

class _FtsSearchPageState extends ConsumerState<FtsSearchPage> {
  late final TextEditingController _searchController;

  @override
  void initState() {
    super.initState();
    _searchController = TextEditingController(text: widget.initialQuery ?? '');
    if (widget.initialQuery != null && widget.initialQuery!.trim().isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        unawaited(
          ref.read(ftsSearchProvider(widget.conversationId).notifier).search(
                widget.initialQuery!,
              ),
        );
      });
    }
  }

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  /// Parses `<b>...</b>` or `<mark>...</mark>` FTS5 snippets into highlighted [TextSpan]s.
  List<TextSpan> _buildHighlightedSpans(String snippet, Color highlightBg) {
    final pattern = RegExp(r'<(?:b|mark)>(.*?)</(?:b|mark)>', caseSensitive: false);
    final spans = <TextSpan>[];
    var cursor = 0;

    for (final match in pattern.allMatches(snippet)) {
      if (match.start > cursor) {
        spans.add(TextSpan(text: snippet.substring(cursor, match.start)));
      }
      final highlighted = match.group(1) ?? '';
      spans.add(
        TextSpan(
          text: highlighted,
          style: TextStyle(
            fontWeight: FontWeight.bold,
            backgroundColor: highlightBg,
          ),
        ),
      );
      cursor = match.end;
    }

    if (cursor < snippet.length) {
      spans.add(TextSpan(text: snippet.substring(cursor)));
    }
    if (spans.isEmpty) {
      spans.add(TextSpan(text: snippet));
    }
    return spans;
  }

  @override
  Widget build(BuildContext context) {
    final provider = ftsSearchProvider(widget.conversationId);
    final isLoading = ref.watch(provider.select((s) => s.isLoading));
    final hits = ref.watch(provider.select((s) => s.hits));
    final query = ref.watch(provider.select((s) => s.query));
    final errorMessage = ref.watch(provider.select((s) => s.errorMessage));
    final conversations = ref.exists(conversationListProvider)
        ? ref.watch(conversationListProvider).asData?.value ?? const <ConversationSummaryDto>[]
        : const <ConversationSummaryDto>[];
    final convById = <String, ConversationSummaryDto>{
      for (final conv in conversations) conv.id: conv,
    };
    final colors = Theme.of(context).colorScheme;
    final highlightColor = colors.tertiaryContainer;

    return Scaffold(
      appBar: AppBar(
        automaticallyImplyLeading: !widget.embeddedMode,
        title: Text(
          widget.conversationId != null ? 'Tìm trong cuộc trò chuyện' : 'Tìm kiếm tin nhắn',
        ),
        actions: <Widget>[
          if (widget.onClose != null)
            IconButton(
              tooltip: 'Đóng tìm kiếm (Esc)',
              onPressed: widget.onClose,
              icon: const Icon(Icons.close),
            ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
          child: Column(
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.all(AppSpacing.md),
                child: TextField(
                  controller: _searchController,
                  onChanged: (_) => setState(() {}),
                  decoration: InputDecoration(
                    hintText: 'Nhập từ khóa tiếng Việt có hoặc không dấu...',
                    prefixIcon: const Icon(Icons.search, size: 20),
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
                    suffixIcon: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        if (_searchController.text.isNotEmpty)
                          IconButton(
                            tooltip: 'Xóa từ khóa',
                            onPressed: () {
                              _searchController.clear();
                              setState(() {});
                              unawaited(ref.read(provider.notifier).search(''));
                            },
                            icon: const Icon(Icons.close, size: 20),
                          ),
                        IconButton(
                          tooltip: 'Tìm kiếm',
                          onPressed: () {
                            unawaited(ref.read(provider.notifier).search(_searchController.text));
                          },
                          icon: const Icon(Icons.arrow_forward),
                        ),
                      ],
                    ),
                    isDense: true,
                  ),
                  onSubmitted: (value) => ref.read(provider.notifier).search(value),
                ),
              ),
              if (isLoading) const LinearProgressIndicator(minHeight: 2),
              if (errorMessage != null)
                Padding(
                  padding: const EdgeInsets.all(AppSpacing.md),
                  child: Text(
                    errorMessage,
                    style: TextStyle(color: colors.error),
                  ),
                ),
              Expanded(
                child: hits.isEmpty
                    ? Center(
                        child: Padding(
                          padding: const EdgeInsets.all(AppSpacing.xxl),
                          child: Column(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              Icon(
                                query.isEmpty
                                    ? Icons.manage_search_rounded
                                    : Icons.search_off_rounded,
                                size: 48,
                                color: colors.onSurfaceVariant,
                              ),
                              const SizedBox(height: AppSpacing.md),
                              Text(
                                query.isEmpty
                                    ? 'Nhập từ khóa để bắt đầu tìm kiếm.'
                                    : 'Không có kết quả.',
                                textAlign: TextAlign.center,
                                style: Theme.of(context)
                                    .textTheme
                                    .bodyMedium
                                    ?.copyWith(color: colors.onSurfaceVariant),
                              ),
                            ],
                          ),
                        ),
                      )
                    : AdaptiveScrollbar(
                        builder: (context, scrollController) => ListView.separated(
                          controller: scrollController,
                          physics: AppBreakpoints.scrollPhysicsFor(context),
                          itemCount: hits.length,
                          separatorBuilder: (_, __) => const Divider(height: 1),
                          itemBuilder: (context, index) {
                            final hit = hits[index];
                            final conv = convById[hit.conversationId];
                            final roomTitle = safeConversationTitle(
                              title: conv?.title,
                              isGroup: conv?.isGroup ?? false,
                            );
                            final timeLabel = formatConversationTime(hit.createdAtMs);
                            return ListTile(
                              leading: AppAvatar(
                                displayName: roomTitle,
                                seedId: hit.conversationId,
                                radius: 18,
                                isGroup: conv?.isGroup ?? false,
                              ),
                              title: RichText(
                                text: TextSpan(
                                  style: Theme.of(context).textTheme.bodyMedium,
                                  children: _buildHighlightedSpans(hit.snippet, highlightColor),
                                ),
                              ),
                              subtitle: Text(
                                roomTitle,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                              trailing: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  if (timeLabel.isNotEmpty) ...<Widget>[
                                    Text(
                                      timeLabel,
                                      style: Theme.of(context).textTheme.labelSmall?.copyWith(
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                    ),
                                    const SizedBox(width: AppSpacing.xs),
                                  ],
                                  const Icon(Icons.chevron_right, size: 18),
                                ],
                              ),
                              onTap: () {
                                FocusScope.of(context).unfocus();
                                if (widget.onSelectHit != null) {
                                  widget.onSelectHit!(hit);
                                  return;
                                }
                                unawaited(
                                  context.push(
                                    AppRoutes.chatRoomPath(
                                      hit.conversationId,
                                      anchorRowId: hit.localRowId,
                                      isGroup: conv?.isGroup ?? false,
                                    ),
                                  ),
                                );
                              },
                            );
                          },
                        ),
                      ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
