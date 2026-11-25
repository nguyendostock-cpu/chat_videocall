import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/e2ee/e2ee_badge.dart';
import 'package:chat_client/widgets/settings/transport_region_chip.dart';
import 'package:flutter/material.dart';

export 'package:chat_client/widgets/call/active_call_return_bar.dart' show CallLiveDurationText;

/// Dark stage AppBar for `GroupCallPage` showing minimize, title, status row, and sidebar toggle.
class GroupCallAppBar extends StatelessWidget implements PreferredSizeWidget {
  const GroupCallAppBar({
    required this.roomTitle,
    required this.fallbackTitle,
    required this.participantCount,
    required this.isExpanded,
    required this.locale,
    required this.onToggleSidebar,
    this.connectedAtMs,
    this.onMinimizePressed,
    this.e2eeSframeEnabled = false,
    this.onTapSframe,
    this.transportStatus,
    super.key,
  });

  final String roomTitle;
  final String fallbackTitle;
  final int participantCount;
  final bool isExpanded;
  final String locale;
  final VoidCallback onToggleSidebar;
  final int? connectedAtMs;
  final VoidCallback? onMinimizePressed;
  final bool e2eeSframeEnabled;
  final VoidCallback? onTapSframe;
  final TransportRegionStatus? transportStatus;

  @override
  Size get preferredSize => const Size.fromHeight(kToolbarHeight);

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final title = roomTitle.isNotEmpty
        ? roomTitle
        : (fallbackTitle.isNotEmpty
            ? fallbackTitle
            : L10nKeys.resolve(L10nKeys.callGroupTitle, locale: locale));

    return AppBar(
      automaticallyImplyLeading: onMinimizePressed == null,
      backgroundColor: Colors.transparent,
      foregroundColor: semantic.onCallScrim,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      leading: onMinimizePressed != null
          ? IconButton(
              icon: const Icon(Icons.keyboard_arrow_down_rounded),
              tooltip: L10nKeys.resolve(L10nKeys.callActionMinimize, locale: locale),
              onPressed: onMinimizePressed,
            )
          : null,
      title: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: textTheme.titleMedium?.copyWith(
              color: semantic.onCallScrim,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 2),
          Row(
            children: <Widget>[
              if (connectedAtMs != null) ...<Widget>[
                CallLiveDurationText(
                  connectedAtMs: connectedAtMs!,
                  style: textTheme.labelSmall?.copyWith(
                    color: semantic.onCallScrim,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(width: 6),
              ],
              _buildCountPill(context, semantic),
              if (e2eeSframeEnabled) ...<Widget>[
                const SizedBox(width: 4),
                SframeStageChip(locale: locale, onTap: onTapSframe),
              ],
              if (transportStatus != null) ...<Widget>[
                const SizedBox(width: 4),
                Flexible(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 108),
                    child: TransportRegionChip(
                      status: transportStatus!,
                      locale: locale,
                      showProtocol: false,
                    ),
                  ),
                ),
              ],
            ],
          ),
        ],
      ),
      actions: <Widget>[
        if (isExpanded)
          IconButton(
            tooltip: L10nKeys.resolve(L10nKeys.callGroupParticipantsLabel, locale: locale),
            onPressed: onToggleSidebar,
            icon: const Icon(Icons.group),
          ),
      ],
    );
  }

  Widget _buildCountPill(BuildContext context, AppSemanticColors semantic) {
    return DecoratedBox(
      decoration: BoxDecoration(
        color: semantic.callTileSurface,
        borderRadius: BorderRadius.circular(AppRadii.pill),
        border: Border.all(color: semantic.onCallScrim.withValues(alpha: 0.16)),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
        child: Text(
          '$participantCount/$kMaxSfuParticipants',
          style: Theme.of(context).textTheme.labelSmall?.copyWith(
            color: semantic.onCallScrim,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    );
  }
}

/// Live banner displayed during `RECONNECT_MEDIA` (`<= 5s`, `US-025`).
class ReconnectingSfuBanner extends StatelessWidget {
  const ReconnectingSfuBanner({required this.locale, super.key});

  final String locale;

  @override
  Widget build(BuildContext context) {
    return AppNoticeBanner(
      message: L10nKeys.resolve(L10nKeys.callGroupSfuReconnecting, locale: locale),
      tone: AppNoticeTone.callStage,
      variant: AppNoticeVariant.topStrip,
      isLoading: true,
      liveRegion: true,
    );
  }
}

/// Non-blocking Wayland ScreenCast Portal wait banner (`US-029`).
class WaylandWaitingBanner extends StatelessWidget {
  const WaylandWaitingBanner({required this.locale, super.key});

  final String locale;

  @override
  Widget build(BuildContext context) {
    return AppNoticeBanner(
      message: L10nKeys.resolve(L10nKeys.screenShareWaylandWaiting, locale: locale),
      tone: AppNoticeTone.callStage,
      variant: AppNoticeVariant.topStrip,
      isLoading: true,
      liveRegion: true,
    );
  }
}

/// Dismissible informational banner for stage auto-revoke or Make-Before-Break fallback notices.
class GroupCallNoticeBanner extends StatelessWidget {
  const GroupCallNoticeBanner({
    required this.message,
    required this.onDismiss,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String message;
  final VoidCallback onDismiss;
  final String locale;

  @override
  Widget build(BuildContext context) {
    return AppNoticeBanner(
      message: message,
      tone: AppNoticeTone.callStage,
      variant: AppNoticeVariant.topStrip,
      liveRegion: true,
      onDismiss: onDismiss,
      dismissTooltip: L10nKeys.resolve(L10nKeys.callActionClose, locale: locale),
    );
  }
}

/// Empty-room waiting view on the dark call stage with `60s` countdown and Invite CTA (`US-026`).
class GroupCallEmptyWaitingView extends StatelessWidget {
  const GroupCallEmptyWaitingView({
    required this.countdownSecs,
    required this.locale,
    required this.onInviteMore,
    super.key,
  });

  final int? countdownSecs;
  final String locale;
  final VoidCallback onInviteMore;

  @override
  Widget build(BuildContext context) {
    return AppEmptyState(
      customLeading: const AppAvatar(displayName: '', isGroup: true, radius: 36),
      title: L10nKeys.resolve(L10nKeys.callGroupEmptyWaiting, locale: locale),
      description: countdownSecs != null ? '${countdownSecs}s' : null,
      primaryAction: FilledButton.icon(
        onPressed: onInviteMore,
        icon: const Icon(Icons.person_add),
        label: Text(L10nKeys.resolve(L10nKeys.callGroupInviteMore, locale: locale)),
      ),
      onDarkStage: true,
    );
  }
}

/// Error / `ROOM_CAPACITY_REACHED` (`16/16`) dark-stage recovery card (`US-025` AC#2).
class GroupCallCapacityOrErrorView extends StatelessWidget {
  const GroupCallCapacityOrErrorView({
    required this.message,
    required this.locale,
    required this.onRetry,
    required this.onBackToChat,
    super.key,
  });

  final String message;
  final String locale;
  final VoidCallback onRetry;
  final VoidCallback onBackToChat;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    return AppErrorState(
      title: L10nKeys.resolve(L10nKeys.callGroupCapacityTitle, locale: locale),
      message: message,
      retryLabel: L10nKeys.resolve(L10nKeys.callGroupCapacityRetry, locale: locale),
      onRetry: onRetry,
      secondaryAction: OutlinedButton(
        style: OutlinedButton.styleFrom(
          foregroundColor: semantic.onCallScrim,
          side: BorderSide(color: semantic.onCallScrim.withValues(alpha: 0.32)),
        ),
        onPressed: onBackToChat,
        child: Text(L10nKeys.resolve(L10nKeys.callGroupCapacityBackToChat, locale: locale)),
      ),
      onDarkStage: true,
    );
  }
}

/// Desktop Expanded (`>= 1100px`) dark-stage participant roster sidebar for `GroupCallPage`.
class GroupCallParticipantSidebar extends StatelessWidget {
  const GroupCallParticipantSidebar({
    required this.participants,
    required this.locale,
    required this.onInviteMore,
    super.key,
  });

  final List<SfuParticipantView> participants;
  final String locale;
  final VoidCallback onInviteMore;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final dividerColor = semantic.onCallScrim.withValues(alpha: 0.12);
    return SizedBox(
      width: 260,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: semantic.callSidebarSurface,
          border: Border(left: BorderSide(color: dividerColor)),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.all(AppSpacing.md),
              child: Text(
                '${L10nKeys.resolve(L10nKeys.callGroupParticipantsLabel, locale: locale)} '
                '(${participants.length})',
                style: textTheme.titleSmall?.copyWith(color: semantic.onCallScrim),
              ),
            ),
            Divider(height: 1, color: dividerColor),
            Expanded(
              child: ListView.builder(
                itemCount: participants.length,
                itemBuilder: (_, index) {
                  final p = participants[index];
                  return ListTile(
                    dense: true,
                    leading: Icon(
                      p.isActiveSpeaker
                          ? Icons.graphic_eq
                          : (p.isMuted ? Icons.mic_off : Icons.mic),
                      size: 18,
                      color: p.isActiveSpeaker
                          ? semantic.activeSpeakerRing
                          : semantic.onCallScrim.withValues(alpha: 0.8),
                    ),
                    title: Text(
                      p.displayName,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: textTheme.bodyMedium?.copyWith(color: semantic.onCallScrim),
                    ),
                    trailing: p.isAudioFirst
                        ? Icon(Icons.network_check, size: 16, color: semantic.warningContainer)
                        : (p.isViewportPaused
                            ? Icon(
                                Icons.pause_circle_outline,
                                size: 16,
                                color: semantic.onCallScrim.withValues(alpha: 0.72),
                              )
                            : null),
                  );
                },
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(10),
              child: OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  foregroundColor: semantic.onCallScrim,
                  side: BorderSide(color: semantic.onCallScrim.withValues(alpha: 0.24)),
                ),
                onPressed: onInviteMore,
                icon: const Icon(Icons.person_add_alt_1),
                label: Text(L10nKeys.resolve(L10nKeys.callGroupInviteMore, locale: locale)),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
