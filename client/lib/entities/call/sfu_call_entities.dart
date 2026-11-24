import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/screen_share_entities.dart';

/// Maximum participants allowed inside a Phase 3 SFU group call (`US-025`).
const int kMaxSfuParticipants = 16;

/// Maximum concurrent Active Speakers prioritized on page 1 (`US-027`).
const int kMaxActiveSpeakerPriority = 4;

/// Default viewport pagination / resize / minimize debounce window (`250 ms` inside `200..=300 ms`).
const int kViewportDebounceMs = 250;

/// Empty SFU room auto-close timeout when `<= 1` participant remains (`60s`, `US-026`).
const int kEmptyRoomTimeoutSecs = 60;

/// Make-Before-Break third-party invite acceptance timeout (`45s`, `US-026`).
const int kInviteUpgradeTimeoutSecs = 45;

/// Maximum media renegotiation deadline after `RECONNECT_MEDIA` (`5s`, `US-025`).
const int kReconnectMediaDeadlineMs = 5000;

/// Device form-factor viewport profile controlling SFU grid tile density (`US-027`, `UI-D1`).
enum SfuViewportProfile {
  mobile(4),
  desktop(9);

  const SfuViewportProfile(this.maxVisibleTiles);

  final int maxVisibleTiles;
}

/// Lifecycle phase of an SFU group call session (`US-025`, `US-026`).
enum GroupCallPhase {
  idle,
  joining,
  upgradingFromP2p,
  active,
  reconnectingMedia,
  kicked,
  ended,
}

/// Sub-state for Make-Before-Break 1-1 P2P -> SFU upgrade (`US-026`).
enum SfuUpgradeState {
  none,
  selectingInvitees,
  awaitingAccept,
  upgrading,
  rolledBack,
}

/// Candidate contact/member selectable for inviting into a 1-1 P2P upgrade or SFU group call.
class InviteCandidateItem {
  const InviteCandidateItem({
    required this.userId,
    required this.displayName,
    required this.username,
    this.isOnline = true,
  });

  final String userId;
  final String displayName;
  final String username;
  final bool isOnline;
}

/// Per-stream rendering & network health state (`US-027`).
enum SfuTrackHealth {
  normal,
  audioFirst,
  viewportPaused,
}

/// Immutable UI state for a single SFU group call participant tile.
class SfuParticipantView {
  const SfuParticipantView({
    required this.userId,
    required this.displayName,
    this.producerId,
    this.audioConsumerId,
    this.videoConsumerId,
    this.screenShareProducerId,
    this.textureId,
    this.isLocal = false,
    this.isMuted = false,
    this.cameraEnabled = false,
    this.isActiveSpeaker = false,
    this.isPinned = false,
    this.isScreenSharing = false,
    this.trackHealth = SfuTrackHealth.normal,
    this.manualVideoPaused = false,
    this.spatialLayer = 0,
  });

  final String userId;
  final String displayName;
  final String? producerId;
  final String? audioConsumerId;
  final String? videoConsumerId;
  final String? screenShareProducerId;
  final int? textureId;
  final bool isLocal;
  final bool isMuted;
  final bool cameraEnabled;
  final bool isActiveSpeaker;
  final bool isPinned;
  final bool isScreenSharing;
  final SfuTrackHealth trackHealth;
  final bool manualVideoPaused;
  final int spatialLayer;

  bool get isAudioFirst => trackHealth == SfuTrackHealth.audioFirst;
  bool get isViewportPaused => trackHealth == SfuTrackHealth.viewportPaused;
  bool get hasRenderableVideo =>
      cameraEnabled &&
      textureId != null &&
      !isAudioFirst &&
      !isViewportPaused &&
      !manualVideoPaused;

  SfuParticipantView copyWith({
    String? displayName,
    String? producerId,
    bool clearProducerId = false,
    String? audioConsumerId,
    bool clearAudioConsumerId = false,
    String? videoConsumerId,
    bool clearVideoConsumerId = false,
    String? screenShareProducerId,
    bool clearScreenShareProducerId = false,
    int? textureId,
    bool clearTextureId = false,
    bool? isLocal,
    bool? isMuted,
    bool? cameraEnabled,
    bool? isActiveSpeaker,
    bool? isPinned,
    bool? isScreenSharing,
    SfuTrackHealth? trackHealth,
    bool? manualVideoPaused,
    int? spatialLayer,
  }) {
    return SfuParticipantView(
      userId: userId,
      displayName: displayName ?? this.displayName,
      producerId: clearProducerId ? null : (producerId ?? this.producerId),
      audioConsumerId: clearAudioConsumerId ? null : (audioConsumerId ?? this.audioConsumerId),
      videoConsumerId: clearVideoConsumerId ? null : (videoConsumerId ?? this.videoConsumerId),
      screenShareProducerId:
          clearScreenShareProducerId ? null : (screenShareProducerId ?? this.screenShareProducerId),
      textureId: clearTextureId ? null : (textureId ?? this.textureId),
      isLocal: isLocal ?? this.isLocal,
      isMuted: isMuted ?? this.isMuted,
      cameraEnabled: cameraEnabled ?? this.cameraEnabled,
      isActiveSpeaker: isActiveSpeaker ?? this.isActiveSpeaker,
      isPinned: isPinned ?? this.isPinned,
      isScreenSharing: isScreenSharing ?? this.isScreenSharing,
      trackHealth: trackHealth ?? this.trackHealth,
      manualVideoPaused: manualVideoPaused ?? this.manualVideoPaused,
      spatialLayer: spatialLayer ?? this.spatialLayer,
    );
  }
}

/// Complete reactive view model for `GroupCallPage` (`US-025`..`US-029`).
class GroupCallSessionState {
  const GroupCallSessionState({
    required this.callId,
    required this.roomId,
    required this.conversationId,
    required this.roomTitle,
    required this.phase,
    required this.localControls,
    this.upgradeState = SfuUpgradeState.none,
    this.participants = const <SfuParticipantView>[],
    this.activeSpeakerIds = const <String>[],
    this.pinnedUserId,
    this.currentPage = 0,
    this.totalPages = 1,
    this.viewportProfile = SfuViewportProfile.mobile,
    this.isAppMinimized = false,
    this.activeScreenShare,
    this.localSelfAudioFirst = false,
    this.emptyRoomCountdownSecs,
    this.kickedFromRoom = false,
    this.reconnectDeadlineMs,
    this.upgradeFallbackNotice,
    this.bannerNoticeKey,
    this.errorMessage,
    this.startedAtMs,
    this.connectedAtMs,
    this.sframeActive = false,
    this.sframeKeyEpoch = 0,
  });

  factory GroupCallSessionState.idle() {
    return const GroupCallSessionState(
      callId: '',
      roomId: '',
      conversationId: '',
      roomTitle: '',
      phase: GroupCallPhase.idle,
      localControls: CallMediaControlsState(),
    );
  }

  final String callId;
  final String roomId;
  final String conversationId;
  final String roomTitle;
  final GroupCallPhase phase;
  final SfuUpgradeState upgradeState;
  final List<SfuParticipantView> participants;
  final List<String> activeSpeakerIds;
  final String? pinnedUserId;
  final int currentPage;
  final int totalPages;
  final SfuViewportProfile viewportProfile;
  final bool isAppMinimized;
  final CallMediaControlsState localControls;
  final ActiveScreenShareView? activeScreenShare;
  final bool localSelfAudioFirst;
  final int? emptyRoomCountdownSecs;
  final bool kickedFromRoom;
  final int? reconnectDeadlineMs;
  final String? upgradeFallbackNotice;
  final String? bannerNoticeKey;
  final String? errorMessage;
  final int? startedAtMs;
  final int? connectedAtMs;
  final bool sframeActive;
  final int sframeKeyEpoch;

  bool get isLiveSession =>
      phase == GroupCallPhase.joining ||
      phase == GroupCallPhase.upgradingFromP2p ||
      phase == GroupCallPhase.active ||
      phase == GroupCallPhase.reconnectingMedia;

  bool get isCapacityBlocked =>
      errorMessage != null && phase == GroupCallPhase.ended && !kickedFromRoom;

  List<SfuParticipantView> get visiblePageParticipants {
    final pageSize = viewportProfile.maxVisibleTiles;
    if (participants.isEmpty) return const <SfuParticipantView>[];
    final start = (currentPage * pageSize).clamp(0, participants.length);
    final end = (start + pageSize).clamp(start, participants.length);
    return participants.sublist(start, end);
  }

  GroupCallSessionState copyWith({
    String? callId,
    String? roomId,
    String? conversationId,
    String? roomTitle,
    GroupCallPhase? phase,
    SfuUpgradeState? upgradeState,
    List<SfuParticipantView>? participants,
    List<String>? activeSpeakerIds,
    String? pinnedUserId,
    bool clearPinnedUser = false,
    int? currentPage,
    int? totalPages,
    SfuViewportProfile? viewportProfile,
    bool? isAppMinimized,
    CallMediaControlsState? localControls,
    ActiveScreenShareView? activeScreenShare,
    bool clearActiveScreenShare = false,
    bool? localSelfAudioFirst,
    int? emptyRoomCountdownSecs,
    bool clearEmptyRoomCountdown = false,
    bool? kickedFromRoom,
    int? reconnectDeadlineMs,
    bool clearReconnectDeadline = false,
    String? upgradeFallbackNotice,
    bool clearUpgradeNotice = false,
    String? bannerNoticeKey,
    bool clearBannerNotice = false,
    String? errorMessage,
    bool clearError = false,
    int? startedAtMs,
    int? connectedAtMs,
    bool? sframeActive,
    int? sframeKeyEpoch,
  }) {
    return GroupCallSessionState(
      callId: callId ?? this.callId,
      roomId: roomId ?? this.roomId,
      conversationId: conversationId ?? this.conversationId,
      roomTitle: roomTitle ?? this.roomTitle,
      phase: phase ?? this.phase,
      upgradeState: upgradeState ?? this.upgradeState,
      participants: participants ?? this.participants,
      activeSpeakerIds: activeSpeakerIds ?? this.activeSpeakerIds,
      pinnedUserId: clearPinnedUser ? null : (pinnedUserId ?? this.pinnedUserId),
      currentPage: currentPage ?? this.currentPage,
      totalPages: totalPages ?? this.totalPages,
      viewportProfile: viewportProfile ?? this.viewportProfile,
      isAppMinimized: isAppMinimized ?? this.isAppMinimized,
      localControls: localControls ?? this.localControls,
      activeScreenShare:
          clearActiveScreenShare ? null : (activeScreenShare ?? this.activeScreenShare),
      localSelfAudioFirst: localSelfAudioFirst ?? this.localSelfAudioFirst,
      emptyRoomCountdownSecs:
          clearEmptyRoomCountdown ? null : (emptyRoomCountdownSecs ?? this.emptyRoomCountdownSecs),
      kickedFromRoom: kickedFromRoom ?? this.kickedFromRoom,
      reconnectDeadlineMs:
          clearReconnectDeadline ? null : (reconnectDeadlineMs ?? this.reconnectDeadlineMs),
      upgradeFallbackNotice:
          clearUpgradeNotice ? null : (upgradeFallbackNotice ?? this.upgradeFallbackNotice),
      bannerNoticeKey: clearBannerNotice ? null : (bannerNoticeKey ?? this.bannerNoticeKey),
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
      startedAtMs: startedAtMs ?? this.startedAtMs,
      connectedAtMs: connectedAtMs ?? this.connectedAtMs,
      sframeActive: sframeActive ?? this.sframeActive,
      sframeKeyEpoch: sframeKeyEpoch ?? this.sframeKeyEpoch,
    );
  }
}
