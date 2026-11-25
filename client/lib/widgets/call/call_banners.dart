import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:flutter/material.dart';

/// Displays the Audio-First Fallback notice when bandwidth degrades (`US-019`).
class CallAudioFirstBanner extends StatelessWidget {
  const CallAudioFirstBanner({
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String locale;

  @override
  Widget build(BuildContext context) {
    return AppNoticeBanner(
      message: L10nKeys.resolve(L10nKeys.callAudioFirstBanner, locale: locale),
      tone: AppNoticeTone.callStage,
      variant: AppNoticeVariant.topStrip,
      icon: Icons.network_check,
      liveRegion: true,
    );
  }
}

/// Displays local ICE or remote peer reconnecting banner on the dark call stage (`US-020`).
class CallReconnectingBanner extends StatelessWidget {
  const CallReconnectingBanner({
    this.locale = L10nKeys.localeVi,
    this.peerReconnecting = false,
    this.graceTimeoutSecs,
    super.key,
  });

  final String locale;
  final bool peerReconnecting;
  final int? graceTimeoutSecs;

  @override
  Widget build(BuildContext context) {
    final messageKey = peerReconnecting
        ? L10nKeys.callPeerReconnectingBanner
        : L10nKeys.callReconnectingBanner;
    return AppNoticeBanner(
      message: L10nKeys.resolve(messageKey, locale: locale),
      tone: AppNoticeTone.callStage,
      variant: AppNoticeVariant.topStrip,
      isLoading: true,
      liveRegion: true,
    );
  }
}
