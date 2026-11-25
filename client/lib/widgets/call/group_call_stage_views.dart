import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/e2ee/e2ee_badge.dart';
import 'package:chat_client/widgets/settings/transport_region_chip.dart';
import 'package:flutter/material.dart';

export 'package:chat_client/widgets/call/active_call_return_bar.dart' show CallLiveDurationText;

/// Top AppBar for `GroupCallPage` displaying minimize, title, `[🔒 SFrame]`, geo-region, `N/16`, duration, and sidebar toggle.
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
    final title = roomTitle.isNotEmpty
        ? roomTitle
        : (fallbackTitle.isNotEmpty
            ? fallbackTitle
            : L10nKeys.resolve(L10nKeys.callGroupTitle, locale: locale));
    return AppBar(
      automaticallyImplyLeading: onMinimizePressed == null,
      leading: onMinimizePressed != null
          ? IconButton(
              icon: const Icon(Icons.keyboard_arrow_down_rounded),
              tooltip: L10nKeys.resolve(L10nKeys.callActionMinimize, locale: locale),
              onPressed: onMinimizePressed,
            )
          : null,
      title: Row(
        children: <Widget>[
          Expanded(child: Text(title, maxLines: 1, overflow: TextOverflow.ellipsis)),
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
          const SizedBox(width: 4),
          Chip(
            visualDensity: VisualDensity.compact,
            materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
            padding: const EdgeInsets.symmetric(horizontal: 4),
            labelPadding: const EdgeInsets.symmetric(horizontal: 4),
            label: Text(
              '$participantCount/$kMaxSfuParticipants',
              style: const TextStyle(fontFeatures: <FontFeature>[FontFeature.tabularFigures()]),
            ),
          ),
          if (connectedAtMs != null) ...<Widget>[
            const SizedBox(width: 6),
            CallLiveDurationText(
              connectedAtMs: connectedAtMs!,
              style: Theme.of(context).textTheme.labelMedium,
            ),
          ],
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
}

/// Live banner displayed during `RECONNECT_MEDIA` (`<= 5s`, `US-025`).
class ReconnectingSfuBanner extends StatelessWidget {
  const ReconnectingSfuBanner({required this.locale, super.key});

  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Semantics(
      liveRegion: true,
      child: ColoredBox(
        color: colors.secondaryContainer,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              const SizedBox(width: 16, height: 16, child: CircularProgressIndicator.adaptive()),
              const SizedBox(width: 10),
              Text(
                L10nKeys.resolve(L10nKeys.callGroupSfuReconnecting, locale: locale),
                style: Theme.of(
                  context,
                ).textTheme.labelMedium?.copyWith(color: colors.onSecondaryContainer),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Non-blocking Wayland ScreenCast Portal wait banner (`US-029`).
class WaylandWaitingBanner extends StatelessWidget {
  const WaylandWaitingBanner({required this.locale, super.key});

  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return ColoredBox(
      color: colors.tertiaryContainer,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            const SizedBox(width: 14, height: 14, child: CircularProgressIndicator.adaptive()),
            const SizedBox(width: 8),
            Text(
              L10nKeys.resolve(L10nKeys.screenShareWaylandWaiting, locale: locale),
              style: Theme.of(
                context,
              ).textTheme.labelMedium?.copyWith(color: colors.onTertiaryContainer),
            ),
          ],
        ),
      ),
    );
  }
}

/// Dismissible informational banner for stage auto-revoke or Make-Before-Break fallback notices.
class GroupCallNoticeBanner extends StatelessWidget {
  const GroupCallNoticeBanner({required this.message, required this.onDismiss, super.key});

  final String message;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    return MaterialBanner(
      content: Text(message),
      actions: <Widget>[TextButton(onPressed: onDismiss, child: const Icon(Icons.close))],
    );
  }
}

/// Empty-room waiting view with `60s` resource-saving countdown and Invite CTA (`US-026`).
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
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            const CircleAvatar(radius: 36, child: Icon(Icons.groups, size: 36)),
            const SizedBox(height: 12),
            Text(
              L10nKeys.resolve(L10nKeys.callGroupEmptyWaiting, locale: locale),
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.titleMedium,
            ),
            if (countdownSecs != null) ...<Widget>[
              const SizedBox(height: 6),
              Text(
                '${countdownSecs}s',
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
            ],
            const SizedBox(height: 14),
            FilledButton.icon(
              onPressed: onInviteMore,
              icon: const Icon(Icons.person_add),
              label: Text(L10nKeys.resolve(L10nKeys.callGroupInviteMore, locale: locale)),
            ),
          ],
        ),
      ),
    );
  }
}

/// Error / `ROOM_CAPACITY_REACHED` (`16/16`) recovery card (`US-025` AC#2).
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
    final colors = Theme.of(context).colorScheme;
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 420),
        child: Card(
          child: Padding(
            padding: const EdgeInsets.all(20),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(Icons.group_off, size: 42, color: colors.error),
                const SizedBox(height: 12),
                Text(
                  L10nKeys.resolve(L10nKeys.callGroupCapacityTitle, locale: locale),
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
                const SizedBox(height: 8),
                Text(message, textAlign: TextAlign.center),
                const SizedBox(height: 16),
                Wrap(
                  spacing: 10,
                  runSpacing: 8,
                  alignment: WrapAlignment.center,
                  children: <Widget>[
                    OutlinedButton(
                      onPressed: onRetry,
                      child: Text(
                        L10nKeys.resolve(L10nKeys.callGroupCapacityRetry, locale: locale),
                      ),
                    ),
                    FilledButton(
                      onPressed: onBackToChat,
                      child: Text(
                        L10nKeys.resolve(L10nKeys.callGroupCapacityBackToChat, locale: locale),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Desktop Expanded (`>= 1100px`) participant roster sidebar for `GroupCallPage`.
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
    final colors = Theme.of(context).colorScheme;
    return SizedBox(
      width: 260,
      child: ColoredBox(
        color: colors.surfaceContainerLow,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.all(12),
              child: Text(
                '${L10nKeys.resolve(L10nKeys.callGroupParticipantsLabel, locale: locale)} '
                '(${participants.length})',
                style: Theme.of(context).textTheme.titleSmall,
              ),
            ),
            const Divider(height: 1),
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
                    ),
                    title: Text(p.displayName, maxLines: 1, overflow: TextOverflow.ellipsis),
                    trailing: p.isAudioFirst
                        ? const Icon(Icons.network_check, size: 16)
                        : (p.isViewportPaused
                            ? const Icon(Icons.pause_circle_outline, size: 16)
                            : null),
                  );
                },
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(10),
              child: OutlinedButton.icon(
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
