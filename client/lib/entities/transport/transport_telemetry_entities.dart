/// Active transport protocol mode (`US-045`).
enum TransportModeKind {
  quic,
  wss,
}

/// Available Geo-SFU / TURN edge region option (`US-044`).
class MediaRegionOption {
  const MediaRegionOption({
    required this.regionId,
    required this.displayName,
    required this.latencyMs,
    this.isHealthy = true,
  });

  final String regionId;
  final String displayName;
  final int latencyMs;
  final bool isHealthy;
}

/// Opt-in Zero-PII Remote Client Telemetry state (`US-043`); [telemetryEnabled] defaults to `false`.
class TelemetryPreferenceState {
  const TelemetryPreferenceState({
    this.telemetryEnabled = false,
    this.isLoading = false,
    this.isSaving = false,
    this.isLoadingPreview = false,
    this.samplePayloadJson,
    this.lastSentAtMs,
    this.hasUploadWarning = false,
    this.errorMessage,
  });

  final bool telemetryEnabled;
  final bool isLoading;
  final bool isSaving;
  final bool isLoadingPreview;
  final String? samplePayloadJson;
  final int? lastSentAtMs;
  final bool hasUploadWarning;
  final String? errorMessage;

  TelemetryPreferenceState copyWith({
    bool? telemetryEnabled,
    bool? isLoading,
    bool? isSaving,
    bool? isLoadingPreview,
    String? samplePayloadJson,
    int? lastSentAtMs,
    bool? hasUploadWarning,
    String? errorMessage,
    bool clearError = false,
  }) {
    return TelemetryPreferenceState(
      telemetryEnabled: telemetryEnabled ?? this.telemetryEnabled,
      isLoading: isLoading ?? this.isLoading,
      isSaving: isSaving ?? this.isSaving,
      isLoadingPreview: isLoadingPreview ?? this.isLoadingPreview,
      samplePayloadJson: samplePayloadJson ?? this.samplePayloadJson,
      lastSentAtMs: lastSentAtMs ?? this.lastSentAtMs,
      hasUploadWarning: hasUploadWarning ?? this.hasUploadWarning,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}

/// Network transport (`QUIC`/`WSS`), Mars Smart Heartbeat (`45s..300s`), and Geo-Region state.
class TransportRegionStatus {
  const TransportRegionStatus({
    this.transportMode = TransportModeKind.quic,
    this.isNegotiating = false,
    this.isUdpBlocked = false,
    this.activeRegionId = 'ap-southeast',
    this.preferredRegionId = 'auto',
    this.smartHeartbeatSecs = 30,
    this.isRelearningHeartbeat = false,
    this.availableRegions = const <MediaRegionOption>[],
    this.failoverNoticeRegion,
    this.isLoadingRegions = false,
    this.errorMessage,
  });

  final TransportModeKind transportMode;
  final bool isNegotiating;
  final bool isUdpBlocked;
  final String activeRegionId;
  final String preferredRegionId;
  final int smartHeartbeatSecs;
  final bool isRelearningHeartbeat;
  final List<MediaRegionOption> availableRegions;
  final String? failoverNoticeRegion;
  final bool isLoadingRegions;
  final String? errorMessage;

  TransportRegionStatus copyWith({
    TransportModeKind? transportMode,
    bool? isNegotiating,
    bool? isUdpBlocked,
    String? activeRegionId,
    String? preferredRegionId,
    int? smartHeartbeatSecs,
    bool? isRelearningHeartbeat,
    List<MediaRegionOption>? availableRegions,
    String? failoverNoticeRegion,
    bool clearFailoverNotice = false,
    bool? isLoadingRegions,
    String? errorMessage,
    bool clearError = false,
  }) {
    return TransportRegionStatus(
      transportMode: transportMode ?? this.transportMode,
      isNegotiating: isNegotiating ?? this.isNegotiating,
      isUdpBlocked: isUdpBlocked ?? this.isUdpBlocked,
      activeRegionId: activeRegionId ?? this.activeRegionId,
      preferredRegionId: preferredRegionId ?? this.preferredRegionId,
      smartHeartbeatSecs: smartHeartbeatSecs ?? this.smartHeartbeatSecs,
      isRelearningHeartbeat: isRelearningHeartbeat ?? this.isRelearningHeartbeat,
      availableRegions: availableRegions ?? this.availableRegions,
      failoverNoticeRegion:
          clearFailoverNotice ? null : (failoverNoticeRegion ?? this.failoverNoticeRegion),
      isLoadingRegions: isLoadingRegions ?? this.isLoadingRegions,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}

/// Combined immutable view model for Telemetry Opt-in & Transport/Region diagnostics.
class TelemetryTransportState {
  const TelemetryTransportState({
    this.telemetry = const TelemetryPreferenceState(),
    this.transport = const TransportRegionStatus(),
  });

  final TelemetryPreferenceState telemetry;
  final TransportRegionStatus transport;

  TelemetryTransportState copyWith({
    TelemetryPreferenceState? telemetry,
    TransportRegionStatus? transport,
  }) {
    return TelemetryTransportState(
      telemetry: telemetry ?? this.telemetry,
      transport: transport ?? this.transport,
    );
  }
}
