import 'dart:async';
import 'dart:math' as math;

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Live tabular `MM:SS` / `HH:MM:SS` duration counter driven by a 1-second timer.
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
    if (oldWidget.connectedAtMs != widget.connectedAtMs) _resetAndStart();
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
      setState(() => _elapsedSeconds = math.max(_elapsedSeconds + 1, _computeWallSeconds()));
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
class ActiveCallReturnBar extends StatelessWidget {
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

  String _resolveCleanTitle() {
    final trimmed = peerOrRoomTitle.trim();
    if (trimmed.isNotEmpty && trimmed != 'Người dùng' && !looksLikeRawUuid(trimmed)) {
      return trimmed;
    }
    if (locale == L10nKeys.localeEn) return isGroup ? 'Group call' : 'Call';
    return isGroup ? 'Cuộc gọi nhóm' : 'Cuộc gọi';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final semantic = AppSemanticColors.of(context);
    final bgColor = semantic.callReturnBarSurface;
    final fgColor = semantic.onCallReturnBar;
    final target = AppBreakpoints.sizeClassOf(context) == WindowSizeClass.compact ? 44.0 : 36.0;
    final cleanTitle = _resolveCleanTitle();
    final tapHint = L10nKeys.resolve(L10nKeys.callBannerTapToReturn, locale: locale);
    final mediaIcon = isGroup
        ? Icons.groups_rounded
        : (mediaKind == CallMediaKind.video ? Icons.videocam_rounded : Icons.call_rounded);

    return Material(
      color: bgColor,
      elevation: 2,
      child: SafeArea(
        bottom: false,
        child: Semantics(
          container: true,
          label: '$cleanTitle. $tapHint',
          child: InkWell(
            onTap: onTapBar,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppSpacing.md,
                vertical: AppSpacing.sm,
              ),
              child: Row(
                children: <Widget>[
                  SizedBox(
                    width: 8,
                    height: 8,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: AppSemanticColors.dark.activeSpeakerRing,
                        shape: BoxShape.circle,
                        border: Border.all(color: fgColor.withValues(alpha: 0.85)),
                      ),
                    ),
                  ),
                  const SizedBox(width: AppSpacing.sm),
                  Stack(
                    clipBehavior: Clip.none,
                    children: <Widget>[
                      AppAvatar(
                        displayName: cleanTitle,
                        seedId: seedId ?? cleanTitle,
                        radius: 16,
                        isGroup: isGroup,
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
                  Expanded(child: _buildTitleColumn(theme, cleanTitle, tapHint, fgColor)),
                  const SizedBox(width: AppSpacing.xs),
                  ..._buildTrailingActions(semantic, fgColor, target),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTitleColumn(ThemeData theme, String cleanTitle, String tapHint, Color fgColor) {
    final subtitle = subtitleText?.trim() ?? '';
    return Column(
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
            if (connectedAtMs != null)
              CallLiveDurationText(
                connectedAtMs: connectedAtMs!,
                prefix: ' · ',
                style: theme.textTheme.labelMedium?.copyWith(
                  color: fgColor,
                  fontWeight: FontWeight.w600,
                ),
              )
            else if (subtitle.isNotEmpty)
              Flexible(
                child: Text(
                  ' · $subtitle',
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
          style: theme.textTheme.labelSmall?.copyWith(color: fgColor.withValues(alpha: 0.88)),
        ),
      ],
    );
  }

  List<Widget> _buildTrailingActions(AppSemanticColors semantic, Color fgColor, double target) {
    final subtleBg = fgColor.withValues(alpha: 0.2);
    if (isIncomingRinging) {
      return <Widget>[
        if (onAcceptAudio != null)
          _actionButton(
            Icons.call,
            L10nKeys.callActionAcceptAudio,
            subtleBg,
            fgColor,
            target,
            onAcceptAudio!,
          ),
        if (mediaKind == CallMediaKind.video && onAcceptVideo != null) ...<Widget>[
          const SizedBox(width: AppSpacing.xs),
          _actionButton(
            Icons.videocam,
            L10nKeys.callActionAcceptVideo,
            subtleBg,
            fgColor,
            target,
            onAcceptVideo!,
          ),
        ],
        const SizedBox(width: AppSpacing.xs),
        _actionButton(
          Icons.call_end,
          L10nKeys.callActionDecline,
          semantic.callDangerSurface,
          semantic.onCallDanger,
          target,
          onDecline ?? onEndCall,
        ),
      ];
    }

    return <Widget>[
      if (onToggleMic != null)
        _actionButton(
          micMuted ? Icons.mic_off : Icons.mic,
          micMuted ? L10nKeys.callActionUnmute : L10nKeys.callActionMute,
          micMuted ? semantic.callControlActiveSurface : subtleBg,
          micMuted ? semantic.onCallControlActive : fgColor,
          target,
          onToggleMic!,
        ),
      const SizedBox(width: AppSpacing.xs),
      _actionButton(
        Icons.call_end,
        L10nKeys.callActionHangup,
        semantic.callDangerSurface,
        semantic.onCallDanger,
        target,
        onEndCall,
      ),
    ];
  }

  Widget _actionButton(
    IconData icon,
    String tooltipKey,
    Color bg,
    Color fg,
    double minSize,
    VoidCallback onPressed,
  ) {
    return IconButton(
      tooltip: L10nKeys.resolve(tooltipKey, locale: locale),
      onPressed: onPressed,
      constraints: BoxConstraints(minWidth: minSize, minHeight: minSize),
      style: IconButton.styleFrom(
        backgroundColor: bg,
        foregroundColor: fg,
        minimumSize: Size.square(minSize),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        shape: const CircleBorder(),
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
