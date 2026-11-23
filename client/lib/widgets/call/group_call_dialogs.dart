import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/invite_third_party_sheet.dart';
import 'package:chat_client/widgets/call/linux_portal_error_dialog.dart';
import 'package:chat_client/widgets/call/macos_tcc_preflight_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_source_dialog.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Opens the platform screen-share source selector dialog (`Windows`, `macOS`, `Linux X11`).
Future<void> showScreenShareSourcePickerDialog({
  required BuildContext context,
  required WidgetRef ref,
  required String locale,
  required VoidCallback onStarted,
}) async {
  final shareNotifier = ref.read(screenShareControllerProvider.notifier);
  await showDialog<void>(
    context: context,
    builder: (_) => Consumer(
      builder: (_, dialogRef, __) {
        final st = dialogRef.watch(screenShareControllerProvider);
        return ScreenShareSourceDialog(
          sources: st.sources,
          isLoading: st.isLoadingSources,
          locale: locale,
          onRefresh: () => unawaited(shareNotifier.refreshSources()),
          onStartShare: (source) {
            onStarted();
            unawaited(
              shareNotifier.startCapture(
                sourceId: source.sourceId,
                sourceTitle: source.title,
                dpiScalePercent: source.dpiScalePercent,
              ),
            );
          },
        );
      },
    ),
  );
}

/// Opens macOS TCC Screen Recording preflight guidance dialog (`Open Settings` + `Restart App`).
Future<void> showMacosTccGuidanceDialog({
  required BuildContext context,
  required WidgetRef ref,
  required String locale,
}) async {
  final shareNotifier = ref.read(screenShareControllerProvider.notifier);
  await showAdaptiveDialog<void>(
    context: context,
    builder: (_) => MacosTccPreflightDialog(
      locale: locale,
      onOpenSystemSettings: () => unawaited(shareNotifier.openSystemSettings()),
      onRestartApp: () => unawaited(shareNotifier.restartApp()),
    ),
  );
  shareNotifier.resetDialogStatus();
}

/// Opens Linux Wayland missing `xdg-desktop-portal` / PipeWire diagnostic dialog.
Future<void> showLinuxPortalMissingDialog({
  required BuildContext context,
  required WidgetRef ref,
  required ScreenShareUiState shareState,
  required String locale,
}) async {
  final shareNotifier = ref.read(screenShareControllerProvider.notifier);
  await showAdaptiveDialog<void>(
    context: context,
    builder: (_) => LinuxPortalErrorDialog(
      missingPackages: shareState.missingPortalPackages,
      installCommand: shareState.missingPortalCommand,
      locale: locale,
    ),
  );
  shareNotifier.resetDialogStatus();
}

/// Opens [InviteThirdPartySheet] to invite additional participants (`<= 16` total)
/// without ever triggering P2P upgrade/rollback inside an already-active SFU room (`BLK-G3-P3-03`).
Future<void> showGroupCallInviteSheet({
  required BuildContext context,
  required WidgetRef ref,
  required String conversationId,
  required List<InviteCandidateItem> candidates,
  required String locale,
}) async {
  final callState = ref.read(groupCallControllerProvider);
  final isActiveGroup = callState.phase == GroupCallPhase.active ||
      callState.phase == GroupCallPhase.reconnectingMedia;
  final baseCandidates = candidates.isNotEmpty
      ? candidates
      : await ref
          .read(callInviteCandidatesProvider.future)
          .catchError((Object _) => const <InviteCandidateItem>[]);
  if (!context.mounted) return;
  final localUserId = ref.read(authSessionProvider)?.user.id ?? '';
  final excluded = <String>{
    if (localUserId.isNotEmpty) localUserId,
    for (final p in callState.participants) p.userId,
  };
  final filteredCandidates = mergeInviteCandidates(
    baseCandidates: baseCandidates,
    excludedUserIds: excluded,
  );
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    builder: (sheetCtx) => InviteThirdPartySheet(
      candidates: filteredCandidates,
      currentParticipantCount: callState.participants.length,
      isActiveGroupCall: isActiveGroup,
      locale: locale,
      onConfirmInvite: (selectedIds) async {
        Navigator.of(sheetCtx).pop();
        final notifier = ref.read(groupCallControllerProvider.notifier);
        if (isActiveGroup) {
          await notifier.inviteToActiveGroupCall(
            conversationId: conversationId,
            inviteUserIds: selectedIds,
          );
          return;
        }
        if (callState.callId.isNotEmpty) {
          await notifier.upgradeFromP2p(
            p2pCallId: callState.callId,
            conversationId: conversationId,
            roomTitle: callState.roomTitle,
            inviteUserIds: selectedIds,
          );
        }
      },
    ),
  );
}

/// Opens [ReportAbuseDialog] scoped to a remote participant inside `GroupCallPage`.
Future<void> showGroupParticipantReportDialog({
  required BuildContext context,
  required WidgetRef ref,
  required String conversationId,
  required SfuParticipantView participant,
  required String locale,
}) async {
  await showAdaptiveDialog<void>(
    context: context,
    builder: (_) => ReportAbuseDialog(
      targetDisplayName: participant.displayName,
      locale: locale,
      onSubmitReport: (reason, details) async {
        final id = await ref.read(safetyControllerProvider.notifier).submitReport(
              reason: reason,
              targetUserId: participant.userId,
              conversationId: conversationId,
              details: details,
            );
        if (id != null) return null;
        return ref.read(safetyControllerProvider).errorMessage ??
            L10nKeys.resolve(L10nKeys.errorInternal, locale: locale);
      },
      onBlockUser: () =>
          ref.read(safetyControllerProvider.notifier).blockReportedUser(participant.userId),
    ),
  );
}
