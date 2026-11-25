import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Zero-copy native WebRTC video surface using Flutter [Texture] widgets (`US-019`).
///
/// Never copies raw bitmap frames across the Dart heap; renders GPU textures directly by ID.
class CallVideoSurface extends StatelessWidget {
  const CallVideoSurface({
    required this.peerDisplayName,
    required this.cameraEnabled,
    required this.audioFirstFallbackActive,
    this.isVideoCall = true,
    this.remoteCameraEnabled = true,
    this.remoteMicMuted = false,
    this.remoteAudioFirstFallbackActive = false,
    this.locale = L10nKeys.localeVi,
    this.peerSeedId,
    this.statusLabel,
    this.remoteTextureId,
    this.localTextureId,
    super.key,
  });

  final String peerDisplayName;
  final bool cameraEnabled;
  final bool audioFirstFallbackActive;
  final bool isVideoCall;
  final bool remoteCameraEnabled;
  final bool remoteMicMuted;
  final bool remoteAudioFirstFallbackActive;
  final String locale;
  final String? peerSeedId;
  final String? statusLabel;
  final int? remoteTextureId;
  final int? localTextureId;

  @override
  Widget build(BuildContext context) {
    final showRemoteTexture = !audioFirstFallbackActive &&
        !remoteAudioFirstFallbackActive &&
        remoteCameraEnabled &&
        remoteTextureId != null;
    final showLocalPip = !audioFirstFallbackActive && cameraEnabled && localTextureId != null;
    final showRemoteCameraOffBadge = !remoteCameraEnabled &&
        !remoteAudioFirstFallbackActive &&
        (isVideoCall || remoteTextureId != null);
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final remoteBadges = <Widget>[
      if (remoteMicMuted)
        _RemoteMediaBadge(
          icon: Icons.mic_off,
          label: L10nKeys.resolve(L10nKeys.callRemoteMicMuted, locale: locale),
        ),
      if (showRemoteCameraOffBadge)
        _RemoteMediaBadge(
          icon: Icons.videocam_off,
          label: L10nKeys.resolve(L10nKeys.callRemoteCameraOff, locale: locale),
        ),
      if (remoteAudioFirstFallbackActive)
        _RemoteMediaBadge(
          icon: Icons.network_check,
          label: L10nKeys.resolve(L10nKeys.callRemoteAudioFirst, locale: locale),
        ),
    ];

    return ColoredBox(
      color: semantic.callStageSurface,
      child: Stack(
        fit: StackFit.expand,
        children: <Widget>[
          if (showRemoteTexture)
            Texture(textureId: remoteTextureId!)
          else
            Center(
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: AppSpacing.xxl),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    DecoratedBox(
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: semantic.callTileSurface,
                        border: Border.all(
                          color: semantic.onCallScrim.withValues(alpha: 0.14),
                          width: 2,
                        ),
                      ),
                      child: Padding(
                        padding: const EdgeInsets.all(AppSpacing.sm),
                        child: AppAvatar(
                          displayName: peerDisplayName,
                          seedId: peerSeedId,
                          radius: 48,
                        ),
                      ),
                    ),
                    const SizedBox(height: AppSpacing.xl),
                    Text(
                      peerDisplayName,
                      textAlign: TextAlign.center,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: textTheme.headlineSmall?.copyWith(
                        color: semantic.onCallScrim,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    if (statusLabel != null && statusLabel!.isNotEmpty) ...<Widget>[
                      const SizedBox(height: AppSpacing.sm),
                      Text(
                        statusLabel!,
                        textAlign: TextAlign.center,
                        style: textTheme.bodyMedium?.copyWith(
                          color: semantic.onCallScrim.withValues(alpha: 0.78),
                          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          if (remoteBadges.isNotEmpty)
            Positioned(
              left: AppSpacing.lg,
              right: AppSpacing.lg,
              bottom: AppSpacing.lg,
              child: Wrap(
                alignment: WrapAlignment.center,
                spacing: AppSpacing.sm,
                runSpacing: AppSpacing.xs,
                children: remoteBadges,
              ),
            ),
          if (showLocalPip)
            _buildLocalPip(
              context: context,
              semantic: semantic,
              textureId: localTextureId!,
            ),
        ],
      ),
    );
  }

  Widget _buildLocalPip({
    required BuildContext context,
    required AppSemanticColors semantic,
    required int textureId,
  }) {
    final isWide = AppBreakpoints.sizeClassOf(context) != WindowSizeClass.compact;
    return Positioned(
      top: AppSpacing.lg,
      right: AppSpacing.lg,
      width: isWide ? 160 : 108,
      height: isWide ? 112 : 148,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(AppRadii.lg),
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: semantic.callTileSurface,
            border: Border.all(
              color: semantic.onCallScrim.withValues(alpha: 0.24),
              width: 1.5,
            ),
            borderRadius: BorderRadius.circular(AppRadii.lg),
          ),
          child: Texture(textureId: textureId),
        ),
      ),
    );
  }
}

class _RemoteMediaBadge extends StatelessWidget {
  const _RemoteMediaBadge({required this.icon, required this.label});

  final IconData icon;
  final String label;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    return Semantics(
      label: label,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: semantic.callTileScrim,
          borderRadius: BorderRadius.circular(AppRadii.pill),
          border: Border.all(color: semantic.onCallScrim.withValues(alpha: 0.18)),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.xs),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(icon, size: 14, color: semantic.onCallScrim),
              const SizedBox(width: AppSpacing.xs),
              Text(
                label,
                style: Theme.of(context).textTheme.labelSmall?.copyWith(
                      color: semantic.onCallScrim,
                      fontWeight: FontWeight.w500,
                    ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Compact summary card shown on `CallPage` after a 1-1 call ends without exposing raw call IDs.
class CallEndedSummaryCard extends StatelessWidget {
  const CallEndedSummaryCard({
    required this.peerName,
    required this.peerSeedId,
    required this.duration,
    required this.isAutoClosing,
    required this.canRedial,
    required this.locale,
    required this.onRedial,
    required this.onClose,
    this.endReason,
    super.key,
  });

  final String peerName;
  final String peerSeedId;
  final Duration? duration;
  final String? endReason;
  final bool isAutoClosing;
  final bool canRedial;
  final String locale;
  final VoidCallback onRedial;
  final VoidCallback onClose;

  String _resolveStatusText() {
    final normalized = endReason?.trim().toUpperCase();
    final key = switch (normalized) {
      'DECLINED' || 'REJECT' || 'REJECTED' => L10nKeys.callEventRejected,
      'CANCEL' || 'CANCELED' => L10nKeys.callEventCanceled,
      'MISSED' || 'TIMEOUT' => L10nKeys.callEventMissed,
      'PEER_DISCONNECTED' => L10nKeys.callEndedPeerDisconnected,
      _ => L10nKeys.callPhaseEnded,
    };
    return L10nKeys.resolve(key, locale: locale);
  }

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final durationParams =
        duration != null ? <String, String>{'duration': formatCallDuration(duration!)} : null;
    final durationLabel = durationParams != null
        ? L10nKeys.resolveParams(L10nKeys.callEndedDurationLabel, durationParams, locale: locale)
        : null;

    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(AppSpacing.xxl),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 360),
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: semantic.callTileSurface,
              borderRadius: BorderRadius.circular(24),
              border: Border.all(color: semantic.onCallScrim.withValues(alpha: 0.12)),
            ),
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.xxl),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  AppAvatar(displayName: peerName, seedId: peerSeedId, radius: 42),
                  const SizedBox(height: AppSpacing.lg),
                  Text(
                    peerName,
                    textAlign: TextAlign.center,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: textTheme.headlineSmall?.copyWith(
                      color: semantic.onCallScrim,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(height: AppSpacing.xs),
                  Text(
                    _resolveStatusText(),
                    style: textTheme.bodyMedium?.copyWith(
                      color: semantic.onCallScrim.withValues(alpha: 0.78),
                    ),
                  ),
                  if (durationLabel != null) ...<Widget>[
                    const SizedBox(height: AppSpacing.sm),
                    Text(
                      durationLabel,
                      style: textTheme.titleSmall?.copyWith(
                        color: semantic.onCallScrim,
                        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                      ),
                    ),
                  ],
                  if (isAutoClosing) ...<Widget>[
                    const SizedBox(height: AppSpacing.sm),
                    Text(
                      L10nKeys.resolve(L10nKeys.callPhaseReturning, locale: locale),
                      textAlign: TextAlign.center,
                      style: textTheme.bodySmall?.copyWith(
                        color: semantic.onCallScrim.withValues(alpha: 0.68),
                      ),
                    ),
                  ],
                  const SizedBox(height: AppSpacing.xl),
                  Wrap(
                    alignment: WrapAlignment.center,
                    spacing: AppSpacing.md,
                    runSpacing: AppSpacing.sm,
                    children: <Widget>[
                      FilledButton.icon(
                        style: FilledButton.styleFrom(
                          backgroundColor: semantic.activeSpeakerRing,
                          foregroundColor: semantic.callStageSurface,
                          shape: const StadiumBorder(),
                        ),
                        onPressed: canRedial ? onRedial : null,
                        icon: const Icon(Icons.call),
                        label: Text(L10nKeys.resolve(L10nKeys.callActionRedial, locale: locale)),
                      ),
                      FilledButton.tonal(
                        style: FilledButton.styleFrom(
                          backgroundColor: semantic.onCallScrim.withValues(alpha: 0.16),
                          foregroundColor: semantic.onCallScrim,
                          shape: const StadiumBorder(),
                        ),
                        onPressed: onClose,
                        child: Text(L10nKeys.resolve(L10nKeys.callActionClose, locale: locale)),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
