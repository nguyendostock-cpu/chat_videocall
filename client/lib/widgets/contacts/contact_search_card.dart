import 'dart:async';

import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_search_field.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

enum _ContactOverflowAction { block, report }

/// Adaptive user search card with `AppSearchField` and `>= 48dp` Mobile action hit targets.
class ContactSearchCard extends ConsumerStatefulWidget {
  const ContactSearchCard({
    required this.onAudioCall,
    required this.onVideoCall,
    required this.onChat,
    required this.onReport,
    super.key,
  });

  final ValueChanged<UserProfileDto> onAudioCall;
  final ValueChanged<UserProfileDto> onVideoCall;
  final ValueChanged<UserProfileDto> onChat;
  final ValueChanged<UserProfileDto> onReport;

  @override
  ConsumerState<ContactSearchCard> createState() => _ContactSearchCardState();
}

class _ContactSearchCardState extends ConsumerState<ContactSearchCard> {
  final _searchController = TextEditingController();

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final state = ref.watch(userSearchProvider);
    final search = ref.read(userSearchProvider.notifier);
    final blocked = ref.read(blockedUsersProvider.notifier);
    final isCompact = AppBreakpoints.sizeClassOf(context) == WindowSizeClass.compact;

    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            AppSearchField(
              controller: _searchController,
              hintText: 'Nhập @username hoặc tên...',
              showSubmitButton: true,
              submitTooltip: 'Tìm người dùng',
              onSubmitted: (q) => unawaited(search.search(q)),
            ),
            if (state.isLoading)
              const Padding(
                padding: EdgeInsets.only(top: AppSpacing.sm),
                child: LinearProgressIndicator(minHeight: 2),
              ),
            if (state.errorMessage != null)
              Padding(
                padding: const EdgeInsets.only(top: AppSpacing.sm),
                child: AppNoticeBanner(
                  message: state.errorMessage!,
                  tone: AppNoticeTone.error,
                  liveRegion: true,
                ),
              ),
            if (!state.isLoading && state.errorMessage == null && state.results.isEmpty)
              Padding(
                padding: const EdgeInsets.only(top: AppSpacing.sm),
                child: Text(
                  'Nhập @username hoặc tên rồi nhấn tìm kiếm.',
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            for (final user in state.results) ...<Widget>[
              const Divider(height: AppSpacing.md),
              if (isCompact)
                _buildCompactRow(context, user, blocked)
              else
                _buildWideTile(user, blocked),
            ],
          ],
        ),
      ),
    );
  }

  Widget _buildCompactRow(
    BuildContext context,
    UserProfileDto user,
    BlockedUsersController blocked,
  ) {
    final textTheme = Theme.of(context).textTheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: AppSpacing.xs),
      child: Row(
        children: <Widget>[
          AppAvatar(displayName: user.displayName, seedId: user.id, radius: 18),
          const SizedBox(width: AppSpacing.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  user.displayName,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: textTheme.bodyLarge,
                ),
                Text(
                  '@${user.username}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: textTheme.bodySmall,
                ),
              ],
            ),
          ),
          _actionButton(
            icon: Icons.call_outlined,
            tooltip: L10nKeys.resolve(L10nKeys.callTitleAudio),
            minTarget: AppSpacing.minTouchTarget,
            onPressed: () => widget.onAudioCall(user),
          ),
          _actionButton(
            icon: Icons.videocam_outlined,
            tooltip: L10nKeys.resolve(L10nKeys.callTitleVideo),
            minTarget: AppSpacing.minTouchTarget,
            onPressed: () => widget.onVideoCall(user),
          ),
          _actionButton(
            icon: Icons.chat_bubble_outline,
            tooltip: 'Nhắn tin 1-1',
            minTarget: AppSpacing.minTouchTarget,
            onPressed: () => widget.onChat(user),
          ),
          _CompactOverflowMenu(
            onBlock: () => unawaited(blocked.blockUser(user.id)),
            onReport: () => widget.onReport(user),
          ),
        ],
      ),
    );
  }

  Widget _buildWideTile(UserProfileDto user, BlockedUsersController blocked) {
    return ListTile(
      dense: true,
      contentPadding: EdgeInsets.zero,
      leading: AppAvatar(displayName: user.displayName, seedId: user.id, radius: 18),
      title: Text(user.displayName, maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Text('@${user.username}', maxLines: 1, overflow: TextOverflow.ellipsis),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          _actionButton(
            icon: Icons.call_outlined,
            tooltip: L10nKeys.resolve(L10nKeys.callTitleAudio),
            minTarget: 34,
            onPressed: () => widget.onAudioCall(user),
          ),
          _actionButton(
            icon: Icons.videocam_outlined,
            tooltip: L10nKeys.resolve(L10nKeys.callTitleVideo),
            minTarget: 34,
            onPressed: () => widget.onVideoCall(user),
          ),
          _actionButton(
            icon: Icons.chat_bubble_outline,
            tooltip: 'Nhắn tin 1-1',
            minTarget: 34,
            onPressed: () => widget.onChat(user),
          ),
          _actionButton(
            icon: Icons.block,
            tooltip: 'Chặn người dùng',
            minTarget: 34,
            onPressed: () => unawaited(blocked.blockUser(user.id)),
          ),
          _actionButton(
            icon: Icons.flag_outlined,
            tooltip: 'Báo cáo vi phạm',
            minTarget: 34,
            onPressed: () => widget.onReport(user),
          ),
        ],
      ),
    );
  }

  Widget _actionButton({
    required IconData icon,
    required String tooltip,
    required double minTarget,
    required VoidCallback onPressed,
  }) {
    final compact = minTarget < AppSpacing.minTouchTarget;
    return IconButton(
      tooltip: tooltip,
      visualDensity: compact ? VisualDensity.compact : VisualDensity.standard,
      constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
      padding: compact ? const EdgeInsets.all(6) : EdgeInsets.zero,
      onPressed: onPressed,
      icon: Icon(icon, size: 20),
    );
  }
}

class _CompactOverflowMenu extends StatelessWidget {
  const _CompactOverflowMenu({
    required this.onBlock,
    required this.onReport,
  });

  final VoidCallback onBlock;
  final VoidCallback onReport;

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: const BoxConstraints(
        minWidth: AppSpacing.minTouchTarget,
        minHeight: AppSpacing.minTouchTarget,
      ),
      child: PopupMenuButton<_ContactOverflowAction>(
        tooltip: 'Tùy chọn khác',
        padding: EdgeInsets.zero,
        style: IconButton.styleFrom(
          minimumSize: const Size(AppSpacing.minTouchTarget, AppSpacing.minTouchTarget),
        ),
        icon: const Icon(Icons.more_vert, size: 20),
        onSelected: (action) {
          switch (action) {
            case _ContactOverflowAction.block:
              onBlock();
            case _ContactOverflowAction.report:
              onReport();
          }
        },
        itemBuilder: (context) => const <PopupMenuEntry<_ContactOverflowAction>>[
          PopupMenuItem<_ContactOverflowAction>(
            value: _ContactOverflowAction.block,
            child: ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(Icons.block),
              title: Text('Chặn người dùng'),
            ),
          ),
          PopupMenuItem<_ContactOverflowAction>(
            value: _ContactOverflowAction.report,
            child: ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(Icons.flag_outlined),
              title: Text('Báo cáo vi phạm'),
            ),
          ),
        ],
      ),
    );
  }
}
