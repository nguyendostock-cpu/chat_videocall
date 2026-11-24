import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/sdk/sdk_phase4_interface.dart';

export 'package:chat_client/app/phase4_storage_gateway.dart';

/// FSD Layer 6 (`app`) adapter wiring [E2eeGateway] to `core-sdk` FRB v2 (`WP-40`).
class FrbE2eeGateway implements E2eeGateway {
  const FrbE2eeGateway(this._sdk);

  final ChatPhase4Sdk _sdk;

  @override
  Future<ConversationE2eeState> getConversationSecurity(String conversationId) async {
    final dto = await _sdk.e2eeGetConversationStatus(conversationId);
    return ConversationE2eeState(
      conversationId: dto.conversationId,
      enabled: dto.e2eeEnabled,
      sframeEnabled: dto.sframeEnabled,
      safetyNumbers:
          dto.safetyNumbers.map((item) => _mapSafetyNumber(dto.conversationId, item)).toList(),
      activeKeyChanges: dto.activeKeyChanges
          .map(
            (kc) => E2eeKeyChangeNotice(
              conversationId: kc.conversationId,
              peerUserId: kc.peerUserId,
              peerDisplayName: kc.peerDisplayName,
              peerUsername: kc.peerUsername,
              detectedAtMs: kc.detectedAtMs,
              newFingerprint: kc.newFingerprintHex,
            ),
          )
          .toList(),
      desyncMessageIds: dto.desyncMessageIds.toSet(),
    );
  }

  @override
  Future<void> setConversationE2eeEnabled({
    required String conversationId,
    required bool enabled,
  }) async {
    await _sdk.e2eeSetConversationEnabled(
      conversationId: conversationId,
      enabled: enabled,
      enableSframe: enabled,
    );
  }

  @override
  Future<SafetyNumberView> getSafetyNumber({
    required String conversationId,
    required String peerUserId,
  }) async {
    final dto = await _sdk.e2eeGetSafetyNumber(
      conversationId: conversationId,
      peerUserId: peerUserId,
    );
    return _mapSafetyNumber(conversationId, dto);
  }

  @override
  Future<SafetyNumberView> markSafetyNumberVerified({
    required String conversationId,
    required String peerUserId,
  }) async {
    final dto = await _sdk.e2eeMarkIdentityVerified(
      conversationId: conversationId,
      peerUserId: peerUserId,
    );
    return _mapSafetyNumber(conversationId, dto);
  }

  @override
  Future<void> acceptPeerKeyChange({
    required String conversationId,
    required String peerUserId,
  }) {
    return _sdk.e2eeAcknowledgeKeyChange(
      conversationId: conversationId,
      peerUserId: peerUserId,
    );
  }

  @override
  Future<bool> requestE2eeResync({
    required String conversationId,
    required String messageId,
  }) {
    return _sdk.e2eeRecoverDesyncSession(
      conversationId: conversationId,
      messageOrPeerId: messageId,
    );
  }

  @override
  Future<int> ingestIosNseSpool() async {
    final report = await _sdk.ingestIosNseSpool();
    return report.messagesIngested;
  }

  @override
  Future<SframeKeyMaterial?> deriveSframeKey({
    required String roomId,
    required String conversationId,
    required int keyEpoch,
  }) async {
    final dto = await _sdk.e2eeDeriveSframeKey(
      roomId: roomId,
      conversationId: conversationId,
      epoch: keyEpoch,
    );
    return SframeKeyMaterial(
      roomId: dto.roomId,
      epoch: dto.epoch,
      keyId: dto.keyId,
      keyB64: dto.keyB64,
    );
  }

  SafetyNumberView _mapSafetyNumber(String conversationId, SafetyNumberDto dto) {
    final groups = SafetyNumberView.parse12Groups(dto.numeric60Digits);
    final qrPayload = dto.fingerprintHex.isNotEmpty ? dto.fingerprintHex : dto.numeric60Digits;
    return SafetyNumberView(
      conversationId: conversationId,
      peerUserId: dto.peerUserId,
      peerDisplayName: dto.peerDisplayName,
      peerUsername: dto.peerUsername,
      groups: groups,
      qrMatrix: QrMatrixView.deterministic(qrPayload),
      trustStatus: _mapTrustStatus(dto.trustStatus, dto.isVerified),
      verifiedAtMs: dto.verifiedAtMs,
    );
  }

  E2eeTrustStatus _mapTrustStatus(String raw, bool isVerified) {
    if (isVerified) return E2eeTrustStatus.verified;
    return switch (raw.toUpperCase()) {
      'VERIFIED' => E2eeTrustStatus.verified,
      'KEY_CHANGED' || 'KEY_CHANGED_UNACKED' => E2eeTrustStatus.keyChanged,
      'DISABLED' => E2eeTrustStatus.disabled,
      _ => E2eeTrustStatus.unverified,
    };
  }
}

/// FSD Layer 6 (`app`) adapter wiring [TelemetryTransportGateway] to `core-sdk` FRB v2 (`WP-40`).
class FrbTelemetryTransportGateway implements TelemetryTransportGateway {
  const FrbTelemetryTransportGateway(this._sdk);

  final ChatPhase4Sdk _sdk;

  @override
  Future<bool> getTelemetryOptIn() async {
    final status = await _sdk.getTelemetryStatus();
    return status.optInEnabled;
  }

  @override
  Future<void> setTelemetryOptIn(bool enabled) => _sdk.setTelemetryOptIn(enabled);

  @override
  Future<String> getTelemetrySamplePreview() => _sdk.getTelemetrySamplePreview();

  @override
  Future<int> flushTelemetryIfOptedIn() async {
    final optedIn = await getTelemetryOptIn();
    if (!optedIn) return 0;
    return _sdk.flushTelemetryNow();
  }

  @override
  Future<TransportRegionStatus> getTransportStatus() async {
    final diag = await _sdk.getTransportDiagnostics();
    return _mapTransportDiagnostics(diag);
  }

  @override
  Future<TransportRegionStatus> setPreferredMediaRegion(String regionId) async {
    final updated = await _sdk.setPreferredMediaRegion(regionId == 'auto' ? null : regionId);
    final diag = await _sdk.getTransportDiagnostics();
    return _mapTransportDiagnostics(diag).copyWith(
      activeRegionId: updated.activeRegion,
      preferredRegionId: updated.preferredRegion ?? 'auto',
      failoverNoticeRegion: updated.failoverApplied ? updated.activeRegion : null,
      availableRegions: updated.availableRegions.map(_mapRegionOption).toList(),
    );
  }

  TransportRegionStatus _mapTransportDiagnostics(TransportDiagnosticsDto diag) {
    final mode = diag.activeTransport.toUpperCase() == 'QUIC'
        ? TransportModeKind.quic
        : TransportModeKind.wss;
    return TransportRegionStatus(
      transportMode: mode,
      isUdpBlocked: diag.isUdpBlocked,
      activeRegionId: diag.activeMediaRegion,
      preferredRegionId: diag.preferredMediaRegion,
      smartHeartbeatSecs: diag.smartHeartbeatSecs,
      isRelearningHeartbeat: diag.isRelearningHeartbeat,
      availableRegions: diag.availableRegions.map(_mapRegionOption).toList(),
    );
  }

  MediaRegionOption _mapRegionOption(MediaRegionOptionDto opt) {
    return MediaRegionOption(
      regionId: opt.regionId,
      displayName: opt.displayName,
      latencyMs: opt.latencyMs,
      isHealthy: opt.isHealthy,
    );
  }
}
