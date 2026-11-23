import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/sfu_participant_sorter.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';

/// Stateless media-track event processor for SFU producers, screen share, and Audio-First fallback.
class GroupCallMediaEvents {
  const GroupCallMediaEvents({required this.webRtc});

  final WebRtcMediaBridge webRtc;

  Future<GroupCallSessionState> onNewProducer(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    final kind =
        SfuPayloadReader.readString(event.payload, const <String>['kind'])?.toLowerCase() ??
            'video';
    final producerId = SfuPayloadReader.readString(
          event.payload,
          const <String>['producer_id', 'producerId'],
        ) ??
        '${event.peerUserId}-$kind';
    if (kind == 'screen_share' || kind == 'screenshare' || kind == 'screen') {
      return _attachScreenShareProducer(current, event, producerId);
    }
    final next = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (p.userId == event.peerUserId) {
        final texId = p.textureId ?? await webRtc.createRendererTexture(width: 320, height: 180);
        next.add(
          p.copyWith(
            producerId: producerId,
            cameraEnabled: true,
            textureId: texId,
            trackHealth: SfuTrackHealth.normal,
          ),
        );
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
    final kind = SfuPayloadReader.readString(event.payload, const <String>['kind'])?.toLowerCase();
    final activeShare = current.activeScreenShare;
    final closesShare = activeShare != null &&
        (kind == 'screen_share' ||
            kind == 'screen' ||
            activeShare.sourceId == producerId ||
            (producerId == null && activeShare.sharerUserId == event.peerUserId));
    if (closesShare) {
      if (activeShare.textureId != null) {
        await webRtc.disposeRendererTexture(textureId: activeShare.textureId!);
      }
      return current.copyWith(
        clearActiveScreenShare: true,
        bannerNoticeKey: L10nKeys.screenShareWindowClosedNotice,
      );
    }
    final next = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (p.userId == event.peerUserId || (producerId != null && p.producerId == producerId)) {
        if (p.textureId != null) await webRtc.disposeRendererTexture(textureId: p.textureId!);
        next.add(p.copyWith(cameraEnabled: false, clearTextureId: true));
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

  Future<GroupCallSessionState> _attachScreenShareProducer(
    GroupCallSessionState current,
    SfuEventEnvelope event,
    String producerId,
  ) async {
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
    return current.copyWith(
      activeScreenShare: ActiveScreenShareView(
        sharerUserId: event.peerUserId,
        sharerDisplayName: sharer?.displayName ?? event.peerUserId,
        sourceId: producerId,
        sourceTitle: title,
        dpiScalePercent: dpi,
        textureId: texId,
      ),
    );
  }
}
