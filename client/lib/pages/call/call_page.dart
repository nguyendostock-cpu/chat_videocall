import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/widgets/call/call_banners.dart';
import 'package:chat_client/widgets/call/call_controls_bar.dart';
import 'package:chat_client/widgets/call/call_video_surface.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

/// Full-screen 1-1 Audio/Video Call page supporting Incoming, Outgoing, Active, and Reconnecting
/// states (`US-017`..`US-020`).
class CallPage extends ConsumerWidget {
  const CallPage({
    required this.callId,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String callId;
  final String locale;

  String _phaseSubtitle(CallUiPhase phase) {
    return switch (phase) {
      CallUiPhase.idle || CallUiPhase.ended => L10nKeys.resolve(
          L10nKeys.callPhaseEnded,
          locale: locale,
        ),
      CallUiPhase.incomingRinging => L10nKeys.resolve(
          L10nKeys.callPhaseIncoming,
          locale: locale,
        ),
      CallUiPhase.outgoingRinging => L10nKeys.resolve(
          L10nKeys.callPhaseOutgoing,
          locale: locale,
        ),
      CallUiPhase.connecting => L10nKeys.resolve(
          L10nKeys.callPhaseConnecting,
          locale: locale,
        ),
      CallUiPhase.active => L10nKeys.resolve(
          L10nKeys.callPhaseActive,
          locale: locale,
        ),
      CallUiPhase.reconnecting => L10nKeys.resolve(
          L10nKeys.callPhaseReconnecting,
          locale: locale,
        ),
    };
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final session = ref.watch(callControllerProvider);
    final isVideo = session.mediaKind == CallMediaKind.video;
    final titleKey = isVideo ? L10nKeys.callTitleVideo : L10nKeys.callTitleAudio;

    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(L10nKeys.resolve(titleKey, locale: locale)),
            Text(
              _phaseSubtitle(session.phase),
              style: Theme.of(context).textTheme.labelSmall,
            ),
          ],
        ),
      ),
      body: Column(
        children: <Widget>[
          if (session.phase == CallUiPhase.reconnecting)
            CallReconnectingBanner(locale: locale),
          if (session.controls.audioFirstFallbackActive)
            CallAudioFirstBanner(locale: locale),
          if (session.errorMessage != null)
            Padding(
              padding: const EdgeInsets.all(8),
              child: Text(
                session.errorMessage!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          Expanded(
            child: CallVideoSurface(
              peerDisplayName: session.peerDisplayName.isEmpty
                  ? (callId.isEmpty ? 'Call' : callId)
                  : session.peerDisplayName,
              cameraEnabled: session.controls.cameraEnabled,
              audioFirstFallbackActive: session.controls.audioFirstFallbackActive,
              remoteTextureId: session.remoteTextureId,
              localTextureId: session.localTextureId,
            ),
          ),
          SafeArea(
            top: false,
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: _buildControls(context, ref, session),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildControls(BuildContext context, WidgetRef ref, CallSessionView session) {
    final notifier = ref.read(callControllerProvider.notifier);
    if (session.phase == CallUiPhase.incomingRinging) {
      return IncomingCallControls(
        isVideoCall: session.mediaKind == CallMediaKind.video,
        onAcceptAudio: () => unawaited(notifier.acceptIncomingCall(withVideo: false)),
        onAcceptVideo: () => unawaited(notifier.acceptIncomingCall(withVideo: true)),
        onDecline: () => unawaited(notifier.declineIncomingCall()),
        locale: locale,
      );
    }

    if (session.phase == CallUiPhase.ended || session.phase == CallUiPhase.idle) {
      return FilledButton(
        onPressed: () {
          notifier.dismissEndedCall();
          if (context.canPop()) {
            context.pop();
          }
        },
        child: Text(L10nKeys.resolve(L10nKeys.callActionClose, locale: locale)),
      );
    }

    return ActiveCallControlsBar(
      controls: session.controls,
      onToggleMic: () => unawaited(notifier.toggleMic()),
      onToggleCamera: () => unawaited(notifier.toggleCamera()),
      onFlipCamera: () => unawaited(notifier.flipCamera()),
      onCycleAudioRoute: () => unawaited(notifier.cycleAudioRoute()),
      onHangup: () => unawaited(notifier.hangup()),
      locale: locale,
    );
  }
}
