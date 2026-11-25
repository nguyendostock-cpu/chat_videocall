import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/call_stage_colors.dart';
import 'package:chat_client/widgets/call/sfu_participant_tile.dart';
import 'package:flutter/material.dart';

/// Crisp text screen-share viewer (`InteractiveViewer` 1.0x..4.0x + zero-copy `Texture`) paired
/// with an Active Speaker strip (`US-028`, `US-029`).
class ScreenShareStage extends StatefulWidget {
  const ScreenShareStage({
    required this.activeShare,
    required this.speakerStrip,
    required this.onSwitchToGrid,
    required this.onTogglePin,
    this.onStopLocalShare,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final ActiveScreenShareView activeShare;
  final List<SfuParticipantView> speakerStrip;
  final VoidCallback onSwitchToGrid;
  final ValueChanged<String> onTogglePin;
  final VoidCallback? onStopLocalShare;
  final String locale;

  @override
  State<ScreenShareStage> createState() => _ScreenShareStageState();
}

class _ScreenShareStageState extends State<ScreenShareStage> {
  final TransformationController _transformController = TransformationController();
  double _currentScale = 1.0;

  @override
  void dispose() {
    _transformController.dispose();
    super.dispose();
  }

  void _setScale(double target) {
    final clamped = target.clamp(1.0, 4.0);
    _transformController.value = Matrix4.diagonal3Values(clamped, clamped, 1.0);
    setState(() => _currentScale = clamped);
  }

  @override
  Widget build(BuildContext context) {
    final palette = CallStagePalette.of(context);
    final isDesktop = isGroupCallDesktopWidth(MediaQuery.sizeOf(context).width);
    final share = widget.activeShare;
    final topSpeakers = widget.speakerStrip.take(4).toList();

    return ColoredBox(
      color: palette.stageSurface,
      child: Column(
        children: <Widget>[
          _buildStageHeader(context, palette, share, isDesktop),
          if (share.isLocal) _buildLocalSharingBar(context, palette, share),
          Expanded(
            child: isDesktop
                ? Row(
                    children: <Widget>[
                      Expanded(flex: 3, child: _buildInteractiveViewer(palette, share)),
                      if (topSpeakers.isNotEmpty)
                        SizedBox(
                          width: 220,
                          child: _buildDesktopSpeakerColumn(topSpeakers),
                        ),
                    ],
                  )
                : Column(
                    children: <Widget>[
                      Expanded(child: _buildInteractiveViewer(palette, share)),
                      if (topSpeakers.isNotEmpty)
                        SizedBox(
                          height: 110,
                          child: _buildMobileSpeakerRow(topSpeakers),
                        ),
                    ],
                  ),
          ),
        ],
      ),
    );
  }

  Widget _buildStageHeader(
    BuildContext context,
    CallStagePalette palette,
    ActiveScreenShareView share,
    bool isDesktop,
  ) {
    final zoomPct = (_currentScale * 100).round();
    final minSize = isDesktop ? 32.0 : 48.0;

    return Semantics(
      liveRegion: true,
      label: '${share.sharerDisplayName}: ${share.sourceTitle}',
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        child: Row(
          children: <Widget>[
            Icon(Icons.screen_share, size: 18, color: palette.screenShareAccent),
            const SizedBox(width: 8),
            Expanded(
              child: Tooltip(
                message: '${share.sharerDisplayName} — ${share.sourceTitle}',
                child: Text(
                  '${share.sharerDisplayName}: ${share.sourceTitle}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.titleSmall?.copyWith(color: palette.onScrim),
                ),
              ),
            ),
            if (share.isDegradedLowFps) ...<Widget>[
              const SizedBox(width: 6),
              DecoratedBox(
                decoration: BoxDecoration(
                  color: palette.warningContainer,
                  borderRadius: BorderRadius.circular(4),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                  child: Text(
                    L10nKeys.resolve(L10nKeys.screenShareDegradedLowFps, locale: widget.locale),
                    style: Theme.of(context)
                        .textTheme
                        .labelSmall
                        ?.copyWith(color: palette.onWarningContainer),
                  ),
                ),
              ),
            ],
            const SizedBox(width: 8),
            Text(
              '$zoomPct%',
              style: Theme.of(context).textTheme.labelMedium?.copyWith(
                color: palette.onScrim,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minSize, minHeight: minSize),
              child: IconButton(
                onPressed: _currentScale > 1.0 ? () => _setScale(_currentScale - 0.5) : null,
                icon: Icon(Icons.zoom_out, color: palette.onScrim, size: 18),
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minSize, minHeight: minSize),
              child: IconButton(
                onPressed: _currentScale < 4.0 ? () => _setScale(_currentScale + 0.5) : null,
                icon: Icon(Icons.zoom_in, color: palette.onScrim, size: 18),
              ),
            ),
            TextButton(
              style: TextButton.styleFrom(foregroundColor: palette.onScrim),
              onPressed: () => _setScale(1.0),
              child: Text(L10nKeys.resolve(L10nKeys.screenShareZoomReset, locale: widget.locale)),
            ),
            TextButton.icon(
              style: TextButton.styleFrom(foregroundColor: palette.onScrim),
              onPressed: widget.onSwitchToGrid,
              icon: const Icon(Icons.grid_view, size: 16),
              label: Text(L10nKeys.resolve(L10nKeys.screenShareBackToGrid, locale: widget.locale)),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildLocalSharingBar(
    BuildContext context,
    CallStagePalette palette,
    ActiveScreenShareView share,
  ) {
    return ColoredBox(
      color: palette.screenShareAccent,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        child: Row(
          children: <Widget>[
            Expanded(
              child: Text(
                '${L10nKeys.resolve(L10nKeys.screenShareLocalSharingBanner, locale: widget.locale)}: '
                '${share.sourceTitle} (${share.dpiScalePercent}% DPI) • '
                '${share.fps} fps • ${share.bitrateKbps} kbps',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.labelMedium?.copyWith(
                  color: palette.onScreenShareAccent,
                  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
            ),
            if (widget.onStopLocalShare != null) ...<Widget>[
              const SizedBox(width: 8),
              FilledButton.tonal(
                onPressed: widget.onStopLocalShare,
                child: Text(
                  L10nKeys.resolve(L10nKeys.screenShareActionStop, locale: widget.locale),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _buildInteractiveViewer(CallStagePalette palette, ActiveScreenShareView share) {
    final texId = share.textureId;
    if (texId == null) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            const CircularProgressIndicator.adaptive(),
            const SizedBox(height: 12),
            Text(
              share.sourceTitle,
              style: Theme.of(context).textTheme.bodyMedium?.copyWith(color: palette.onScrim),
            ),
          ],
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.all(8),
      child: DecoratedBox(
        decoration: BoxDecoration(
          border: Border.all(color: palette.screenShareAccent, width: 2),
          borderRadius: BorderRadius.circular(8),
        ),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(6),
          child: InteractiveViewer(
            transformationController: _transformController,
            minScale: 1.0,
            maxScale: 4.0,
            onInteractionEnd: (_) {
              final next = _transformController.value.getMaxScaleOnAxis();
              if ((next - _currentScale).abs() > 0.01) {
                setState(() => _currentScale = next);
              }
            },
            child: Center(
              child: AspectRatio(
                aspectRatio: 16 / 9,
                child: Texture(textureId: texId),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildDesktopSpeakerColumn(List<SfuParticipantView> speakers) {
    return ListView.separated(
      padding: const EdgeInsets.all(8),
      itemCount: speakers.length,
      separatorBuilder: (_, __) => const SizedBox(height: 6),
      itemBuilder: (_, index) {
        final p = speakers[index];
        return SizedBox(
          height: 124,
          child: SfuParticipantTile(
            participant: p,
            isDesktop: true,
            compact: true,
            locale: widget.locale,
            onTogglePin: () => widget.onTogglePin(p.userId),
          ),
        );
      },
    );
  }

  Widget _buildMobileSpeakerRow(List<SfuParticipantView> speakers) {
    return ListView.separated(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
      scrollDirection: Axis.horizontal,
      itemCount: speakers.length,
      separatorBuilder: (_, __) => const SizedBox(width: 6),
      itemBuilder: (_, index) {
        final p = speakers[index];
        return SizedBox(
          width: 140,
          child: SfuParticipantTile(
            participant: p,
            compact: true,
            locale: widget.locale,
            onTogglePin: () => widget.onTogglePin(p.userId),
          ),
        );
      },
    );
  }
}
