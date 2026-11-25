import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/e2ee/e2ee_badge.dart';
import 'package:flutter/material.dart';

/// Adaptive `AppBar` for `ChatRoomPage` supporting 1-1 P2P calls, SFU group calls, and E2EE badge.
class ChatRoomAppBar extends StatelessWidget implements PreferredSizeWidget {
  const ChatRoomAppBar({
    required this.roomTitle,
    required this.isGroup,
    required this.embeddedMode,
    required this.isCompactApple,
    required this.showFullGroupCallLabel,
    required this.conversationRemoved,
    required this.connectionState,
    required this.onStartGroupSfuCall,
    required this.onStartAudioCall,
    required this.onStartVideoCall,
    required this.onOpenSearch,
    required this.onOpenReport,
    required this.onToggleInspector,
    this.conversationId,
    this.e2eeEnabled = false,
    this.hasKeyChangeWarning = false,
    this.onOpenSafetyNumber,
    this.onBackPressed,
    super.key,
  });

  final String roomTitle;
  final bool isGroup;
  final bool embeddedMode;
  final bool isCompactApple;
  final bool showFullGroupCallLabel;
  final bool conversationRemoved;
  final ConnectionStateDto connectionState;
  final VoidCallback onStartGroupSfuCall;
  final VoidCallback onStartAudioCall;
  final VoidCallback onStartVideoCall;
  final VoidCallback onOpenSearch;
  final VoidCallback onOpenReport;
  final VoidCallback onToggleInspector;
  final String? conversationId;
  final bool e2eeEnabled;
  final bool hasKeyChangeWarning;
  final VoidCallback? onOpenSafetyNumber;
  final VoidCallback? onBackPressed;

  @override
  Size get preferredSize => const Size.fromHeight(kToolbarHeight);

  String _resolveSubtitle() {
    if (conversationRemoved) return 'Đã rời cuộc trò chuyện';
    if (connectionState == ConnectionStateDto.offline) return 'Ngoại tuyến';
    if (e2eeEnabled) return 'Mã hóa đầu cuối';
    if (isGroup) return 'Nhóm chat';
    return connectionState == ConnectionStateDto.connected ? 'Trực tuyến' : 'Đang kết nối...';
  }

  @override
  Widget build(BuildContext context) {
    final canStartGroupCall = !conversationRemoved && connectionState != ConnectionStateDto.offline;
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final subtitleText = _resolveSubtitle();
    final isOnline = connectionState == ConnectionStateDto.connected && !conversationRemoved;

    return AppBar(
      automaticallyImplyLeading: !embeddedMode,
      centerTitle: false,
      titleSpacing: embeddedMode ? AppSpacing.md : 0,
      leading: onBackPressed != null
          ? IconButton(
              tooltip: 'Quay lại danh sách',
              onPressed: onBackPressed,
              icon: Icon(isCompactApple ? Icons.arrow_back_ios_new : Icons.arrow_back),
            )
          : null,
      title: InkWell(
        borderRadius: BorderRadius.circular(AppRadii.sm),
        onTap: onToggleInspector,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppSpacing.xs, vertical: AppSpacing.xs),
          child: Row(
            children: <Widget>[
              AppAvatar(
                displayName: roomTitle,
                seedId: conversationId,
                radius: 18,
                isGroup: isGroup,
                showOnlineDot: !isGroup && !conversationRemoved,
                isOnline: isOnline,
              ),
              const SizedBox(width: AppSpacing.sm),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Flexible(
                          child: Tooltip(
                            message: roomTitle,
                            child: Text(
                              roomTitle,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.titleMedium?.copyWith(
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                        ),
                        if (e2eeEnabled) ...<Widget>[
                          const SizedBox(width: AppSpacing.xs),
                          E2eeBadge(
                            hasKeyWarning: hasKeyChangeWarning,
                            compact: true,
                            onTap: onOpenSafetyNumber,
                          ),
                        ],
                      ],
                    ),
                    Text(
                      subtitleText,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.labelSmall?.copyWith(
                        color: connectionState == ConnectionStateDto.offline
                            ? colors.error
                            : colors.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        if (isGroup)
          Semantics(
            button: true,
            enabled: canStartGroupCall,
            label: 'Bắt đầu họp nhóm video SFU',
            child: showFullGroupCallLabel
                ? Padding(
                    padding: const EdgeInsets.only(right: AppSpacing.xs),
                    child: FilledButton.tonalIcon(
                      onPressed: canStartGroupCall ? onStartGroupSfuCall : null,
                      icon: const Icon(Icons.video_call, size: 18),
                      label: const Text('Họp nhóm SFU'),
                    ),
                  )
                : IconButton(
                    tooltip: conversationRemoved
                        ? 'Đã rời nhóm'
                        : (connectionState == ConnectionStateDto.offline
                            ? 'Cần mạng để họp nhóm'
                            : 'Họp nhóm SFU'),
                    onPressed: canStartGroupCall ? onStartGroupSfuCall : null,
                    icon: const Icon(Icons.video_call),
                  ),
          )
        else ...<Widget>[
          IconButton(
            tooltip: 'Gọi thoại 1-1',
            onPressed: conversationRemoved ? null : onStartAudioCall,
            icon: const Icon(Icons.call),
          ),
          IconButton(
            tooltip: 'Gọi video 1-1',
            onPressed: conversationRemoved ? null : onStartVideoCall,
            icon: const Icon(Icons.videocam),
          ),
        ],
        if (showFullGroupCallLabel) ...<Widget>[
          IconButton(
            tooltip: 'Tìm trong phòng',
            onPressed: onOpenSearch,
            icon: const Icon(Icons.search),
          ),
          IconButton(
            tooltip: 'Báo cáo vi phạm',
            onPressed: onOpenReport,
            icon: const Icon(Icons.flag_outlined),
          ),
        ],
        IconButton(
          tooltip: 'Chi tiết phòng',
          onPressed: onToggleInspector,
          icon: const Icon(Icons.info_outline),
        ),
        if (!showFullGroupCallLabel)
          PopupMenuButton<String>(
            tooltip: 'Tùy chọn phòng',
            onSelected: (value) {
              if (value == 'search') {
                onOpenSearch();
              } else if (value == 'report') {
                onOpenReport();
              }
            },
            itemBuilder: (_) => const <PopupMenuEntry<String>>[
              PopupMenuItem<String>(
                value: 'search',
                child: Row(
                  children: <Widget>[
                    Icon(Icons.search, size: 18),
                    SizedBox(width: AppSpacing.sm),
                    Text('Tìm trong phòng'),
                  ],
                ),
              ),
              PopupMenuItem<String>(
                value: 'report',
                child: Row(
                  children: <Widget>[
                    Icon(Icons.flag_outlined, size: 18),
                    SizedBox(width: AppSpacing.sm),
                    Text('Báo cáo vi phạm'),
                  ],
                ),
              ),
            ],
          ),
      ],
    );
  }
}
