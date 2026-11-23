import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/sfu_media_transport_session.dart';
import 'package:chat_client/features/call/sfu_participant_sorter.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';

/// Stateless media-track event processor for SFU producers, screen share, and Audio-First fallback.
class GroupCallMediaEvents {
  const GroupCallMediaEvents({
    required this.webRtc,
    required this.gateway,
    required this.transportSession,
  });

  final WebRtcMediaBridge webRtc;
  final SfuCallGateway gateway;
  final SfuMediaTransportSession transportSession;

  Future<GroupCallSessionState> onNewProducer(
    GroupCallSessionState current,
    SfuEventEnvelope event, {
    required String localUserId,
  }) async {
    final peerUserId = event.peerUserId.trim();
    if (peerUserId.isNotEmpty && peerUserId == localUserId) {
      return current;
    }
    final kind = SfuPayloadReader.readString(event.payload, const <String>['kind']);
    final sourceKind = SfuPayloadReader.readString(
      event.payload,
      const <String>['source_kind', 'sourceKind', 'track_kind', 'trackKind'],
    );
    final producerId = SfuPayloadReader.readString(
      event.payload,
      const <String>['producer_id', 'producerId'],
    );
    if (producerId == null || producerId.isEmpty) {
      return current;
    }
    final source = resolveSfuTrackSource(kind: kind, sourceKind: sourceKind);
    transportSession.recordProducerSource(producerId, source);

    final consumedId = await transportSession.consumeProducer(
      gateway: gateway,
      roomId: current.roomId,
      producerId: producerId,
      source: source,
    );
    final payloadConsumerId = SfuPayloadReader.readString(
      event.payload,
      const <String>['consumer_id', 'consumerId'],
    );
    final consumerId = consumedId ?? (isValidSfuUuid(payloadConsumerId) ? payloadConsumerId : null);

    if (source == SfuTrackSource.screenShare) {
      return _attachScreenShareProducer(
        current: current,
        event: event,
        producerId: producerId,
        consumerId: consumerId,
      );
    }

    final next = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (p.userId == peerUserId) {
        if (source == SfuTrackSource.audio) {
          next.add(p.copyWith(audioConsumerId: consumerId));
        } else {
          final texId = p.textureId ?? await webRtc.createRendererTexture(width: 320, height: 180);
          next.add(
            p.copyWith(
              producerId: producerId,
              videoConsumerId: consumerId,
              cameraEnabled: true,
              textureId: texId,
              trackHealth: SfuTrackHealth.normal,
            ),
          );
        }
      } else {
        next.add(p);
      }
    }
    return current.copyWith(participants: next);
  }

  Future<GroupCallSessionState> onProducerClosed(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    final producerId = SfuPayloadReader.readString(
      event.payload,
      const <String>['producer_id', 'producerId', 'source_id', 'sourceId'],
    );
    final kind = SfuPayloadReader.readString(event.payload, const <String>['kind']);
    final sourceKind = SfuPayloadReader.readString(
      event.payload,
      const <String>['source_kind', 'sourceKind', 'track_kind', 'trackKind'],
    );
    final recordedSource =
        producerId != null ? transportSession.trackSourceForProducer(producerId) : null;
    if (producerId != null) {
      transportSession.forgetProducer(producerId);
    }
    final hasExplicitKind =
        (kind != null && kind.isNotEmpty) || (sourceKind != null && sourceKind.isNotEmpty);
    final explicitSource =
        hasExplicitKind ? resolveSfuTrackSource(kind: kind, sourceKind: sourceKind) : null;
    final resolvedSource = explicitSource ?? recordedSource;

    final activeShare = current.activeScreenShare;
    final matchesActiveShare = activeShare != null &&
        ((producerId != null &&
                (activeShare.producerId == producerId || activeShare.sourceId == producerId)) ||
            (producerId == null && activeShare.sharerUserId == event.peerUserId));
    final closesShare = resolvedSource == SfuTrackSource.screenShare || matchesActiveShare;
    if (closesShare) {
      if (activeShare?.textureId != null) {
        await webRtc.disposeRendererTexture(textureId: activeShare!.textureId!);
      }
      final updatedParticipants = <SfuParticipantView>[
        for (final p in current.participants)
          if (p.userId == event.peerUserId ||
              (producerId != null && p.screenShareProducerId == producerId))
            p.copyWith(isScreenSharing: false, clearScreenShareProducerId: true)
          else
            p,
      ];
      return current.copyWith(
        participants: updatedParticipants,
        clearActiveScreenShare: true,
        bannerNoticeKey: activeShare != null ? L10nKeys.screenShareWindowClosedNotice : null,
        clearBannerNotice: activeShare == null,
      );
    }
    if (resolvedSource == SfuTrackSource.audio) {
      final updated = <SfuParticipantView>[
        for (final p in current.participants)
          if (p.userId == event.peerUserId) p.copyWith(clearAudioConsumerId: true) else p,
      ];
      return current.copyWith(participants: updated);
    }
    final next = <SfuParticipantView>[];
    for (final p in current.participants) {
      final matchesPeer = (producerId != null && p.producerId == producerId) ||
          (producerId == null && p.userId == event.peerUserId);
      if (matchesPeer) {
        if (p.textureId != null) await webRtc.disposeRendererTexture(textureId: p.textureId!);
        next.add(
          p.copyWith(
            cameraEnabled: false,
            clearTextureId: true,
            clearProducerId: true,
            clearVideoConsumerId: true,
          ),
        );
      } else {
        next.add(p);
      }
    }
    return current.copyWith(participants: next);
  }

  Future<GroupCallSessionState> onAudioFirstFallback(
    GroupCallSessionState current,
    SfuEventEnvelope event,
    String localUserId,
  ) async {
    final active = SfuPayloadReader.readBool(
          event.payload,
          const <String>['audio_first_fallback_active', 'audioFirstFallbackActive', 'active'],
        ) ??
        true;
    final targetUserId = SfuPayloadReader.readString(
          event.payload,
          const <String>['peer_user_id', 'peerUserId', 'user_id'],
        ) ??
        event.peerUserId.trim();
    final isSelf = SfuPayloadReader.readBool(event.payload, const <String>['self']) ??
        (targetUserId.isNotEmpty && targetUserId == localUserId);
    final updated = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (targetUserId.isNotEmpty && p.userId == targetUserId) {
        if (active && p.textureId != null) {
          await webRtc.disposeRendererTexture(textureId: p.textureId!);
        }
        updated.add(
          p.copyWith(
            trackHealth: active ? SfuTrackHealth.audioFirst : SfuTrackHealth.normal,
            clearTextureId: active,
          ),
        );
      } else {
        updated.add(p);
      }
    }
    return current.copyWith(
      participants: updated,
      localSelfAudioFirst: isSelf ? active : current.localSelfAudioFirst,
    );
  }

  Future<GroupCallSessionState> _attachScreenShareProducer({
    required GroupCallSessionState current,
    required SfuEventEnvelope event,
    required String producerId,
    required String? consumerId,
  }) async {
    final texId = await webRtc.createRendererTexture(width: 1280, height: 720);
    final title = SfuPayloadReader.readString(
          event.payload,
          const <String>['source_title', 'sourceTitle', 'title'],
        ) ??
        'Shared screen';
    final sharer = current.participants.where((p) => p.userId == event.peerUserId).firstOrNull;
    final dpi = SfuPayloadReader.readInt(
          event.payload,
          const <String>['dpi_scale_percent', 'dpiScalePercent'],
        ) ??
        100;
    final updatedParticipants = <SfuParticipantView>[
      for (final p in current.participants)
        if (p.userId == event.peerUserId)
          p.copyWith(isScreenSharing: true, screenShareProducerId: producerId)
        else
          p,
    ];
    return current.copyWith(
      participants: updatedParticipants,
      activeScreenShare: ActiveScreenShareView(
        sharerUserId: event.peerUserId,
        sharerDisplayName: sharer?.displayName ?? event.peerUserId,
        sourceId: producerId,
        producerId: producerId,
        consumerId: consumerId,
        sourceTitle: title,
        dpiScalePercent: dpi,
        textureId: texId,
      ),
    );
  }
}
