import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/call_stage_colors.dart';
import 'package:chat_client/widgets/call/sfu_participant_tile.dart';
import 'package:flutter/material.dart';

/// Paginated SFU Video Grid rendering `4` tiles/page on Mobile (`< 720px`) and `9` tiles/page
/// on Desktop (`>= 720px`) without `BackdropFilter` (`US-025`, `US-027`, `UI-D1`).
class SfuVideoGrid extends StatelessWidget {
  const SfuVideoGrid({
    required this.participants,
    required this.currentPage,
    required this.totalPages,
    required this.onPageChanged,
    required this.onTogglePin,
    this.onTogglePauseVideo,
    this.onReportParticipant,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final List<SfuParticipantView> participants;
  final int currentPage;
  final int totalPages;
  final ValueChanged<int> onPageChanged;
  final ValueChanged<String> onTogglePin;
  final ValueChanged<String>? onTogglePauseVideo;
  final ValueChanged<SfuParticipantView>? onReportParticipant;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final palette = CallStagePalette.of(context);
    final viewportWidth = MediaQuery.sizeOf(context).width;
    final isDesktop = isGroupCallDesktopWidth(viewportWidth);
    final profile = isDesktop ? SfuViewportProfile.desktop : SfuViewportProfile.mobile;
    final pageSize = profile.maxVisibleTiles;
    final effectivePages =
        participants.isEmpty ? 1 : ((participants.length + pageSize - 1) ~/ pageSize);
    final safePage = currentPage.clamp(0, effectivePages - 1);
    final start = safePage * pageSize;
    final end = (start + pageSize).clamp(start, participants.length);
    final visibleTiles = participants.sublist(start, end);
    final crossAxisCount = isDesktop ? 3 : 2;
    final minHitTarget = isDesktop ? 32.0 : 48.0;

    return ColoredBox(
      color: palette.stageSurface,
      child: Column(
        children: <Widget>[
          Expanded(
            child: LayoutBuilder(
              builder: (context, constraints) {
                final rows = isDesktop
                    ? (visibleTiles.length <= 3 ? 1 : (visibleTiles.length <= 6 ? 2 : 3))
                    : (visibleTiles.length <= 2 ? 1 : 2);
                final effectiveCols = visibleTiles.length == 1 ? 1 : crossAxisCount;
                final cellWidth =
                    ((constraints.maxWidth - 16 - (effectiveCols - 1) * 6) / effectiveCols)
                        .clamp(80.0, 2000.0);
                final cellHeight =
                    ((constraints.maxHeight - 16 - (rows - 1) * 6) / rows).clamp(72.0, 2000.0);
                final aspectRatio = (cellWidth / cellHeight).clamp(0.6, 2.4);

                return GridView.builder(
                  padding: const EdgeInsets.all(8),
                  physics: const NeverScrollableScrollPhysics(),
                  gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                    crossAxisCount: effectiveCols,
                    crossAxisSpacing: 6,
                    mainAxisSpacing: 6,
                    childAspectRatio: aspectRatio,
                  ),
                  itemCount: visibleTiles.length,
                  itemBuilder: (_, index) {
                    final participant = visibleTiles[index];
                    return SfuParticipantTile(
                      key: ValueKey<String>('sfu-tile-${participant.userId}'),
                      participant: participant,
                      isDesktop: isDesktop,
                      locale: locale,
                      onTogglePin: () => onTogglePin(participant.userId),
                      onTogglePauseVideo: onTogglePauseVideo == null
                          ? null
                          : () => onTogglePauseVideo!(participant.userId),
                      onReportParticipant: onReportParticipant == null
                          ? null
                          : () => onReportParticipant!(participant),
                    );
                  },
                );
              },
            ),
          ),
          if (effectivePages > 1)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: <Widget>[
                  Semantics(
                    button: true,
                    enabled: safePage > 0,
                    label: '${L10nKeys.resolve(L10nKeys.callGroupPreviousPage, locale: locale)} '
                        '(${safePage + 1}/$effectivePages)',
                    child: ConstrainedBox(
                      constraints: BoxConstraints(
                        minWidth: minHitTarget,
                        minHeight: minHitTarget,
                      ),
                      child: IconButton(
                        onPressed: safePage > 0 ? () => onPageChanged(safePage - 1) : null,
                        icon: Icon(Icons.chevron_left, color: palette.onScrim),
                        tooltip: L10nKeys.resolve(L10nKeys.callGroupPreviousPage, locale: locale),
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Text(
                    '${safePage + 1} / $effectivePages',
                    style: Theme.of(context).textTheme.labelMedium?.copyWith(
                      color: palette.onScrim,
                      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                    ),
                  ),
                  const SizedBox(width: 8),
                  Semantics(
                    button: true,
                    enabled: safePage < effectivePages - 1,
                    label: '${L10nKeys.resolve(L10nKeys.callGroupNextPage, locale: locale)} '
                        '(${safePage + 1}/$effectivePages)',
                    child: ConstrainedBox(
                      constraints: BoxConstraints(
                        minWidth: minHitTarget,
                        minHeight: minHitTarget,
                      ),
                      child: IconButton(
                        onPressed: safePage < effectivePages - 1
                            ? () => onPageChanged(safePage + 1)
                            : null,
                        icon: Icon(Icons.chevron_right, color: palette.onScrim),
                        tooltip: L10nKeys.resolve(L10nKeys.callGroupNextPage, locale: locale),
                      ),
                    ),
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}
