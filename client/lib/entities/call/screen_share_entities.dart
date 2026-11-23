/// UI lifecycle status for local 5-OS screen sharing (`US-028`, `US-029`).
enum ScreenShareUiStatus {
  idle,
  preflightBlockedMacos,
  portalMissingLinux,
  awaitingOsPicker,
  active,
  stopped,
}

/// Available display or window source shown inside `ScreenShareSourceDialog`.
class ScreenShareSourceInfo {
  const ScreenShareSourceInfo({
    required this.sourceId,
    required this.title,
    required this.isWindow,
    this.width = 0,
    this.height = 0,
    this.dpiScalePercent = 100,
    this.isPrimary = false,
  });

  final String sourceId;
  final String title;
  final bool isWindow;
  final int width;
  final int height;
  final int dpiScalePercent;
  final bool isPrimary;

  String get formattedResolution => width > 0 && height > 0 ? '$width × $height px' : 'Auto';
  String get formattedDpiBadge => '$dpiScalePercent% DPI';
}

/// Active screen share stream displayed on `ScreenShareStage` (`1.0x..4.0x` zoom + `Texture`).
class ActiveScreenShareView {
  const ActiveScreenShareView({
    required this.sharerUserId,
    required this.sharerDisplayName,
    required this.sourceId,
    required this.sourceTitle,
    this.producerId,
    this.consumerId,
    this.dpiScalePercent = 100,
    this.textureId,
    this.isLocal = false,
    this.fps = 12,
    this.bitrateKbps = 450,
    this.contentHint = 'detail',
  });

  final String sharerUserId;
  final String sharerDisplayName;
  final String sourceId;
  final String sourceTitle;
  final String? producerId;
  final String? consumerId;
  final int dpiScalePercent;
  final int? textureId;
  final bool isLocal;
  final int fps;
  final int bitrateKbps;
  final String contentHint;

  bool get isDegradedLowFps => fps <= 5;

  ActiveScreenShareView copyWith({
    String? sharerDisplayName,
    String? sourceTitle,
    String? producerId,
    bool clearProducerId = false,
    String? consumerId,
    bool clearConsumerId = false,
    int? dpiScalePercent,
    int? textureId,
    bool clearTextureId = false,
    bool? isLocal,
    int? fps,
    int? bitrateKbps,
  }) {
    return ActiveScreenShareView(
      sharerUserId: sharerUserId,
      sharerDisplayName: sharerDisplayName ?? this.sharerDisplayName,
      sourceId: sourceId,
      sourceTitle: sourceTitle ?? this.sourceTitle,
      producerId: clearProducerId ? null : (producerId ?? this.producerId),
      consumerId: clearConsumerId ? null : (consumerId ?? this.consumerId),
      dpiScalePercent: dpiScalePercent ?? this.dpiScalePercent,
      textureId: clearTextureId ? null : (textureId ?? this.textureId),
      isLocal: isLocal ?? this.isLocal,
      fps: (fps ?? this.fps).clamp(5, 15),
      bitrateKbps: (bitrateKbps ?? this.bitrateKbps).clamp(200, 800),
      contentHint: contentHint,
    );
  }
}

/// Complete reactive state managed by `ScreenShareController`.
class ScreenShareUiState {
  const ScreenShareUiState({
    this.status = ScreenShareUiStatus.idle,
    this.sources = const <ScreenShareSourceInfo>[],
    this.selectedSourceId,
    this.activeShare,
    this.isLoadingSources = false,
    this.requiresRestart = false,
    this.missingPortalPackages = const <String>[],
    this.missingPortalCommand,
    this.noticeKey,
    this.errorMessage,
  });

  factory ScreenShareUiState.idle() => const ScreenShareUiState();

  final ScreenShareUiStatus status;
  final List<ScreenShareSourceInfo> sources;
  final String? selectedSourceId;
  final ActiveScreenShareView? activeShare;
  final bool isLoadingSources;
  final bool requiresRestart;
  final List<String> missingPortalPackages;
  final String? missingPortalCommand;
  final String? noticeKey;
  final String? errorMessage;

  bool get isSharing => status == ScreenShareUiStatus.active && activeShare != null;

  ScreenShareUiState copyWith({
    ScreenShareUiStatus? status,
    List<ScreenShareSourceInfo>? sources,
    String? selectedSourceId,
    bool clearSelectedSource = false,
    ActiveScreenShareView? activeShare,
    bool clearActiveShare = false,
    bool? isLoadingSources,
    bool? requiresRestart,
    List<String>? missingPortalPackages,
    String? missingPortalCommand,
    bool clearMissingPortalCommand = false,
    String? noticeKey,
    bool clearNotice = false,
    String? errorMessage,
    bool clearError = false,
  }) {
    return ScreenShareUiState(
      status: status ?? this.status,
      sources: sources ?? this.sources,
      selectedSourceId: clearSelectedSource ? null : (selectedSourceId ?? this.selectedSourceId),
      activeShare: clearActiveShare ? null : (activeShare ?? this.activeShare),
      isLoadingSources: isLoadingSources ?? this.isLoadingSources,
      requiresRestart: requiresRestart ?? this.requiresRestart,
      missingPortalPackages: missingPortalPackages ?? this.missingPortalPackages,
      missingPortalCommand:
          clearMissingPortalCommand ? null : (missingPortalCommand ?? this.missingPortalCommand),
      noticeKey: clearNotice ? null : (noticeKey ?? this.noticeKey),
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}
