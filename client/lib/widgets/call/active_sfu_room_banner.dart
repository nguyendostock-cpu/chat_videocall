import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Pure presentation top-strip banner prompting the user to voluntarily rejoin a live SFU room.
///
/// Uses [AppNoticeBanner] (`AppNoticeTone.info`, `topStrip`, `liveRegion: true`) and strictly
/// avoids auto-joining or touching microphone/camera until the user taps Rejoin.
class ActiveSfuRoomBanner extends StatelessWidget {
  const ActiveSfuRoomBanner({
    required this.room,
    required this.onRejoin,
    required this.onDismiss,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final ActiveSfuRoomPrompt room;
  final VoidCallback onRejoin;
  final VoidCallback onDismiss;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final cleanTitle = safeConversationTitle(title: room.roomTitle, isGroup: true);
    final bannerTitle = L10nKeys.resolve(L10nKeys.callSfuRejoinBanner, locale: locale);
    final rejoinLabel = L10nKeys.resolve(L10nKeys.callSfuRejoinAction, locale: locale);
    final dismissLabel = L10nKeys.resolve(L10nKeys.callSfuRejoinDismiss, locale: locale);
    final colors = Theme.of(context).colorScheme;

    return ColoredBox(
      color: colors.primaryContainer,
      child: SafeArea(
        bottom: false,
        child: AppNoticeBanner(
          title: bannerTitle,
          message: '$cleanTitle (${room.participantCount}/$kMaxSfuParticipants)',
          variant: AppNoticeVariant.topStrip,
          icon: Icons.groups_rounded,
          liveRegion: true,
          actions: <Widget>[
            FilledButton.tonal(
              onPressed: room.isJoining ? null : onRejoin,
              child: room.isJoining
                  ? Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        const AdaptiveLoadingIndicator(size: 16),
                        const SizedBox(width: AppSpacing.xs),
                        Text(rejoinLabel),
                      ],
                    )
                  : Text(rejoinLabel),
            ),
            TextButton(
              onPressed: room.isJoining ? null : onDismiss,
              child: Text(dismissLabel),
            ),
          ],
        ),
      ),
    );
  }
}
