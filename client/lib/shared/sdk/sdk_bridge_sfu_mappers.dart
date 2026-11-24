import 'package:chat_client/shared/sdk/sdk_sfu_types.dart';
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;

/// Converts an FRB [frb_calls.SfuJoinInfoDto] into the public SDK [SfuJoinInfoDto].
SfuJoinInfoDto fromFrbSfuJoinInfo(frb_calls.SfuJoinInfoDto raw) {
  return SfuJoinInfoDto(
    callId: raw.callId,
    roomId: raw.roomId,
    sfuEndpoint: raw.sfuEndpoint,
    callJoinToken: raw.callJoinToken,
    expiresInSecs: raw.expiresInSecs.toInt(),
    participantUserIds: raw.participantUserIds,
    canPublish: raw.canPublish,
    canScreenShare: raw.canScreenShare,
    sframeRequired: raw.sframeRequired,
  );
}
