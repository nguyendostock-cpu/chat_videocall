import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Action bar for incoming 1-1 call (Accept Audio, Accept Video, Decline).
class IncomingCallControls extends StatelessWidget {
  const IncomingCallControls({
    required this.isVideoCall,
    required this.onAcceptAudio,
    required this.onAcceptVideo,
    required this.onDecline,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final bool isVideoCall;
  final VoidCallback onAcceptAudio;
  final VoidCallback onAcceptVideo;
  final VoidCallback onDecline;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Wrap(
      alignment: WrapAlignment.center,
      spacing: 16,
      runSpacing: 12,
      children: <Widget>[
        FilledButton.icon(
          style: FilledButton.styleFrom(backgroundColor: colors.error),
          onPressed: onDecline,
          icon: const Icon(Icons.call_end),
          label: Text(L10nKeys.resolve(L10nKeys.callActionDecline, locale: locale)),
        ),
        FilledButton.tonalIcon(
          onPressed: onAcceptAudio,
          icon: const Icon(Icons.call),
          label: Text(L10nKeys.resolve(L10nKeys.callActionAcceptAudio, locale: locale)),
        ),
        if (isVideoCall)
          FilledButton.icon(
            onPressed: onAcceptVideo,
            icon: const Icon(Icons.videocam),
            label: Text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo, locale: locale)),
          ),
      ],
    );
  }
}

/// Active / outgoing in-call toolbar (Mic, Camera, Flip Camera, Audio Route, Hangup, `US-020`).
class ActiveCallControlsBar extends StatelessWidget {
  const ActiveCallControlsBar({
    required this.controls,
    required this.onToggleMic,
    required this.onToggleCamera,
    required this.onFlipCamera,
    required this.onCycleAudioRoute,
    required this.onHangup,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final CallMediaControlsState controls;
  final VoidCallback onToggleMic;
  final VoidCallback onToggleCamera;
  final VoidCallback onFlipCamera;
  final VoidCallback onCycleAudioRoute;
  final VoidCallback onHangup;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final routeIcon = switch (controls.audioRoute) {
      CallAudioRoute.earpiece => Icons.hearing,
      CallAudioRoute.speaker => Icons.volume_up,
      CallAudioRoute.bluetooth => Icons.bluetooth_audio,
    };
    final routeLabelKey = switch (controls.audioRoute) {
      CallAudioRoute.earpiece => L10nKeys.callActionRouteEarpiece,
      CallAudioRoute.speaker => L10nKeys.callActionRouteSpeaker,
      CallAudioRoute.bluetooth => L10nKeys.callActionRouteBluetooth,
    };

    return Wrap(
      alignment: WrapAlignment.center,
      spacing: 12,
      runSpacing: 10,
      children: <Widget>[
        _ControlChipButton(
          icon: controls.micMuted ? Icons.mic_off : Icons.mic,
          label: L10nKeys.resolve(
            controls.micMuted ? L10nKeys.callActionUnmute : L10nKeys.callActionMute,
            locale: locale,
          ),
          selected: controls.micMuted,
          onPressed: onToggleMic,
        ),
        _ControlChipButton(
          icon: controls.cameraEnabled ? Icons.videocam : Icons.videocam_off,
          label: L10nKeys.resolve(
            controls.cameraEnabled ? L10nKeys.callActionCameraOff : L10nKeys.callActionCameraOn,
            locale: locale,
          ),
          selected: controls.cameraEnabled,
          onPressed: onToggleCamera,
        ),
        _ControlChipButton(
          icon: Icons.cameraswitch,
          label: L10nKeys.resolve(L10nKeys.callActionFlipCamera, locale: locale),
          selected: false,
          onPressed: controls.cameraEnabled ? onFlipCamera : null,
        ),
        _ControlChipButton(
          icon: routeIcon,
          label: L10nKeys.resolve(routeLabelKey, locale: locale),
          selected: controls.audioRoute != CallAudioRoute.earpiece,
          onPressed: onCycleAudioRoute,
        ),
        FilledButton.icon(
          style: FilledButton.styleFrom(backgroundColor: colors.error),
          onPressed: onHangup,
          icon: const Icon(Icons.call_end),
          label: Text(L10nKeys.resolve(L10nKeys.callActionHangup, locale: locale)),
        ),
      ],
    );
  }
}

class _ControlChipButton extends StatelessWidget {
  const _ControlChipButton({
    required this.icon,
    required this.label,
    required this.selected,
    required this.onPressed,
  });

  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    if (selected) {
      return FilledButton.tonalIcon(
        onPressed: onPressed,
        icon: Icon(icon),
        label: Text(label),
      );
    }
    return OutlinedButton.icon(
      onPressed: onPressed,
      icon: Icon(icon),
      label: Text(label),
    );
  }
}
