import 'dart:async';
import 'dart:math' as math;

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/call/call_banners.dart';
import 'package:chat_client/widgets/call/call_controls_bar.dart';
import 'package:chat_client/widgets/call/call_video_surface.dart';
import 'package:chat_client/widgets/call/invite_third_party_sheet.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

const Duration _kAutoCloseDelay = Duration(milliseconds: 1500);
const String _kFallbackCallPeerName = 'Cuộc gọi';

/// Full-screen 1-1 Audio/Video Call page (`US-017`..`US-020`).
class CallPage extends ConsumerStatefulWidget {
  const CallPage({required this.callId, this.locale = L10nKeys.localeVi, super.key});

  final String callId;
  final String locale;

  @override
  ConsumerState<CallPage> createState() => _CallPageState();
}

class _CallPageState extends ConsumerState<CallPage> {
  String _cachedPeerName = '';
  String _cachedConversationId = '';
  String _cachedPeerUserId = '';
  CallMediaKind _cachedMediaKind = CallMediaKind.audio;
  int? _cachedConnectedAtMs;
  int? _cachedEndedAtMs;
  String? _cachedEndReason;
  Timer? _durationTimer;
  Timer? _autoCloseTimer;
  int _elapsedSeconds = 0;
  bool _isClosing = false;
  bool _isAutoClosing = false;

  @override
  void initState() {
    super.initState();
    final initial = ref.read(callControllerProvider);
    _syncSessionCache(initial);
    _syncDurationTimer(initial);
  }

  @override
  void dispose() {
    _durationTimer?.cancel();
    _autoCloseTimer?.cancel();
    super.dispose();
  }

  String _tr(String key) => L10nKeys.resolve(key, locale: widget.locale);
  bool _isLivePhase(CallUiPhase p) => p != CallUiPhase.idle && p != CallUiPhase.ended;
  bool _isConnectedPhase(CallUiPhase p) => p == CallUiPhase.active || p == CallUiPhase.reconnecting;

  void _syncSessionCache(CallSessionView s) {
    if (s.conversationId.isNotEmpty) _cachedConversationId = s.conversationId;
    if (s.peerUserId.isNotEmpty) _cachedPeerUserId = s.peerUserId;
    if (s.phase != CallUiPhase.idle) _cachedMediaKind = s.mediaKind;
    if (s.connectedAtMs != null) _cachedConnectedAtMs = s.connectedAtMs;
    if (s.endedAtMs != null) _cachedEndedAtMs = s.endedAtMs;
    if (s.endReason != null && s.endReason!.isNotEmpty) _cachedEndReason = s.endReason;
    final cleanName = _pickCleanPeerName(s);
    if (cleanName != null) _cachedPeerName = cleanName;
  }

  String? _pickCleanPeerName(CallSessionView s, {bool watch = false}) {
    final trimmed = s.peerDisplayName.trim();
    if (trimmed.isNotEmpty && trimmed != 'Người dùng' && !looksLikeRawUuid(trimmed)) {
      return trimmed;
    }
    final convId = s.conversationId.isNotEmpty ? s.conversationId : _cachedConversationId;
    if (convId.isEmpty || !ref.exists(conversationListProvider)) return null;
    final list = watch ? ref.watch(conversationListProvider) : ref.read(conversationListProvider);
    final title = list.asData?.value.where((c) => c.id == convId).firstOrNull?.title.trim() ?? '';
    return title.isNotEmpty && !looksLikeRawUuid(title) ? title : null;
  }

  String _resolvePeerName(CallSessionView s) {
    final direct = _pickCleanPeerName(s, watch: true);
    if (direct != null) return direct;
    return (_cachedPeerName.isNotEmpty && !looksLikeRawUuid(_cachedPeerName))
        ? _cachedPeerName
        : _kFallbackCallPeerName;
  }

  void _syncDurationTimer(CallSessionView s) {
    if (!_isConnectedPhase(s.phase)) {
      _durationTimer?.cancel();
      _durationTimer = null;
      return;
    }
    if (_durationTimer != null) return;
    final connectedAt = s.connectedAtMs ?? _cachedConnectedAtMs;
    if (connectedAt != null) {
      final wallSecs = (DateTime.now().millisecondsSinceEpoch - connectedAt) ~/ 1000;
      _elapsedSeconds = math.max(_elapsedSeconds, math.max(0, wallSecs));
    }
    _durationTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (!mounted) return;
      final wallSecs = _cachedConnectedAtMs != null
          ? (DateTime.now().millisecondsSinceEpoch - _cachedConnectedAtMs!) ~/ 1000
          : 0;
      setState(() => _elapsedSeconds = math.max(_elapsedSeconds + 1, wallSecs));
    });
  }

  void _startAutoCloseTimer() {
    _autoCloseTimer?.cancel();
    if (_isClosing) return;
    setState(() => _isAutoClosing = true);
    _autoCloseTimer = Timer(_kAutoCloseDelay, () {
      if (mounted && !_isClosing) _closeCallPage();
    });
  }

  void _cancelAutoCloseTimer() {
    _autoCloseTimer?.cancel();
    _autoCloseTimer = null;
    if (_isAutoClosing && mounted) setState(() => _isAutoClosing = false);
  }

  void _navigateAway() {
    final convId = _cachedConversationId.isNotEmpty
        ? _cachedConversationId
        : ref.read(callControllerProvider).conversationId;
    final fallback = convId.isNotEmpty ? AppRoutes.chatRoomPath(convId) : AppRoutes.home;
    final router = GoRouter.maybeOf(context);
    if (router == null) {
      unawaited(Navigator.of(context).maybePop());
      return;
    }
    router.canPop() ? router.pop() : router.go(fallback);
  }

  void _closeCallPage() {
    if (_isClosing) return;
    _isClosing = true;
    _autoCloseTimer?.cancel();
    _durationTimer?.cancel();
    _autoCloseTimer = _durationTimer = null;
    final notifier = ref.read(callControllerProvider.notifier);
    _navigateAway();
    WidgetsBinding.instance.addPostFrameCallback((_) => notifier.dismissEndedCall());
  }

  Future<void> _redialCall(String peerName) async {
    _cancelAutoCloseTimer();
    if (_cachedConversationId.isEmpty) return;
    setState(() {
      _isClosing = false;
      _elapsedSeconds = 0;
      _cachedConnectedAtMs = _cachedEndedAtMs = null;
      _cachedEndReason = null;
    });
    await ref.read(callControllerProvider.notifier).startOutgoingCall(
          conversationId: _cachedConversationId,
          peerUserId: _cachedPeerUserId,
          peerDisplayName: peerName,
          mediaKind: _cachedMediaKind,
        );
  }

  String _phaseSubtitle(CallUiPhase phase) {
    final key = switch (phase) {
      CallUiPhase.idle || CallUiPhase.ended => L10nKeys.callPhaseEnded,
      CallUiPhase.incomingRinging => L10nKeys.callPhaseIncoming,
      CallUiPhase.outgoingRinging => L10nKeys.callPhaseOutgoing,
      CallUiPhase.connecting => L10nKeys.callPhaseConnecting,
      CallUiPhase.active => L10nKeys.callPhaseActive,
      CallUiPhase.reconnecting => L10nKeys.callPhaseReconnecting,
    };
    return _tr(key);
  }

  Duration? _resolveEndedDuration(CallSessionView s) {
    final connected = s.connectedAtMs ?? _cachedConnectedAtMs;
    final ended = s.endedAtMs ?? _cachedEndedAtMs;
    if (connected != null && ended != null && ended >= connected) {
      return Duration(seconds: math.max(_elapsedSeconds, (ended - connected) ~/ 1000));
    }
    return _elapsedSeconds > 0 ? Duration(seconds: _elapsedSeconds) : null;
  }

  @override
  Widget build(BuildContext context) {
    ref.listen<CallSessionView>(callControllerProvider, (prev, next) {
      _syncSessionCache(next);
      _syncDurationTimer(next);
      if (prev != null && _isLivePhase(prev.phase) && next.phase == CallUiPhase.ended) {
        _startAutoCloseTimer();
      } else if (next.phase != CallUiPhase.ended) {
        _cancelAutoCloseTimer();
      }
    });

    final session = ref.watch(callControllerProvider);
    _syncSessionCache(session);
    final semantic = AppSemanticColors.of(context);
    final isCompact = AppBreakpoints.sizeClassOf(context) == WindowSizeClass.compact;
    final upgradeNotice = session.phase == CallUiPhase.active
        ? ref.watch(groupCallControllerProvider.select((s) => s.upgradeFallbackNotice))
        : null;
    final mediaKind = session.phase == CallUiPhase.idle ? _cachedMediaKind : session.mediaKind;
    final titleKey =
        mediaKind == CallMediaKind.video ? L10nKeys.callTitleVideo : L10nKeys.callTitleAudio;
    final peerName = _resolvePeerName(session);
    final peerSeedId = _cachedPeerUserId.isNotEmpty
        ? _cachedPeerUserId
        : (_cachedConversationId.isNotEmpty ? _cachedConversationId : peerName);
    final isLive = _isLivePhase(session.phase);
    final showDuration = _isConnectedPhase(session.phase);
    final durationText = formatCallDuration(Duration(seconds: _elapsedSeconds));
    final canShortcut = isLive && session.phase != CallUiPhase.incomingRinging;
    final callNotifier = ref.read(callControllerProvider.notifier);

    return CallStageKeyboardShortcuts(
      onToggleMic: canShortcut ? () => unawaited(callNotifier.toggleMic()) : null,
      onToggleCamera: canShortcut ? () => unawaited(callNotifier.toggleCamera()) : null,
      onEscape: isLive ? _navigateAway : null,
      child: Scaffold(
        backgroundColor: semantic.callStageSurface,
        appBar: CallStageAppBar(
          title: _tr(titleKey),
          subtitle: _phaseSubtitle(session.phase),
          durationText: showDuration ? durationText : null,
          minimizeTooltip: _tr(L10nKeys.callActionMinimize),
          onMinimizePressed: isLive ? _navigateAway : null,
          inviteTooltip: _tr(L10nKeys.callGroupInviteSheetTitle),
          onInvitePressed: session.phase == CallUiPhase.active
              ? () => unawaited(_openInviteSheet(context, session, peerName))
              : null,
        ),
        body: Column(
          children: <Widget>[
            ..._buildStageBanners(session, upgradeNotice),
            Expanded(
              child: !isLive
                  ? CallEndedSummaryCard(
                      peerName: peerName,
                      peerSeedId: peerSeedId,
                      duration: _resolveEndedDuration(session),
                      endReason: session.endReason ?? _cachedEndReason,
                      isAutoClosing: _isAutoClosing,
                      canRedial: _cachedConversationId.isNotEmpty,
                      locale: widget.locale,
                      onRedial: () => unawaited(_redialCall(peerName)),
                      onClose: _closeCallPage,
                    )
                  : CallVideoSurface(
                      peerDisplayName: peerName,
                      peerSeedId: peerSeedId,
                      statusLabel: showDuration ? durationText : _phaseSubtitle(session.phase),
                      cameraEnabled: session.controls.cameraEnabled,
                      audioFirstFallbackActive: session.controls.audioFirstFallbackActive,
                      isVideoCall: mediaKind == CallMediaKind.video,
                      remoteCameraEnabled: session.remoteMedia.cameraEnabled,
                      remoteMicMuted: session.remoteMedia.micMuted,
                      remoteAudioFirstFallbackActive: session.remoteMedia.audioFirstFallbackActive,
                      locale: widget.locale,
                      remoteTextureId: session.remoteTextureId,
                      localTextureId: session.localTextureId,
                    ),
            ),
            if (isLive)
              SafeArea(
                top: false,
                child: Padding(
                  padding: EdgeInsets.symmetric(
                    horizontal: isCompact ? AppSpacing.md : AppSpacing.lg,
                    vertical: AppSpacing.md,
                  ),
                  child: _buildLiveControls(session),
                ),
              ),
          ],
        ),
      ),
    );
  }

  List<Widget> _buildStageBanners(CallSessionView session, String? upgradeNotice) {
    return <Widget>[
      if (session.phase == CallUiPhase.reconnecting)
        CallReconnectingBanner(
          locale: widget.locale,
          peerReconnecting: session.peerReconnecting,
          graceTimeoutSecs: session.graceTimeoutSecs,
        ),
      if (session.controls.audioFirstFallbackActive) CallAudioFirstBanner(locale: widget.locale),
      if (upgradeNotice != null)
        AppNoticeBanner(
          message: upgradeNotice,
          tone: AppNoticeTone.callStage,
          variant: AppNoticeVariant.topStrip,
          liveRegion: true,
          onDismiss: () => ref.read(groupCallControllerProvider.notifier).clearUpgradeNotice(),
          dismissTooltip: _tr(L10nKeys.callActionClose),
        ),
      if (session.errorMessage != null)
        AppNoticeBanner(
          message: session.errorMessage!,
          tone: AppNoticeTone.callStage,
          variant: AppNoticeVariant.topStrip,
          icon: Icons.error_outline,
          liveRegion: true,
        ),
    ];
  }

  Widget _buildLiveControls(CallSessionView session) {
    final notifier = ref.read(callControllerProvider.notifier);
    if (session.phase == CallUiPhase.incomingRinging) {
      return IncomingCallControls(
        isVideoCall: session.mediaKind == CallMediaKind.video,
        onAcceptAudio: () => unawaited(notifier.acceptIncomingCall(withVideo: false)),
        onAcceptVideo: () => unawaited(notifier.acceptIncomingCall(withVideo: true)),
        onDecline: () => unawaited(notifier.declineIncomingCall()),
        locale: widget.locale,
      );
    }
    return ActiveCallControlsBar(
      controls: session.controls,
      onToggleMic: () => unawaited(notifier.toggleMic()),
      onToggleCamera: () => unawaited(notifier.toggleCamera()),
      onFlipCamera: () => unawaited(notifier.flipCamera()),
      onCycleAudioRoute: () => unawaited(notifier.cycleAudioRoute()),
      onHangup: () => unawaited(notifier.hangup()),
      locale: widget.locale,
    );
  }

  Future<void> _openInviteSheet(BuildContext ctx, CallSessionView s, String peerName) async {
    final base = await ref
        .read(callInviteCandidatesProvider.future)
        .catchError((Object _) => const <InviteCandidateItem>[]);
    if (!ctx.mounted) return;
    final me = ref.read(authSessionProvider)?.user.id ?? '';
    final candidates = mergeInviteCandidates(
      baseCandidates: base,
      searchedContacts: ref.read(userSearchProvider).results,
      excludedUserIds: <String>{
        if (me.isNotEmpty) me,
        if (s.peerUserId.isNotEmpty) s.peerUserId,
        if (s.conversationId.isNotEmpty) s.conversationId,
      },
    );
    await showModalBottomSheet<void>(
      context: ctx,
      isScrollControlled: true,
      builder: (sheetCtx) => InviteThirdPartySheet(
        candidates: candidates,
        locale: widget.locale,
        onConfirmInvite: (userIds) {
          Navigator.of(sheetCtx).pop();
          unawaited(
            ref.read(groupCallControllerProvider.notifier).upgradeFromP2p(
                  p2pCallId: s.callId,
                  conversationId: s.conversationId,
                  roomTitle: peerName,
                  inviteUserIds: userIds,
                  existingControls: s.controls,
                ),
          );
        },
      ),
    );
  }
}
