import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/features/settings/telemetry_transport_controller.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/widgets/call/call_banners.dart';
import 'package:chat_client/widgets/call/call_controls_bar.dart';
import 'package:chat_client/widgets/call/call_stage_colors.dart';
import 'package:chat_client/widgets/call/group_call_controls_bar.dart';
import 'package:chat_client/widgets/call/group_call_dialogs.dart';
import 'package:chat_client/widgets/call/group_call_stage_views.dart';
import 'package:chat_client/widgets/call/screen_share_stage.dart';
import 'package:chat_client/widgets/call/sfu_video_grid.dart';
import 'package:chat_client/widgets/e2ee/e2ee_key_change_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

/// Full SFU Group Call (`3..=16`) & Screen Share (`5 OS`) stage page (`US-025`..`US-029`, `UI-D1`).
class GroupCallPage extends ConsumerStatefulWidget {
  const GroupCallPage({
    required this.conversationId,
    this.roomTitle = '',
    this.inviteCandidates = const <InviteCandidateItem>[],
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String conversationId;
  final String roomTitle;
  final List<InviteCandidateItem> inviteCandidates;
  final String locale;

  @override
  ConsumerState<GroupCallPage> createState() => _GroupCallPageState();
}

class _GroupCallPageState extends ConsumerState<GroupCallPage> with WidgetsBindingObserver {
  bool _preferGridOverStage = false;
  bool _showSidebar = true;
  bool _kickedNavigated = false;
  double? _lastBreakpointWidth;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final width = MediaQuery.sizeOf(context).width;
    if (_lastBreakpointWidth == null ||
        isGroupCallDesktopWidth(_lastBreakpointWidth!) != isGroupCallDesktopWidth(width)) {
      _lastBreakpointWidth = width;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        final profile =
            isGroupCallDesktopWidth(width) ? SfuViewportProfile.desktop : SfuViewportProfile.mobile;
        ref.read(groupCallControllerProvider.notifier).setViewportProfile(profile);
      });
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final minimized = state == AppLifecycleState.paused ||
        state == AppLifecycleState.hidden ||
        state == AppLifecycleState.inactive;
    ref.read(groupCallControllerProvider.notifier).setAppMinimized(minimized);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  Future<void> _handleSharePressed() async {
    final shareState = ref.read(screenShareControllerProvider);
    final shareNotifier = ref.read(screenShareControllerProvider.notifier);
    if (shareState.isSharing) {
      await shareNotifier.stopSharing();
      return;
    }
    final status = await shareNotifier.beginScreenShareFlow();
    if (!mounted) return;
    if (status == ScreenShareUiStatus.preflightBlockedMacos ||
        status == ScreenShareUiStatus.portalMissingLinux ||
        status == ScreenShareUiStatus.awaitingOsPicker ||
        status == ScreenShareUiStatus.active) {
      return;
    }
    await showScreenShareSourcePickerDialog(
      context: context,
      ref: ref,
      locale: widget.locale,
      onStarted: () => setState(() => _preferGridOverStage = false),
    );
  }

  void _exitGroupCall() {
    final router = GoRouter.maybeOf(context);
    if (router != null) {
      router.canPop() ? router.pop() : router.go(AppRoutes.home);
      return;
    }
    unawaited(Navigator.of(context).maybePop());
  }

  void _listenControllerEvents() {
    ref.listen<GroupCallPhase>(groupCallControllerProvider.select((s) => s.phase), (prev, next) {
      if (next == GroupCallPhase.kicked && !_kickedNavigated) {
        _kickedNavigated = true;
        final msg = L10nKeys.resolve(L10nKeys.callGroupPeerKickedNotice, locale: widget.locale);
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
        _exitGroupCall();
      }
    });
    ref.listen<ScreenShareUiState>(screenShareControllerProvider, (prev, next) {
      if (prev?.status != next.status) {
        if (next.status == ScreenShareUiStatus.preflightBlockedMacos) {
          unawaited(showMacosTccGuidanceDialog(context: context, ref: ref, locale: widget.locale));
        } else if (next.status == ScreenShareUiStatus.portalMissingLinux) {
          unawaited(
            showLinuxPortalMissingDialog(
              context: context,
              ref: ref,
              shareState: next,
              locale: widget.locale,
            ),
          );
        }
      }
      if (next.noticeKey != null && next.noticeKey != prev?.noticeKey) {
        final msg = L10nKeys.resolve(next.noticeKey!, locale: widget.locale);
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    _listenControllerEvents();

    final phase = ref.watch(groupCallControllerProvider.select((s) => s.phase));
    final participants = ref.watch(groupCallControllerProvider.select((s) => s.participants));
    final currentPage = ref.watch(groupCallControllerProvider.select((s) => s.currentPage));
    final totalPages = ref.watch(groupCallControllerProvider.select((s) => s.totalPages));
    final localControls = ref.watch(groupCallControllerProvider.select((s) => s.localControls));
    final activeShare = ref.watch(groupCallControllerProvider.select((s) => s.activeScreenShare));
    final localSelfAudioFirst = ref.watch(
      groupCallControllerProvider.select((s) => s.localSelfAudioFirst),
    );
    final emptyCountdown = ref.watch(
      groupCallControllerProvider.select((s) => s.emptyRoomCountdownSecs),
    );
    final bannerNoticeKey = ref.watch(groupCallControllerProvider.select((s) => s.bannerNoticeKey));
    final errorMessage = ref.watch(groupCallControllerProvider.select((s) => s.errorMessage));
    final upgradeNotice = ref.watch(
      groupCallControllerProvider.select((s) => s.upgradeFallbackNotice),
    );
    final roomTitle = ref.watch(groupCallControllerProvider.select((s) => s.roomTitle));
    final connectedAtMs = ref.watch(groupCallControllerProvider.select((s) => s.connectedAtMs));
    final shareStatus = ref.watch(screenShareControllerProvider.select((s) => s.status));
    final e2ee = ref.watch(e2eeControllerProvider(widget.conversationId));
    final transportStatus = ref.watch(
      telemetryTransportControllerProvider.select((s) => s.transport),
    );

    final width = MediaQuery.sizeOf(context).width;
    final isDesktop = isGroupCallDesktopWidth(width);
    final isExpanded = width >= kGroupCallExpandedBreakpoint;
    final notifier = ref.read(groupCallControllerProvider.notifier);
    final canMinimize = phase != GroupCallPhase.ended && phase != GroupCallPhase.kicked;

    return CallStageKeyboardShortcuts(
      onToggleMic: () => unawaited(notifier.toggleMic()),
      onToggleCamera: () => unawaited(notifier.toggleCamera()),
      onToggleShare: () => unawaited(_handleSharePressed()),
      onEscape: canMinimize ? _exitGroupCall : null,
      onPreviousPage: notifier.previousPage,
      onNextPage: notifier.nextPage,
      child: Scaffold(
        appBar: GroupCallAppBar(
          roomTitle: roomTitle,
          fallbackTitle: widget.roomTitle,
          participantCount: participants.length,
          isExpanded: isExpanded,
          locale: widget.locale,
          connectedAtMs: connectedAtMs,
          onMinimizePressed: canMinimize ? _exitGroupCall : null,
          e2eeSframeEnabled: e2ee.enabled || e2ee.sframeEnabled,
          transportStatus: transportStatus,
          onTapSframe: () => unawaited(
            showSafetyNumberDialog(
              context: context,
              conversationId: widget.conversationId,
              locale: widget.locale,
            ),
          ),
          onToggleSidebar: () => setState(() => _showSidebar = !_showSidebar),
        ),
        body: Column(
          children: <Widget>[
            if (e2ee.activeKeyChanges.isNotEmpty)
              E2eeKeyChangeBanner(
                notice: e2ee.activeKeyChanges.first,
                locale: widget.locale,
                onVerifySafetyNumber: () => unawaited(
                  showSafetyNumberDialog(
                    context: context,
                    conversationId: widget.conversationId,
                    peerUserId: e2ee.activeKeyChanges.first.peerUserId,
                    locale: widget.locale,
                  ),
                ),
                onAcceptNewKey: () => unawaited(
                  ref
                      .read(e2eeControllerProvider(widget.conversationId).notifier)
                      .acceptKeyChange(e2ee.activeKeyChanges.first.peerUserId),
                ),
              ),
            if (phase == GroupCallPhase.reconnectingMedia)
              ReconnectingSfuBanner(locale: widget.locale),
            if (localSelfAudioFirst)
              Semantics(liveRegion: true, child: CallAudioFirstBanner(locale: widget.locale)),
            if (shareStatus == ScreenShareUiStatus.awaitingOsPicker)
              WaylandWaitingBanner(locale: widget.locale),
            if (bannerNoticeKey != null && phase != GroupCallPhase.reconnectingMedia)
              GroupCallNoticeBanner(
                message: L10nKeys.resolve(bannerNoticeKey, locale: widget.locale),
                onDismiss: notifier.dismissBannerNotice,
              ),
            if (upgradeNotice != null)
              GroupCallNoticeBanner(message: upgradeNotice, onDismiss: notifier.clearUpgradeNotice),
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: _buildStageBody(
                      phase: phase,
                      participants: participants,
                      currentPage: currentPage,
                      totalPages: totalPages,
                      activeShare: activeShare,
                      emptyCountdown: emptyCountdown,
                      errorMessage: errorMessage,
                    ),
                  ),
                  if (isExpanded && _showSidebar && phase == GroupCallPhase.active)
                    GroupCallParticipantSidebar(
                      participants: participants,
                      locale: widget.locale,
                      onInviteMore: _openInvite,
                    ),
                ],
              ),
            ),
            SafeArea(
              top: false,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                child: GroupCallControlsBar(
                  controls: localControls,
                  isDesktop: isDesktop,
                  locale: widget.locale,
                  onToggleMic: () => unawaited(notifier.toggleMic()),
                  onToggleCamera: () => unawaited(notifier.toggleCamera()),
                  onFlipCamera: () => unawaited(notifier.flipCamera()),
                  onCycleAudioRoute: () => unawaited(notifier.cycleAudioRoute()),
                  onToggleScreenShare: () => unawaited(_handleSharePressed()),
                  onInviteMore: _openInvite,
                  onLeave: () async {
                    await notifier.leaveCall();
                    if (context.mounted) _exitGroupCall();
                  },
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  void _openInvite() {
    unawaited(
      showGroupCallInviteSheet(
        context: context,
        ref: ref,
        conversationId: widget.conversationId,
        candidates: widget.inviteCandidates,
        locale: widget.locale,
      ),
    );
  }

  Widget _buildStageBody({
    required GroupCallPhase phase,
    required List<SfuParticipantView> participants,
    required int currentPage,
    required int totalPages,
    required ActiveScreenShareView? activeShare,
    required int? emptyCountdown,
    required String? errorMessage,
  }) {
    final notifier = ref.read(groupCallControllerProvider.notifier);
    if (phase == GroupCallPhase.joining) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            const CircularProgressIndicator.adaptive(),
            const SizedBox(height: 12),
            Text(L10nKeys.resolve(L10nKeys.callGroupJoining, locale: widget.locale)),
          ],
        ),
      );
    }
    if (phase == GroupCallPhase.ended && errorMessage != null) {
      return GroupCallCapacityOrErrorView(
        message: errorMessage,
        locale: widget.locale,
        onRetry: () => unawaited(
          notifier.joinOrStartGroupCall(
            conversationId: widget.conversationId,
            roomTitle: widget.roomTitle,
          ),
        ),
        onBackToChat: _exitGroupCall,
      );
    }
    if (participants.length <= 1 && activeShare == null) {
      return GroupCallEmptyWaitingView(
        countdownSecs: emptyCountdown,
        locale: widget.locale,
        onInviteMore: _openInvite,
      );
    }
    if (activeShare != null && !_preferGridOverStage) {
      final speakers = participants.where((p) => p.isActiveSpeaker).toList();
      final strip = speakers.isNotEmpty ? speakers : participants.take(4).toList();
      return ScreenShareStage(
        activeShare: activeShare,
        speakerStrip: strip,
        locale: widget.locale,
        onSwitchToGrid: () => setState(() => _preferGridOverStage = true),
        onTogglePin: (uid) => unawaited(notifier.togglePinParticipant(uid)),
        onStopLocalShare: activeShare.isLocal
            ? () => unawaited(ref.read(screenShareControllerProvider.notifier).stopSharing())
            : null,
      );
    }
    return SfuVideoGrid(
      participants: participants,
      currentPage: currentPage,
      totalPages: totalPages,
      locale: widget.locale,
      onPageChanged: notifier.setPage,
      onTogglePin: (uid) => unawaited(notifier.togglePinParticipant(uid)),
      onTogglePauseVideo: (uid) => unawaited(notifier.toggleParticipantVideoPaused(uid)),
      onReportParticipant: (p) => unawaited(
        showGroupParticipantReportDialog(
          context: context,
          ref: ref,
          conversationId: widget.conversationId,
          participant: p,
          locale: widget.locale,
        ),
      ),
    );
  }
}
