import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/features/settings/telemetry_transport_controller.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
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

    final semantic = AppSemanticColors.of(context);
    final gc = groupCallControllerProvider;
    final phase = ref.watch(gc.select((s) => s.phase));
    final participants = ref.watch(gc.select((s) => s.participants));
    ref
      ..watch(gc.select((s) => s.currentPage))
      ..watch(gc.select((s) => s.totalPages))
      ..watch(gc.select((s) => s.localControls))
      ..watch(gc.select((s) => s.activeScreenShare))
      ..watch(gc.select((s) => s.localSelfAudioFirst))
      ..watch(gc.select((s) => s.emptyRoomCountdownSecs))
      ..watch(gc.select((s) => s.bannerNoticeKey))
      ..watch(gc.select((s) => s.errorMessage))
      ..watch(gc.select((s) => s.upgradeFallbackNotice))
      ..watch(gc.select((s) => s.roomTitle))
      ..watch(gc.select((s) => s.connectedAtMs));
    final session = ref.read(gc);
    final shareStatus = ref.watch(screenShareControllerProvider.select((s) => s.status));
    final e2ee = ref.watch(e2eeControllerProvider(widget.conversationId));
    final transport = ref.watch(telemetryTransportControllerProvider.select((s) => s.transport));

    final width = MediaQuery.sizeOf(context).width;
    final isDesktop = isGroupCallDesktopWidth(width);
    final isExpanded = width >= kGroupCallExpandedBreakpoint;
    final notifier = ref.read(gc.notifier);
    final canMinimize = phase != GroupCallPhase.ended && phase != GroupCallPhase.kicked;

    return CallStageKeyboardShortcuts(
      onToggleMic: () => unawaited(notifier.toggleMic()),
      onToggleCamera: () => unawaited(notifier.toggleCamera()),
      onToggleShare: () => unawaited(_handleSharePressed()),
      onEscape: canMinimize ? _exitGroupCall : null,
      onPreviousPage: notifier.previousPage,
      onNextPage: notifier.nextPage,
      child: Scaffold(
        backgroundColor: semantic.callStageSurface,
        appBar: GroupCallAppBar(
          roomTitle: session.roomTitle,
          fallbackTitle: widget.roomTitle,
          participantCount: participants.length,
          isExpanded: isExpanded,
          locale: widget.locale,
          connectedAtMs: session.connectedAtMs,
          onMinimizePressed: canMinimize ? _exitGroupCall : null,
          e2eeSframeEnabled: e2ee.enabled || e2ee.sframeEnabled,
          transportStatus: transport,
          onTapSframe: () => unawaited(_openSafetyNumbers()),
          onToggleSidebar: () => setState(() => _showSidebar = !_showSidebar),
        ),
        body: Column(
          children: <Widget>[
            ..._buildBanners(session, shareStatus, e2ee, notifier),
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(child: _buildStageBody(semantic, session)),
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
                padding: EdgeInsets.symmetric(
                  horizontal: isDesktop ? AppSpacing.lg : AppSpacing.md,
                  vertical: AppSpacing.md,
                ),
                child: GroupCallControlsBar(
                  controls: session.localControls,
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

  Future<void> _openSafetyNumbers({String? peerUserId}) {
    return showSafetyNumberDialog(
      context: context,
      conversationId: widget.conversationId,
      peerUserId: peerUserId,
      locale: widget.locale,
    );
  }

  List<Widget> _buildBanners(
    GroupCallSessionState s,
    ScreenShareUiStatus shareStatus,
    ConversationE2eeState e2ee,
    GroupCallController notifier,
  ) {
    return <Widget>[
      if (e2ee.activeKeyChanges.isNotEmpty)
        E2eeKeyChangeBanner(
          notice: e2ee.activeKeyChanges.first,
          locale: widget.locale,
          onVerifySafetyNumber: () =>
              unawaited(_openSafetyNumbers(peerUserId: e2ee.activeKeyChanges.first.peerUserId)),
          onAcceptNewKey: () => unawaited(
            ref
                .read(e2eeControllerProvider(widget.conversationId).notifier)
                .acceptKeyChange(e2ee.activeKeyChanges.first.peerUserId),
          ),
        ),
      if (s.phase == GroupCallPhase.reconnectingMedia) ReconnectingSfuBanner(locale: widget.locale),
      if (s.localSelfAudioFirst) CallAudioFirstBanner(locale: widget.locale),
      if (shareStatus == ScreenShareUiStatus.awaitingOsPicker)
        WaylandWaitingBanner(locale: widget.locale),
      if (s.bannerNoticeKey != null && s.phase != GroupCallPhase.reconnectingMedia)
        GroupCallNoticeBanner(
          message: L10nKeys.resolve(s.bannerNoticeKey!, locale: widget.locale),
          locale: widget.locale,
          onDismiss: notifier.dismissBannerNotice,
        ),
      if (s.upgradeFallbackNotice != null)
        GroupCallNoticeBanner(
          message: s.upgradeFallbackNotice!,
          locale: widget.locale,
          onDismiss: notifier.clearUpgradeNotice,
        ),
    ];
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

  Widget _buildStageBody(AppSemanticColors semantic, GroupCallSessionState s) {
    final notifier = ref.read(groupCallControllerProvider.notifier);
    if (s.phase == GroupCallPhase.joining) {
      return AppEmptyState(
        customLeading: ProgressIndicatorTheme(
          data: ProgressIndicatorThemeData(color: semantic.onCallScrim),
          child: const AdaptiveLoadingIndicator(size: 32),
        ),
        title: L10nKeys.resolve(L10nKeys.callGroupJoining, locale: widget.locale),
        onDarkStage: true,
      );
    }
    if (s.phase == GroupCallPhase.ended && s.errorMessage != null) {
      return GroupCallCapacityOrErrorView(
        message: s.errorMessage!,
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
    if (s.participants.length <= 1 && s.activeScreenShare == null) {
      return GroupCallEmptyWaitingView(
        countdownSecs: s.emptyRoomCountdownSecs,
        locale: widget.locale,
        onInviteMore: _openInvite,
      );
    }
    final activeShare = s.activeScreenShare;
    if (activeShare != null && !_preferGridOverStage) {
      final speakers = s.participants.where((p) => p.isActiveSpeaker).toList();
      return ScreenShareStage(
        activeShare: activeShare,
        speakerStrip: speakers.isNotEmpty ? speakers : s.participants.take(4).toList(),
        locale: widget.locale,
        onSwitchToGrid: () => setState(() => _preferGridOverStage = true),
        onTogglePin: (uid) => unawaited(notifier.togglePinParticipant(uid)),
        onStopLocalShare: activeShare.isLocal
            ? () => unawaited(ref.read(screenShareControllerProvider.notifier).stopSharing())
            : null,
      );
    }
    return SfuVideoGrid(
      participants: s.participants,
      currentPage: s.currentPage,
      totalPages: s.totalPages,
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
