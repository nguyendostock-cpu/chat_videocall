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
import 'package:chat_client/shared/ui/app_formatters.dart';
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

  bool _isLivePhase(CallUiPhase p) => p != CallUiPhase.idle && p != CallUiPhase.ended;

  bool _isConnectedPhase(CallUiPhase p) => p == CallUiPhase.active || p == CallUiPhase.reconnecting;

  void _syncSessionCache(CallSessionView session) {
    if (session.conversationId.isNotEmpty) _cachedConversationId = session.conversationId;
    if (session.peerUserId.isNotEmpty) _cachedPeerUserId = session.peerUserId;
    if (session.phase != CallUiPhase.idle) _cachedMediaKind = session.mediaKind;
    if (session.connectedAtMs != null) _cachedConnectedAtMs = session.connectedAtMs;
    if (session.endedAtMs != null) _cachedEndedAtMs = session.endedAtMs;
    if (session.endReason != null && session.endReason!.isNotEmpty) {
      _cachedEndReason = session.endReason;
    }
    final cleanName = _pickCleanPeerName(session);
    if (cleanName != null) _cachedPeerName = cleanName;
  }

  String? _pickCleanPeerName(CallSessionView session, {bool watch = false}) {
    final trimmed = session.peerDisplayName.trim();
    if (trimmed.isNotEmpty && trimmed != 'Người dùng' && !looksLikeRawUuid(trimmed)) {
      return trimmed;
    }
    final convId =
        session.conversationId.isNotEmpty ? session.conversationId : _cachedConversationId;
    return _lookupConversationTitle(convId, watch: watch);
  }

  String? _lookupConversationTitle(String conversationId, {bool watch = false}) {
    if (conversationId.isEmpty || !ref.exists(conversationListProvider)) return null;
    final asyncValue =
        watch ? ref.watch(conversationListProvider) : ref.read(conversationListProvider);
    final match = asyncValue.asData?.value.where((c) => c.id == conversationId).firstOrNull;
    final title = match?.title.trim() ?? '';
    return title.isNotEmpty && !looksLikeRawUuid(title) ? title : null;
  }

  String _resolvePeerName(CallSessionView session) {
    final direct = _pickCleanPeerName(session, watch: true);
    if (direct != null) return direct;
    return (_cachedPeerName.isNotEmpty && !looksLikeRawUuid(_cachedPeerName))
        ? _cachedPeerName
        : _kFallbackCallPeerName;
  }

  void _syncDurationTimer(CallSessionView session) {
    if (!_isConnectedPhase(session.phase)) {
      _durationTimer?.cancel();
      _durationTimer = null;
      return;
    }
    if (_durationTimer != null) return;
    final connectedAt = session.connectedAtMs ?? _cachedConnectedAtMs;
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
    return L10nKeys.resolve(key, locale: widget.locale);
  }

  Duration? _resolveEndedDuration(CallSessionView session) {
    final connected = session.connectedAtMs ?? _cachedConnectedAtMs;
    final ended = session.endedAtMs ?? _cachedEndedAtMs;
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
    final isEndedOrIdle = session.phase == CallUiPhase.ended || session.phase == CallUiPhase.idle;
    final showDuration = _isConnectedPhase(session.phase);
    final durationText = formatCallDuration(Duration(seconds: _elapsedSeconds));

    final isLive = !isEndedOrIdle;
    final canToggleShortcuts = isLive && session.phase != CallUiPhase.incomingRinging;
    final callNotifier = ref.read(callControllerProvider.notifier);

    return CallStageKeyboardShortcuts(
      onToggleMic: canToggleShortcuts ? () => unawaited(callNotifier.toggleMic()) : null,
      onToggleCamera: canToggleShortcuts ? () => unawaited(callNotifier.toggleCamera()) : null,
      onEscape: isLive ? _navigateAway : null,
      child: Scaffold(
        backgroundColor: semantic.callStageSurface,
        appBar: CallStageAppBar(
          title: L10nKeys.resolve(titleKey, locale: widget.locale),
          subtitle: _phaseSubtitle(session.phase),
          durationText: showDuration ? durationText : null,
          minimizeTooltip: L10nKeys.resolve(L10nKeys.callActionMinimize, locale: widget.locale),
          onMinimizePressed: isLive ? _navigateAway : null,
          inviteTooltip: L10nKeys.resolve(
            L10nKeys.callGroupInviteSheetTitle,
            locale: widget.locale,
          ),
          onInvitePressed: session.phase == CallUiPhase.active
              ? () => unawaited(_openInviteSheet(context, session, peerName))
              : null,
        ),
        body: Column(
          children: <Widget>[
            if (session.phase == CallUiPhase.reconnecting)
              CallReconnectingBanner(locale: widget.locale),
            if (session.controls.audioFirstFallbackActive)
              CallAudioFirstBanner(locale: widget.locale),
            if (upgradeNotice != null)
              MaterialBanner(
                content: Text(upgradeNotice),
                actions: <Widget>[
                  TextButton(
                    onPressed: () =>
                        ref.read(groupCallControllerProvider.notifier).clearUpgradeNotice(),
                    child: Text(L10nKeys.resolve(L10nKeys.callActionClose, locale: widget.locale)),
                  ),
                ],
              ),
            if (session.errorMessage != null)
              Padding(
                padding: const EdgeInsets.all(AppSpacing.sm),
                child: Text(
                  session.errorMessage!,
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ),
            Expanded(
              child: isEndedOrIdle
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
                  padding: const EdgeInsets.all(AppSpacing.lg),
                  child: _buildLiveControls(session),
                ),
              ),
          ],
        ),
      ),
    );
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

  Future<void> _openInviteSheet(
    BuildContext context,
    CallSessionView session,
    String peerName,
  ) async {
    final baseCandidates = await ref
        .read(callInviteCandidatesProvider.future)
        .catchError((Object _) => const <InviteCandidateItem>[]);
    if (!context.mounted) return;
    final localUserId = ref.read(authSessionProvider)?.user.id ?? '';
    final candidates = mergeInviteCandidates(
      baseCandidates: baseCandidates,
      searchedContacts: ref.read(userSearchProvider).results,
      excludedUserIds: <String>{
        if (localUserId.isNotEmpty) localUserId,
        if (session.peerUserId.isNotEmpty) session.peerUserId,
        if (session.conversationId.isNotEmpty) session.conversationId,
      },
    );
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (sheetCtx) => InviteThirdPartySheet(
        candidates: candidates,
        locale: widget.locale,
        onConfirmInvite: (userIds) {
          Navigator.of(sheetCtx).pop();
          unawaited(
            ref.read(groupCallControllerProvider.notifier).upgradeFromP2p(
                  p2pCallId: session.callId,
                  conversationId: session.conversationId,
                  roomTitle: peerName,
                  inviteUserIds: userIds,
                  existingControls: session.controls,
                ),
          );
        },
      ),
    );
  }
}
