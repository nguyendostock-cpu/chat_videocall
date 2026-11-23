import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Builds localized popup menu entries for an SFU participant tile (`US-025`, `UI-D1`).
List<PopupMenuEntry<String>> buildSfuTileMenuItems({
  required SfuParticipantView participant,
  required bool hasTogglePause,
  required bool hasReport,
  required String locale,
}) {
  return <PopupMenuEntry<String>>[
    PopupMenuItem<String>(
      value: 'pin',
      child: Text(
        L10nKeys.resolve(
          participant.isPinned ? L10nKeys.callGroupUnpinTile : L10nKeys.callGroupPinTile,
          locale: locale,
        ),
      ),
    ),
    if (!participant.isLocal && hasTogglePause)
      PopupMenuItem<String>(
        value: 'pause',
        child: Text(
          L10nKeys.resolve(
            participant.manualVideoPaused
                ? L10nKeys.callGroupResumeVideo
                : L10nKeys.callGroupPauseVideo,
            locale: locale,
          ),
        ),
      ),
    if (!participant.isLocal && hasReport)
      PopupMenuItem<String>(
        value: 'report',
        child: Text(L10nKeys.resolve(L10nKeys.callGroupReportParticipant, locale: locale)),
      ),
  ];
}

/// Shows a Desktop right-click context menu for an SFU participant tile.
Future<String?> showSfuTileContextMenu({
  required BuildContext context,
  required Offset globalPosition,
  required SfuParticipantView participant,
  required bool hasTogglePause,
  required bool hasReport,
  required String locale,
}) {
  return showMenu<String>(
    context: context,
    position: RelativeRect.fromLTRB(
      globalPosition.dx,
      globalPosition.dy,
      globalPosition.dx,
      globalPosition.dy,
    ),
    items: buildSfuTileMenuItems(
      participant: participant,
      hasTogglePause: hasTogglePause,
      hasReport: hasReport,
      locale: locale,
    ),
  );
}

/// Shows a Mobile touch-accessible bottom sheet for an SFU participant tile (`>= 48dp` targets).
Future<String?> showSfuTileActionSheet({
  required BuildContext context,
  required SfuParticipantView participant,
  required bool hasTogglePause,
  required bool hasReport,
  required String locale,
}) {
  return showModalBottomSheet<String>(
    context: context,
    builder: (sheetCtx) => SafeArea(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          ListTile(
            minTileHeight: 48,
            leading: Icon(participant.isPinned ? Icons.push_pin_outlined : Icons.push_pin),
            title: Text(
              L10nKeys.resolve(
                participant.isPinned ? L10nKeys.callGroupUnpinTile : L10nKeys.callGroupPinTile,
                locale: locale,
              ),
            ),
            onTap: () => Navigator.of(sheetCtx).pop('pin'),
          ),
          if (!participant.isLocal && hasTogglePause)
            ListTile(
              minTileHeight: 48,
              leading: Icon(
                participant.manualVideoPaused
                    ? Icons.play_circle_outline
                    : Icons.pause_circle_outline,
              ),
              title: Text(
                L10nKeys.resolve(
                  participant.manualVideoPaused
                      ? L10nKeys.callGroupResumeVideo
                      : L10nKeys.callGroupPauseVideo,
                  locale: locale,
                ),
              ),
              onTap: () => Navigator.of(sheetCtx).pop('pause'),
            ),
          if (!participant.isLocal && hasReport)
            ListTile(
              minTileHeight: 48,
              leading: const Icon(Icons.flag_outlined),
              title: Text(
                L10nKeys.resolve(L10nKeys.callGroupReportParticipant, locale: locale),
              ),
              onTap: () => Navigator.of(sheetCtx).pop('report'),
            ),
        ],
      ),
    ),
  );
}
