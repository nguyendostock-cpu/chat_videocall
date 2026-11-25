import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_call_action_button.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Keyboard shortcuts (`M`, `V`, `S`, `Escape`, `PageUp`/`PageDown`) for call stages.
class CallStageKeyboardShortcuts extends StatelessWidget {
  const CallStageKeyboardShortcuts({
    required this.child,
    this.onToggleMic,
    this.onToggleCamera,
    this.onToggleShare,
    this.onEscape,
    this.onPreviousPage,
    this.onNextPage,
    super.key,
  });

  final Widget child;
  final VoidCallback? onToggleMic;
  final VoidCallback? onToggleCamera;
  final VoidCallback? onToggleShare;
  final VoidCallback? onEscape;
  final VoidCallback? onPreviousPage;
  final VoidCallback? onNextPage;

  bool get _isEditingText => FocusManager.instance.primaryFocus?.context?.widget is EditableText;

  @override
  Widget build(BuildContext context) {
    return CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        if (onToggleMic != null)
          const SingleActivator(LogicalKeyboardKey.keyM): () {
            if (!_isEditingText) onToggleMic!();
          },
        if (onToggleCamera != null)
          const SingleActivator(LogicalKeyboardKey.keyV): () {
            if (!_isEditingText) onToggleCamera!();
          },
        if (onToggleShare != null)
          const SingleActivator(LogicalKeyboardKey.keyS): () {
            if (!_isEditingText) onToggleShare!();
          },
        if (onEscape != null)
          const SingleActivator(LogicalKeyboardKey.escape): () {
            if (!_isEditingText) onEscape!();
          },
        if (onPreviousPage != null)
          const SingleActivator(LogicalKeyboardKey.pageUp): onPreviousPage!,
        if (onNextPage != null) const SingleActivator(LogicalKeyboardKey.pageDown): onNextPage!,
      },
      child: Focus(autofocus: true, child: child),
    );
  }
}

/// Floating transparent stage `AppBar` with optional minimize action and live tabular call duration.
class CallStageAppBar extends StatelessWidget implements PreferredSizeWidget {
  const CallStageAppBar({
    required this.title,
    required this.subtitle,
    this.durationText,
    this.minimizeTooltip,
    this.onMinimizePressed,
    this.inviteTooltip,
    this.onInvitePressed,
    super.key,
  });

  final String title;
  final String subtitle;
  final String? durationText;
  final String? minimizeTooltip;
  final VoidCallback? onMinimizePressed;
  final String? inviteTooltip;
  final VoidCallback? onInvitePressed;

  @override
  Size get preferredSize => const Size.fromHeight(kToolbarHeight);

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final subStyle = textTheme.labelSmall?.copyWith(
      color: semantic.onCallScrim.withValues(alpha: 0.78),
    );
    return AppBar(
      automaticallyImplyLeading: onMinimizePressed == null,
      leading: onMinimizePressed != null
          ? IconButton(
              icon: const Icon(Icons.keyboard_arrow_down_rounded),
              tooltip: minimizeTooltip,
              onPressed: onMinimizePressed,
            )
          : null,
      backgroundColor: Colors.transparent,
      foregroundColor: semantic.onCallScrim,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      title: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Text(
            title,
            style: textTheme.titleMedium?.copyWith(
              color: semantic.onCallScrim,
              fontWeight: FontWeight.w600,
            ),
          ),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Flexible(
                child: Text(
                  subtitle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: subStyle,
                ),
              ),
              if (durationText != null) ...<Widget>[
                Text(' · ', style: subStyle),
                Text(
                  durationText!,
                  style: textTheme.labelSmall?.copyWith(
                    color: semantic.onCallScrim,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                  ),
                ),
              ],
            ],
          ),
        ],
      ),
      actions: <Widget>[
        if (onInvitePressed != null)
          IconButton(
            icon: const Icon(Icons.person_add_alt_1_outlined),
            tooltip: inviteTooltip,
            onPressed: onInvitePressed,
          ),
      ],
    );
  }
}

/// Action dock for incoming 1-1 call (Decline, Accept Audio, Accept Video).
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
    return AppCallControlDock(
      children: <Widget>[
        AppCallActionButton(
          icon: Icons.call_end,
          label: L10nKeys.resolve(L10nKeys.callActionDecline, locale: locale),
          role: AppCallActionRole.danger,
          onPressed: onDecline,
        ),
        AppCallActionButton(
          icon: Icons.call,
          label: L10nKeys.resolve(L10nKeys.callActionAcceptAudio, locale: locale),
          role: isVideoCall ? AppCallActionRole.standard : AppCallActionRole.positive,
          onPressed: onAcceptAudio,
        ),
        if (isVideoCall)
          AppCallActionButton(
            icon: Icons.videocam,
            label: L10nKeys.resolve(L10nKeys.callActionAcceptVideo, locale: locale),
            role: AppCallActionRole.positive,
            onPressed: onAcceptVideo,
          ),
      ],
    );
  }
}

/// Active / outgoing in-call circular dock (Mic, Camera, Flip Camera, Audio Route, Hangup).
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
          onPressed: onToggleCamera,
        ),
        AppCallActionButton(
          icon: Icons.cameraswitch,
          label: L10nKeys.resolve(L10nKeys.callActionFlipCamera, locale: locale),
          onPressed: controls.cameraEnabled ? onFlipCamera : null,
        ),
        AppCallActionButton(
          icon: routeIcon,
          label: L10nKeys.resolve(routeLabelKey, locale: locale),
          role: isNonDefaultRoute ? AppCallActionRole.active : AppCallActionRole.standard,
          toggled: isNonDefaultRoute,
          onPressed: onCycleAudioRoute,
        ),
        AppCallActionButton(
          icon: Icons.call_end,
          label: L10nKeys.resolve(L10nKeys.callActionHangup, locale: locale),
          role: AppCallActionRole.danger,
          onPressed: onHangup,
        ),
      ],
    );
  }
}
