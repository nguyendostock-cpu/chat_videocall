import 'dart:async';

import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/call_stage_colors.dart';
import 'package:chat_client/widgets/call/sfu_tile_context_menu.dart';
import 'package:flutter/material.dart';

/// Single participant tile in `SfuVideoGrid` supporting zero-copy `Texture`, `3.0dp` Active Speaker
/// ring + `Icons.graphic_eq`, per-stream `Audio-First` badge, `Viewport Pause`, and pin/report menus.
class SfuParticipantTile extends StatefulWidget {
  const SfuParticipantTile({
    required this.participant,
    required this.onTogglePin,
    this.onTogglePauseVideo,
    this.onReportParticipant,
    this.isDesktop = false,
    this.compact = false,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final SfuParticipantView participant;
  final VoidCallback onTogglePin;
  final VoidCallback? onTogglePauseVideo;
  final VoidCallback? onReportParticipant;
  final bool isDesktop;
  final bool compact;
  final String locale;

  @override
  State<SfuParticipantTile> createState() => _SfuParticipantTileState();
}

class _SfuParticipantTileState extends State<SfuParticipantTile> {
  bool _hovered = false;
  bool _focused = false;

  String _semanticLabel() {
    final p = widget.participant;
    return <String>[
      p.displayName,
      if (p.isActiveSpeaker)
        L10nKeys.resolve(L10nKeys.callGroupActiveSpeakerLabel, locale: widget.locale),
      L10nKeys.resolve(
        p.isMuted ? L10nKeys.callActionMute : L10nKeys.callActionUnmute,
        locale: widget.locale,
      ),
      if (p.isAudioFirst)
        L10nKeys.resolve(L10nKeys.callGroupStreamAudioFirst, locale: widget.locale)
      else if (p.isViewportPaused || p.manualVideoPaused)
        L10nKeys.resolve(L10nKeys.callGroupViewportPaused, locale: widget.locale),
    ].join(', ');
  }

  Future<void> _openContextMenu(Offset globalPosition) async {
    final choice = await showSfuTileContextMenu(
      context: context,
      globalPosition: globalPosition,
      participant: widget.participant,
      hasTogglePause: widget.onTogglePauseVideo != null,
      hasReport: widget.onReportParticipant != null,
      locale: widget.locale,
    );
    _dispatchMenuChoice(choice);
  }

  Future<void> _openMobileSheet() async {
    final choice = await showSfuTileActionSheet(
      context: context,
      participant: widget.participant,
      hasTogglePause: widget.onTogglePauseVideo != null,
      hasReport: widget.onReportParticipant != null,
      locale: widget.locale,
    );
    _dispatchMenuChoice(choice);
  }

  void _dispatchMenuChoice(String? choice) {
    switch (choice) {
      case 'pin':
        widget.onTogglePin();
      case 'pause':
        widget.onTogglePauseVideo?.call();
      case 'report':
        widget.onReportParticipant?.call();
      default:
        break;
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = CallStagePalette.of(context);
    final p = widget.participant;
    final borderColor = p.isActiveSpeaker
        ? palette.activeSpeakerRing
        : (_focused ? palette.focusRing : Theme.of(context).colorScheme.outlineVariant);
    final borderWidth = p.isActiveSpeaker ? 3.0 : (_focused ? 2.0 : 1.0);

    return Semantics(
      button: true,
      selected: p.isPinned,
      label: _semanticLabel(),
      child: FocusableActionDetector(
        onShowHoverHighlight: (val) => setState(() => _hovered = val),
        onShowFocusHighlight: (val) => setState(() => _focused = val),
        child: GestureDetector(
          onTap: widget.onTogglePin,
          onSecondaryTapUp: (details) => unawaited(_openContextMenu(details.globalPosition)),
          onLongPress: () => unawaited(_openMobileSheet()),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(12),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: palette.tileSurface,
                borderRadius: BorderRadius.circular(12),
                border: Border.all(color: borderColor, width: borderWidth),
              ),
              child: Stack(
                fit: StackFit.expand,
                children: <Widget>[
                  _buildVideoOrFallback(context, palette, p),
                  _buildTopBadges(context, palette, p),
                  _buildBottomBar(context, palette, p),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildVideoOrFallback(
    BuildContext context,
    CallStagePalette palette,
    SfuParticipantView p,
  ) {
    if (p.hasRenderableVideo) {
      return Texture(textureId: p.textureId!);
    }
    final colors = Theme.of(context).colorScheme;
    final isPaused = p.isViewportPaused || p.manualVideoPaused;
    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          CircleAvatar(
            radius: widget.compact ? 20 : 28,
            backgroundColor: colors.primaryContainer,
            child: Icon(
              isPaused ? Icons.pause_circle_outline : Icons.person,
              size: widget.compact ? 22 : 28,
              color: colors.onPrimaryContainer,
            ),
          ),
          if (isPaused && !widget.compact) ...<Widget>[
            const SizedBox(height: 6),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Text(
                L10nKeys.resolve(L10nKeys.callGroupViewportPaused, locale: widget.locale),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.labelSmall?.copyWith(color: palette.onScrim),
              ),
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildTopBadges(
    BuildContext context,
    CallStagePalette palette,
    SfuParticipantView p,
  ) {
    final minActionSize = widget.isDesktop ? 32.0 : 48.0;
    return Positioned(
      top: 6,
      left: 6,
      right: 6,
      child: Row(
        children: <Widget>[
          if (p.isAudioFirst)
            Flexible(
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: palette.warningContainer,
                  borderRadius: BorderRadius.circular(999),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Icon(Icons.network_check, size: 14, color: palette.onWarningContainer),
                      const SizedBox(width: 4),
                      Flexible(
                        child: Text(
                          L10nKeys.resolve(
                            L10nKeys.callGroupStreamAudioFirst,
                            locale: widget.locale,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context)
                              .textTheme
                              .labelSmall
                              ?.copyWith(color: palette.onWarningContainer),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          const Spacer(),
          if (p.isPinned)
            Padding(
              padding: const EdgeInsets.only(right: 4),
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: palette.tileScrim,
                  borderRadius: BorderRadius.circular(999),
                ),
                child: Padding(
                  padding: const EdgeInsets.all(4),
                  child: Icon(Icons.push_pin, size: 14, color: palette.onScrim),
                ),
              ),
            ),
          if (!widget.compact && (_hovered || !widget.isDesktop))
            SizedBox(
              width: minActionSize,
              height: minActionSize,
              child: PopupMenuButton<String>(
                tooltip: p.displayName,
                icon: Icon(Icons.more_vert, size: 18, color: palette.onScrim),
                onSelected: _dispatchMenuChoice,
                itemBuilder: (_) => buildSfuTileMenuItems(
                  participant: p,
                  hasTogglePause: widget.onTogglePauseVideo != null,
                  hasReport: widget.onReportParticipant != null,
                  locale: widget.locale,
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildBottomBar(
    BuildContext context,
    CallStagePalette palette,
    SfuParticipantView p,
  ) {
    return Positioned(
      left: 6,
      right: 6,
      bottom: 6,
      child: Align(
        alignment: Alignment.bottomLeft,
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: palette.tileScrim,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                if (p.isActiveSpeaker) ...<Widget>[
                  Icon(Icons.graphic_eq, size: 16, color: palette.activeSpeakerRing),
                  const SizedBox(width: 4),
                ] else if (p.isMuted) ...<Widget>[
                  Icon(Icons.mic_off, size: 14, color: palette.onScrim),
                  const SizedBox(width: 4),
                ],
                Flexible(
                  child: Tooltip(
                    message: p.displayName,
                    child: Text(
                      p.displayName,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style:
                          Theme.of(context).textTheme.labelSmall?.copyWith(color: palette.onScrim),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
