import 'dart:async';
import 'dart:math' as math;

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Live tabular `MM:SS` / `HH:MM:SS` duration counter driven by a 1-second timer (no infinite animations).
class CallLiveDurationText extends StatefulWidget {
  const CallLiveDurationText({
    required this.connectedAtMs,
    this.prefix = '',
    this.style,
    super.key,
  });

  final int connectedAtMs;
  final String prefix;
  final TextStyle? style;

  @override
  State<CallLiveDurationText> createState() => _CallLiveDurationTextState();
}

class _CallLiveDurationTextState extends State<CallLiveDurationText> {
  Timer? _timer;
  int _elapsedSeconds = 0;

  @override
  void initState() {
    super.initState();
    _resetAndStart();
  }

  @override
  void didUpdateWidget(covariant CallLiveDurationText oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.connectedAtMs != widget.connectedAtMs) {
      _resetAndStart();
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  int _computeWallSeconds() {
    final diffMs = DateTime.now().millisecondsSinceEpoch - widget.connectedAtMs;
    return math.max(0, diffMs ~/ 1000);
  }

  void _resetAndStart() {
    _timer?.cancel();
    _elapsedSeconds = _computeWallSeconds();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (!mounted) return;
      final nextSeconds = math.max(_elapsedSeconds + 1, _computeWallSeconds());
      setState(() => _elapsedSeconds = nextSeconds);
    });
  }

  @override
  Widget build(BuildContext context) {
    final textStyle = (widget.style ?? const TextStyle()).copyWith(
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );
    return Text(
      '${widget.prefix}${formatCallDuration(Duration(seconds: _elapsedSeconds))}',
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: textStyle,
    );
  }
}

/// Global floating top bar shown across non-call routes while a 1-1 or SFU group call is live.
///
/// Strictly presentation-only (`widgets/` FSD layer: no `features/`, `pages/`, or `app/` imports).
class ActiveCallReturnBar extends StatefulWidget {
  const ActiveCallReturnBar({
    required this.peerOrRoomTitle,
    required this.isGroup,
    required this.isIncomingRinging,
    required this.mediaKind,
    required this.micMuted,
    required this.onTapBar,
    required this.onEndCall,
    this.seedId,
    this.connectedAtMs,
    this.subtitleText,
    this.locale = L10nKeys.localeVi,
    this.onToggleMic,
    this.onAcceptAudio,
    this.onAcceptVideo,
    this.onDecline,
    super.key,
  });

  final String peerOrRoomTitle;
  final String? seedId;
  final bool isGroup;
  final bool isIncomingRinging;
  final CallMediaKind mediaKind;
  final int? connectedAtMs;
  final bool micMuted;
  final String? subtitleText;
  final String locale;
  final VoidCallback onTapBar;
  final VoidCallback? onToggleMic;
  final VoidCallback onEndCall;
  final VoidCallback? onAcceptAudio;
  final VoidCallback? onAcceptVideo;
  final VoidCallback? onDecline;

  @override
  State<ActiveCallReturnBar> createState() => _ActiveCallReturnBarState();
}

class _ActiveCallReturnBarState extends State<ActiveCallReturnBar> {
  String _resolveCleanTitle() {
    final trimmed = widget.peerOrRoomTitle.trim();
    if (trimmed.isNotEmpty && trimmed != 'Người dùng' && !looksLikeRawUuid(trimmed)) {
      return trimmed;
    }
    if (widget.locale == L10nKeys.localeEn) {
      return widget.isGroup ? 'Group call' : 'Call';
    }
    return widget.isGroup ? 'Cuộc gọi nhóm' : 'Cuộc gọi';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final semantic = AppSemanticColors.of(context);
    final isDark = theme.brightness == Brightness.dark;
    final bgColor = isDark ? semantic.successContainer : semantic.activeSpeakerText;
    final fgColor = isDark ? semantic.onSuccessContainer : semantic.onCallScrim;
    final cleanTitle = _resolveCleanTitle();
    final tapHint = L10nKeys.resolve(L10nKeys.callBannerTapToReturn, locale: widget.locale);
    final mediaIcon = widget.isGroup
        ? Icons.groups_rounded
        : (widget.mediaKind == CallMediaKind.video ? Icons.videocam_rounded : Icons.call_rounded);

    return Material(
      color: bgColor,
      elevation: 2,
      child: SafeArea(
        bottom: false,
        child: Semantics(
          container: true,
          label: '$cleanTitle. $tapHint',
          child: InkWell(
            onTap: widget.onTapBar,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppSpacing.md,
                vertical: AppSpacing.sm,
              ),
              child: Row(
                children: <Widget>[
                  Stack(
                    clipBehavior: Clip.none,
                    children: <Widget>[
                      AppAvatar(
                        displayName: cleanTitle,
                        seedId: widget.seedId ?? cleanTitle,
                        radius: 16,
                        isGroup: widget.isGroup,
                      ),
                      Positioned(
                        right: -3,
                        bottom: -3,
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            color: bgColor,
                            shape: BoxShape.circle,
                            border: Border.all(color: fgColor.withValues(alpha: 0.7), width: 1.2),
                          ),
                          child: Padding(
                            padding: const EdgeInsets.all(2),
                            child: Icon(mediaIcon, size: 11, color: fgColor),
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(width: AppSpacing.md),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            Flexible(
                              child: Text(
                                cleanTitle,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.titleSmall?.copyWith(
                                  color: fgColor,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                            if (widget.connectedAtMs != null)
                              CallLiveDurationText(
                                connectedAtMs: widget.connectedAtMs!,
                                prefix: ' · ',
                                style: theme.textTheme.labelMedium?.copyWith(
                                  color: fgColor,
                                  fontWeight: FontWeight.w600,
                                ),
                              )
                            else if (widget.subtitleText != null &&
                                widget.subtitleText!.trim().isNotEmpty)
                              Flexible(
                                child: Text(
                                  ' · ${widget.subtitleText!.trim()}',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: theme.textTheme.labelMedium?.copyWith(
                                    color: fgColor.withValues(alpha: 0.9),
                                  ),
                                ),
                              ),
                          ],
                        ),
                        Text(
                          tapHint,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.labelSmall?.copyWith(
                            color: fgColor.withValues(alpha: 0.88),
                          ),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(width: AppSpacing.xs),
                  ..._buildTrailingActions(fgColor: fgColor, colors: colors),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _buildTrailingActions({required Color fgColor, required ColorScheme colors}) {
    if (widget.isIncomingRinging) {
      return <Widget>[
        if (widget.onAcceptAudio != null)
          _BarActionIconButton(
            icon: Icons.call,
            tooltip: L10nKeys.resolve(L10nKeys.callActionAcceptAudio, locale: widget.locale),
            backgroundColor: fgColor.withValues(alpha: 0.2),
            foregroundColor: fgColor,
            onPressed: widget.onAcceptAudio!,
          ),
        if (widget.mediaKind == CallMediaKind.video && widget.onAcceptVideo != null) ...<Widget>[
          const SizedBox(width: AppSpacing.xs),
          _BarActionIconButton(
            icon: Icons.videocam,
            tooltip: L10nKeys.resolve(L10nKeys.callActionAcceptVideo, locale: widget.locale),
            backgroundColor: fgColor.withValues(alpha: 0.2),
            foregroundColor: fgColor,
            onPressed: widget.onAcceptVideo!,
          ),
        ],
        const SizedBox(width: AppSpacing.xs),
        _BarActionIconButton(
          icon: Icons.call_end,
          tooltip: L10nKeys.resolve(L10nKeys.callActionDecline, locale: widget.locale),
          backgroundColor: colors.error,
          foregroundColor: colors.onError,
          onPressed: widget.onDecline ?? widget.onEndCall,
        ),
      ];
    }

    return <Widget>[
      if (widget.onToggleMic != null)
        _BarActionIconButton(
          icon: widget.micMuted ? Icons.mic_off : Icons.mic,
          tooltip: L10nKeys.resolve(
            widget.micMuted ? L10nKeys.callActionUnmute : L10nKeys.callActionMute,
            locale: widget.locale,
          ),
          backgroundColor: widget.micMuted ? fgColor : fgColor.withValues(alpha: 0.2),
          foregroundColor: widget.micMuted ? colors.surface : fgColor,
          onPressed: widget.onToggleMic!,
        ),
      const SizedBox(width: AppSpacing.xs),
      _BarActionIconButton(
        icon: Icons.call_end,
        tooltip: L10nKeys.resolve(L10nKeys.callActionHangup, locale: widget.locale),
        backgroundColor: colors.error,
        foregroundColor: colors.onError,
        onPressed: widget.onEndCall,
      ),
    ];
  }
}

class _BarActionIconButton extends StatelessWidget {
  const _BarActionIconButton({
    required this.icon,
    required this.tooltip,
    required this.backgroundColor,
    required this.foregroundColor,
    required this.onPressed,
  });

  final IconData icon;
  final String tooltip;
  final Color backgroundColor;
  final Color foregroundColor;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return IconButton(
      tooltip: tooltip,
      onPressed: onPressed,
      visualDensity: VisualDensity.compact,
      constraints: const BoxConstraints(minWidth: 36, minHeight: 36),
      style: IconButton.styleFrom(
        backgroundColor: backgroundColor,
        foregroundColor: foregroundColor,
        padding: const EdgeInsets.all(6),
      ),
      icon: Icon(icon, size: 18),
    );
  }
}

/// Checks active 1-1 and SFU group calls before starting a new call.
///
/// Re-enters via [onNavigateCall] when targeting the same conversation/peer, or shows a SnackBar
/// with a return action when another call is active. Returns `true` when handled.
bool handleActiveCallGuard(
  BuildContext context, {
  required CallSessionView callState,
  required GroupCallSessionState groupState,
  required ValueChanged<String> onNavigateCall,
  String? conversationId,
  String? peerUserId,
  String locale = L10nKeys.localeVi,
}) {
  String? targetPath;
  var sameTarget = false;
  if (groupState.isLiveSession &&
      (groupState.roomId.isNotEmpty || groupState.conversationId.isNotEmpty)) {
    final id = groupState.roomId.isNotEmpty ? groupState.roomId : groupState.conversationId;
    targetPath = AppRoutes.callPath(id, isGroup: true);
    sameTarget = conversationId != null && groupState.conversationId == conversationId;
  } else if (callState.isActiveSession && callState.callId.isNotEmpty) {
    targetPath = AppRoutes.callPath(callState.callId);
    sameTarget = (conversationId != null && callState.conversationId == conversationId) ||
        (peerUserId != null && callState.peerUserId == peerUserId);
  }
  if (targetPath == null) return false;
  if (sameTarget) {
    onNavigateCall(targetPath);
  } else {
    final path = targetPath;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(L10nKeys.resolve(L10nKeys.callBannerOtherCallActive, locale: locale)),
        action: SnackBarAction(
          label: L10nKeys.resolve(L10nKeys.callActionReturnToCall, locale: locale),
          onPressed: () => onNavigateCall(path),
        ),
      ),
    );
  }
  return true;
}
