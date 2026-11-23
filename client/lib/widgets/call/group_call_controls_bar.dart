import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Group call media control bar with WCAG 2.2 AA hit targets (`>= 48dp` Mobile / `>= 32dp` Desktop),
/// `Semantics` toggled labels, and Screen Share / Invite actions (`US-025`..`US-029`).
class GroupCallControlsBar extends StatelessWidget {
  const GroupCallControlsBar({
    required this.controls,
    required this.isDesktop,
    required this.onToggleMic,
    required this.onToggleCamera,
    required this.onFlipCamera,
    required this.onCycleAudioRoute,
    required this.onToggleScreenShare,
    required this.onInviteMore,
    required this.onLeave,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final CallMediaControlsState controls;
  final bool isDesktop;
  final VoidCallback onToggleMic;
  final VoidCallback onToggleCamera;
  final VoidCallback onFlipCamera;
  final VoidCallback onCycleAudioRoute;
  final VoidCallback onToggleScreenShare;
  final VoidCallback onInviteMore;
  final VoidCallback onLeave;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final minHeight = isDesktop ? 36.0 : 48.0;
    final routeIcon = switch (controls.audioRoute) {
      CallAudioRoute.earpiece => Icons.hearing,
      CallAudioRoute.speaker => Icons.volume_up,
      CallAudioRoute.bluetooth => Icons.bluetooth_audio,
    };
    final routeKey = switch (controls.audioRoute) {
      CallAudioRoute.earpiece => L10nKeys.callActionRouteEarpiece,
      CallAudioRoute.speaker => L10nKeys.callActionRouteSpeaker,
      CallAudioRoute.bluetooth => L10nKeys.callActionRouteBluetooth,
    };

    return Wrap(
      alignment: WrapAlignment.center,
      spacing: 10,
      runSpacing: 8,
      children: <Widget>[
        _GroupControlButton(
          minHeight: minHeight,
          icon: controls.micMuted ? Icons.mic_off : Icons.mic,
          label: L10nKeys.resolve(
            controls.micMuted ? L10nKeys.callActionUnmute : L10nKeys.callActionMute,
            locale: locale,
          ),
          toggled: controls.micMuted,
          onPressed: onToggleMic,
        ),
        _GroupControlButton(
          minHeight: minHeight,
          icon: controls.cameraEnabled ? Icons.videocam : Icons.videocam_off,
          label: L10nKeys.resolve(
            controls.cameraEnabled ? L10nKeys.callActionCameraOff : L10nKeys.callActionCameraOn,
            locale: locale,
          ),
          toggled: controls.cameraEnabled,
          onPressed: onToggleCamera,
        ),
        _GroupControlButton(
          minHeight: minHeight,
          icon: Icons.cameraswitch,
          label: L10nKeys.resolve(L10nKeys.callActionFlipCamera, locale: locale),
          toggled: false,
          onPressed: controls.cameraEnabled ? onFlipCamera : null,
        ),
        _GroupControlButton(
          minHeight: minHeight,
          icon: routeIcon,
          label: L10nKeys.resolve(routeKey, locale: locale),
          toggled: controls.audioRoute != CallAudioRoute.earpiece,
          onPressed: onCycleAudioRoute,
        ),
        _GroupControlButton(
          minHeight: minHeight,
          icon: controls.screenShareActive ? Icons.stop_screen_share : Icons.screen_share,
          label: L10nKeys.resolve(
            controls.screenShareActive
                ? L10nKeys.screenShareActionStop
                : L10nKeys.screenShareActionStart,
            locale: locale,
          ),
          toggled: controls.screenShareActive,
          onPressed: onToggleScreenShare,
        ),
        _GroupControlButton(
          minHeight: minHeight,
          icon: Icons.person_add_alt_1,
          label: L10nKeys.resolve(L10nKeys.callGroupInviteMore, locale: locale),
          toggled: false,
          onPressed: onInviteMore,
        ),
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minHeight, minHeight: minHeight),
          child: FilledButton.icon(
            style: FilledButton.styleFrom(backgroundColor: colors.error),
            onPressed: onLeave,
            icon: const Icon(Icons.call_end),
            label: Text(L10nKeys.resolve(L10nKeys.callActionHangup, locale: locale)),
          ),
        ),
      ],
    );
  }
}

class _GroupControlButton extends StatelessWidget {
  const _GroupControlButton({
    required this.minHeight,
    required this.icon,
    required this.label,
    required this.toggled,
    required this.onPressed,
  });

  final double minHeight;
  final IconData icon;
  final String label;
  final bool toggled;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      toggled: toggled,
      label: label,
      child: ConstrainedBox(
        constraints: BoxConstraints(minWidth: minHeight, minHeight: minHeight),
        child: toggled
            ? FilledButton.tonalIcon(
                onPressed: onPressed,
                icon: Icon(icon),
                label: Text(label),
              )
            : OutlinedButton.icon(
                onPressed: onPressed,
                icon: Icon(icon),
                label: Text(label),
              ),
      ),
    );
  }
}
