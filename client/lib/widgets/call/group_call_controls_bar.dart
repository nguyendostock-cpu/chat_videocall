import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_call_action_button.dart';
import 'package:flutter/material.dart';

/// Unified dark circular control dock for SFU group calls (`US-025`..`US-029`).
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
    final isNonDefaultRoute = controls.audioRoute != CallAudioRoute.earpiece;

    return AppCallControlDock(
      children: <Widget>[
        AppCallActionButton(
          icon: controls.micMuted ? Icons.mic_off : Icons.mic,
          label: L10nKeys.resolve(
            controls.micMuted ? L10nKeys.callActionUnmute : L10nKeys.callActionMute,
            locale: locale,
          ),
          role: controls.micMuted ? AppCallActionRole.active : AppCallActionRole.standard,
          toggled: controls.micMuted,
          isDesktop: isDesktop,
          onPressed: onToggleMic,
        ),
        AppCallActionButton(
          icon: controls.cameraEnabled ? Icons.videocam : Icons.videocam_off,
          label: L10nKeys.resolve(
            controls.cameraEnabled ? L10nKeys.callActionCameraOff : L10nKeys.callActionCameraOn,
            locale: locale,
          ),
          role: controls.cameraEnabled ? AppCallActionRole.active : AppCallActionRole.standard,
          toggled: controls.cameraEnabled,
          isDesktop: isDesktop,
          onPressed: onToggleCamera,
        ),
        AppCallActionButton(
          icon: Icons.cameraswitch,
          label: L10nKeys.resolve(L10nKeys.callActionFlipCamera, locale: locale),
          isDesktop: isDesktop,
          onPressed: controls.cameraEnabled ? onFlipCamera : null,
        ),
        AppCallActionButton(
          icon: routeIcon,
          label: L10nKeys.resolve(routeKey, locale: locale),
          role: isNonDefaultRoute ? AppCallActionRole.active : AppCallActionRole.standard,
          toggled: isNonDefaultRoute,
          isDesktop: isDesktop,
          onPressed: onCycleAudioRoute,
        ),
        AppCallActionButton(
          icon: controls.screenShareActive ? Icons.stop_screen_share : Icons.screen_share,
          label: L10nKeys.resolve(
            controls.screenShareActive
                ? L10nKeys.screenShareActionStop
                : L10nKeys.screenShareActionStart,
            locale: locale,
          ),
          role: controls.screenShareActive ? AppCallActionRole.accent : AppCallActionRole.standard,
          toggled: controls.screenShareActive,
          isDesktop: isDesktop,
          onPressed: onToggleScreenShare,
        ),
        AppCallActionButton(
          icon: Icons.person_add_alt_1,
          label: L10nKeys.resolve(L10nKeys.callGroupInviteMore, locale: locale),
          isDesktop: isDesktop,
          onPressed: onInviteMore,
        ),
        AppCallActionButton(
          icon: Icons.call_end,
          label: L10nKeys.resolve(L10nKeys.callActionHangup, locale: locale),
          role: AppCallActionRole.danger,
          isDesktop: isDesktop,
          onPressed: onLeave,
        ),
      ],
    );
  }
}
