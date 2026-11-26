import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/e2ee/e2ee_key_change_banner.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:chat_client/widgets/storage/storage_banner_host_scope.dart';
import 'package:flutter/material.dart';

/// Unified top-strip notice stack for [ChatRoomPage] (storage, E2EE key change, removal, errors).
class ChatRoomNoticeBanners extends StatelessWidget {
  const ChatRoomNoticeBanners({
    required this.room,
    required this.e2eeState,
    required this.storageHealth,
    required this.showLowStorageBanner,
    required this.onQuickClearMediaCache,
    required this.onRefreshStorage,
    required this.onVerifySafetyNumber,
    required this.onAcceptNewKey,
    required this.onBackPressed,
    super.key,
  });

  final ChatRoomState room;
  final ConversationE2eeState e2eeState;
  final StorageHealthState storageHealth;
  final bool showLowStorageBanner;
  final VoidCallback onQuickClearMediaCache;
  final VoidCallback onRefreshStorage;
  final ValueChanged<String> onVerifySafetyNumber;
  final ValueChanged<String> onAcceptNewKey;
  final VoidCallback onBackPressed;

  @override
  Widget build(BuildContext context) {
    final showFallbackStorage = showLowStorageBanner &&
        storageHealth.isLowStorage &&
        !StorageBannerHostScope.isHosted(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        if (showFallbackStorage)
          LowStorageBanner(
            health: storageHealth,
            locale: resolveAppLocale(context),
            onQuickClearMediaCache: onQuickClearMediaCache,
            onRefresh: onRefreshStorage,
          ),
        if (e2eeState.activeKeyChanges.isNotEmpty)
          E2eeKeyChangeBanner(
            notice: e2eeState.activeKeyChanges.first,
            onVerifySafetyNumber: () =>
                onVerifySafetyNumber(e2eeState.activeKeyChanges.first.peerUserId),
            onAcceptNewKey: () => onAcceptNewKey(e2eeState.activeKeyChanges.first.peerUserId),
          ),
        if (room.conversationRemoved)
          AppNoticeBanner(
            message: 'Bạn không còn là thành viên của cuộc trò chuyện này.',
            tone: AppNoticeTone.warning,
            variant: AppNoticeVariant.topStrip,
            liveRegion: true,
            actions: <Widget>[
              TextButton(onPressed: onBackPressed, child: const Text('Quay lại')),
            ],
          ),
        if (room.errorMessage != null)
          AppNoticeBanner(
            message: room.errorMessage!,
            tone: AppNoticeTone.error,
            variant: AppNoticeVariant.topStrip,
            liveRegion: true,
          ),
      ],
    );
  }
}
