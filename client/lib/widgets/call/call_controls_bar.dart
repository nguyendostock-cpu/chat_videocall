import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Shared keyboard shortcut wrapper (`M`, `V`, `S`, `Escape`, `PageUp`/`PageDown`) for call stages.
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
    final semantic = AppSemanticColors.of(context);
    return _CallControlsDock(
      child: Wrap(
        alignment: WrapAlignment.center,
        spacing: AppSpacing.md,
        runSpacing: AppSpacing.sm,
        children: <Widget>[
          FilledButton.icon(
            style: FilledButton.styleFrom(
              backgroundColor: colors.error,
              foregroundColor: colors.onError,
              shape: const StadiumBorder(),
            ),
            onPressed: onDecline,
            icon: const Icon(Icons.call_end),
            label: Text(L10nKeys.resolve(L10nKeys.callActionDecline, locale: locale)),
          ),
          FilledButton.icon(
            style: FilledButton.styleFrom(
              backgroundColor: semantic.onCallScrim.withValues(alpha: 0.16),
              foregroundColor: semantic.onCallScrim,
              shape: const StadiumBorder(),
            ),
            onPressed: onAcceptAudio,
            icon: const Icon(Icons.call),
            label: Text(L10nKeys.resolve(L10nKeys.callActionAcceptAudio, locale: locale)),
          ),
          if (isVideoCall)
            FilledButton.icon(
              style: FilledButton.styleFrom(
                backgroundColor: semantic.activeSpeakerRing,
                foregroundColor: semantic.callStageSurface,
                shape: const StadiumBorder(),
              ),
              onPressed: onAcceptVideo,
              icon: const Icon(Icons.videocam),
              label: Text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo, locale: locale)),
            ),
        ],
      ),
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

    return _CallControlsDock(
      child: Wrap(
        alignment: WrapAlignment.center,
        spacing: AppSpacing.sm,
        runSpacing: AppSpacing.sm,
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
            style: FilledButton.styleFrom(
              backgroundColor: colors.error,
              foregroundColor: colors.onError,
              shape: const StadiumBorder(),
            ),
            onPressed: onHangup,
            icon: const Icon(Icons.call_end),
            label: Text(L10nKeys.resolve(L10nKeys.callActionHangup, locale: locale)),
          ),
        ],
      ),
    );
  }
}

class _CallControlsDock extends StatelessWidget {
  const _CallControlsDock({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: semantic.callTileSurface,
        borderRadius: BorderRadius.circular(28),
        border: Border.all(color: semantic.onCallScrim.withValues(alpha: 0.12)),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.md),
        child: child,
      ),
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
    final semantic = AppSemanticColors.of(context);
    final background =
        selected ? semantic.onCallScrim : semantic.onCallScrim.withValues(alpha: 0.14);
    final foreground = selected ? semantic.callStageSurface : semantic.onCallScrim;

    return FilledButton.icon(
      style: FilledButton.styleFrom(
        backgroundColor: background,
        foregroundColor: foreground,
        disabledBackgroundColor: semantic.onCallScrim.withValues(alpha: 0.06),
        disabledForegroundColor: semantic.onCallScrim.withValues(alpha: 0.38),
        shape: const StadiumBorder(),
      ),
      onPressed: onPressed,
      icon: Icon(icon, size: 18),
      label: Text(label),
    );
  }
}
