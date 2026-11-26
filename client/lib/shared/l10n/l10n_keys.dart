import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/l10n/l10n_phase2_messages.dart';
import 'package:chat_client/shared/l10n/l10n_phase3_messages.dart';
import 'package:chat_client/shared/l10n/l10n_phase4_messages.dart';
import 'package:chat_client/shared/l10n/l10n_preview_messages.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';

/// Localization keys aligned 1:1 with `api-design.md` §5 (`user_hint_key`) and Phase 2 UI.
abstract final class L10nKeys {
  static const String localeVi = 'vi';
  static const String localeEn = 'en';

  static const String appTitle = 'app.title';
  static const String bootstrapReady = 'app.bootstrap.ready';

  static const String errorInvalidInput = 'error.common.invalid_input';
  static const String errorUnauthenticated = 'error.auth.unauthenticated';
  static const String errorSessionRevoked = 'error.auth.session_revoked';
  static const String errorSessionCompromised = 'error.auth.session_compromised';
  static const String errorForbidden = 'error.auth.forbidden';
  static const String errorSignupDisabled = 'error.auth.signup_disabled';
  static const String errorNotFound = 'error.common.not_found';
  static const String errorConflict = 'error.common.conflict';
  static const String errorRateLimited = 'error.common.rate_limited';
  static const String errorPayloadTooLarge = 'error.media.payload_too_large';
  static const String errorImageDimensionsExceeded = 'error.media.image_dimensions_exceeded';
  static const String errorDailyQuotaExceeded = 'error.media.daily_quota_exceeded';
  static const String errorStorageInsufficientHeadroom =
      L10nStorageMessages.errorInsufficientHeadroom;
  static const String errorMediaExpired = 'error.media.expired';
  static const String infoSyncGapExpired = 'info.sync.gap_expired';
  static const String infoSyncEpochReset = 'info.sync.epoch_reset';
  static const String errorUpgradeRequired = 'error.app.upgrade_required';
  static const String errorRoomCapacityReached = 'error.call.room_capacity_reached';
  static const String errorServiceUnavailable = 'error.common.service_unavailable';
  static const String errorInternal = 'error.common.internal';

  // Call UI keys
  static const String callTitleAudio = 'call.title.audio';
  static const String callTitleVideo = 'call.title.video';
  static const String callPhaseIncoming = 'call.phase.incoming';
  static const String callPhaseOutgoing = 'call.phase.outgoing';
  static const String callPhaseConnecting = 'call.phase.connecting';
  static const String callPhaseActive = 'call.phase.active';
  static const String callPhaseReconnecting = 'call.phase.reconnecting';
  static const String callPhaseEnded = 'call.phase.ended';
  static const String callPhaseReturning = 'call.phase.returning';
  static const String callActionAcceptAudio = 'call.action.accept_audio';
  static const String callActionAcceptVideo = 'call.action.accept_video';
  static const String callActionDecline = 'call.action.decline';
  static const String callActionHangup = 'call.action.hangup';
  static const String callActionMute = 'call.action.mute';
  static const String callActionUnmute = 'call.action.unmute';
  static const String callActionCameraOn = 'call.action.camera_on';
  static const String callActionCameraOff = 'call.action.camera_off';
  static const String callActionFlipCamera = 'call.action.flip_camera';
  static const String callActionRouteEarpiece = 'call.action.route_earpiece';
  static const String callActionRouteSpeaker = 'call.action.route_speaker';
  static const String callActionRouteBluetooth = 'call.action.route_bluetooth';
  static const String callActionClose = 'call.action.close';
  static const String callActionRedial = 'call.action.redial';
  static const String callActionMinimize = 'call.action.minimize';
  static const String callActionReturnToCall = 'call.action.return_to_call';
  static const String callEndedDurationLabel = 'call.ended.duration_label';
  static const String callAudioFirstBanner = 'call.banner.audio_first_fallback';
  static const String callReconnectingBanner = 'call.banner.reconnecting';
  static const String callPeerReconnectingBanner = 'call.banner.peer_reconnecting';
  static const String callRecoveringLocalBanner = 'call.banner.recovering_local';
  static const String callEndedPeerDisconnected = 'call.ended.peer_disconnected';
  static const String callSfuRejoinBanner = 'call.sfu.rejoin_banner';
  static const String callSfuRejoinAction = 'call.sfu.rejoin_action';
  static const String callSfuRejoinDismiss = 'call.sfu.rejoin_dismiss';
  static const String callBannerTapToReturn = 'call.banner.tap_to_return';
  static const String callBannerOtherCallActive = 'call.banner.other_call_active';
  static const String callRemoteMicMuted = 'call.remote.mic_muted';
  static const String callRemoteCameraOff = 'call.remote.camera_off';
  static const String callRemoteAudioFirst = 'call.remote.audio_first';
  static const String callEventMissed = 'call.event.missed';
  static const String callEventCanceled = 'call.event.canceled';
  static const String callEventRejected = 'call.event.rejected';
  static const String callEventCompleted = 'call.event.completed';

  // Store Safety keys
  static const String safetyReportTitle = 'safety.report.title';
  static const String safetyReportReasonLabel = 'safety.report.reason_label';
  static const String safetyReportReasonSpam = 'safety.report.reason_spam';
  static const String safetyReportReasonHarassment = 'safety.report.reason_harassment';
  static const String safetyReportReasonIllegal = 'safety.report.reason_illegal';
  static const String safetyReportReasonImpersonation = 'safety.report.reason_impersonation';
  static const String safetyReportReasonOther = 'safety.report.reason_other';
  static const String safetyReportDetailsLabel = 'safety.report.details_label';
  static const String safetyReportSubmit = 'safety.report.submit';
  static const String safetyReportSubmitted = 'safety.report.submitted';
  static const String safetyReportBlockUser = 'safety.report.block_user';
  static const String safetyReportBlockedDone = 'safety.report.blocked_done';
  static const String safetyDeleteTitle = 'safety.delete.title';
  static const String safetyDeleteWarning = 'safety.delete.warning';
  static const String safetyDeletePasswordLabel = 'safety.delete.password_label';
  static const String safetyDeletePasswordRequired = 'safety.delete.password_required';
  static const String safetyDeleteConfirm = 'safety.delete.confirm';

  // Permission Health Wizard & DND keys
  static const String permissionWizardTitle = 'permission.wizard.title';
  static const String permissionWizardNotifications = 'permission.wizard.notifications';
  static const String permissionWizardFullScreenIntent = 'permission.wizard.fullscreen_intent';
  static const String permissionWizardBatteryOpt = 'permission.wizard.battery_opt';
  static const String permissionWizardStatusOk = 'permission.wizard.status_ok';
  static const String permissionWizardStatusMissing = 'permission.wizard.status_missing';
  static const String permissionWizardOpenSettings = 'permission.wizard.open_settings';
  static const String permissionWizardRefresh = 'permission.wizard.refresh';
  static const String settingsDndTitle = 'settings.dnd.title';
  static const String settingsDndSubtitle = 'settings.dnd.subtitle';

  // Phase 3 Group Call SFU & Screen Share keys (`screen-specs.md` §4)
  static const String callGroupStartSfu = 'call.group.start_sfu';
  static const String callGroupJoinActive = 'call.group.join_active';
  static const String callGroupInviteMore = 'call.group.invite_more';
  static const String callGroupUpgradingToSfu = 'call.group.upgrading_to_sfu';
  static const String callGroupUpgradeFallbackP2p = 'call.group.upgrade_fallback_p2p';
  static const String callGroupEmptyWaiting = 'call.group.empty_waiting';
  static const String callGroupSfuReconnecting = 'call.group.sfu_reconnecting';
  static const String callGroupViewportPaused = 'call.group.viewport_paused';
  static const String callGroupStreamAudioFirst = 'call.group.stream_audio_first';
  static const String callGroupPeerKickedNotice = 'call.group.peer_kicked_notice';
  static const String callGroupTitle = 'call.group.title';
  static const String callGroupJoining = 'call.group.joining';
  static const String callGroupParticipantsLabel = 'call.group.participants_label';
  static const String callGroupPinTile = 'call.group.pin_tile';
  static const String callGroupUnpinTile = 'call.group.unpin_tile';
  static const String callGroupReportParticipant = 'call.group.report_participant';
  static const String callGroupPauseVideo = 'call.group.pause_video';
  static const String callGroupResumeVideo = 'call.group.resume_video';
  static const String callGroupPreviousPage = 'call.group.previous_page';
  static const String callGroupNextPage = 'call.group.next_page';
  static const String callGroupCapacityTitle = 'call.group.capacity_title';
  static const String callGroupCapacityBody = 'call.group.capacity_body';
  static const String callGroupCapacityRetry = 'call.group.capacity_retry';
  static const String callGroupCapacityBackToChat = 'call.group.capacity_back_to_chat';
  static const String callGroupInviteSheetTitle = 'call.group.invite_sheet_title';
  static const String callGroupInviteSearchHint = 'call.group.invite_search_hint';
  static const String callGroupInviteSendAndUpgrade = 'call.group.invite_send_upgrade';
  static const String callGroupInviteKeepP2pNote = 'call.group.invite_keep_p2p_note';
  static const String callGroupActiveSpeakerLabel = 'call.group.active_speaker_label';
  static const String callActionCancel = 'call.action.cancel';
  static const String callActionRefresh = 'call.action.refresh';
  static const String screenShareActionStart = 'screen_share.action.start';
  static const String screenShareActionStop = 'screen_share.action.stop';
  static const String screenShareSourceTitle = 'screen_share.source.title';
  static const String screenShareWindowClosedNotice = 'screen_share.notice.window_closed';
  static const String screenShareMacosTccTitle = 'screen_share.macos_tcc.title';
  static const String screenShareMacosTccBody = 'screen_share.macos_tcc.body';
  static const String screenShareMacosTccOpenSettings = 'screen_share.macos_tcc.open_settings';
  static const String screenShareMacosTccRestartApp = 'screen_share.macos_tcc.restart_app';
  static const String screenShareLinuxPortalMissingTitle =
      'screen_share.linux_portal.missing_title';
  static const String screenShareLinuxPortalMissingBody = 'screen_share.linux_portal.missing_body';
  static const String screenShareLinuxCopyCommand = 'screen_share.linux_portal.copy_command';
  static const String screenShareDisplaysTab = 'screen_share.displays_tab';
  static const String screenShareWindowsTab = 'screen_share.windows_tab';
  static const String screenShareCrispTextHint = 'screen_share.crisp_text_hint';
  static const String screenShareWaylandWaiting = 'screen_share.wayland_waiting';
  static const String screenShareAndroidDenied = 'screen_share.android_denied';
  static const String screenShareZoomReset = 'screen_share.zoom_reset';
  static const String screenShareBackToGrid = 'screen_share.back_to_grid';
  static const String screenShareLocalSharingBanner = 'screen_share.local_sharing_banner';
  static const String screenShareDegradedLowFps = 'screen_share.degraded_low_fps';
  static const String screenShareNoWindowsOpen = 'screen_share.no_windows_open';
  static const String workspaceEmptySelectPrompt = 'workspace.empty.select_prompt';

  // Phase 4 E2EE/SFrame, Encrypted SQLite/Backup/LAN QR, Low Storage & Telemetry (`screen-specs.md` §6.4)
  static const String e2eeToggleTitle = 'e2ee.toggle.title';
  static const String e2eeToggleSubtitle = 'e2ee.toggle.subtitle';
  static const String e2eeEnableConfirmTitle = 'e2ee.enable.confirm_title';
  static const String e2eeEnableConfirmBody = 'e2ee.enable.confirm_body';
  static const String e2eeEnableConfirmAction = 'e2ee.enable.confirm_action';
  static const String e2eeBadgeLabel = 'e2ee.badge.label';
  static const String e2eeSframeBadgeLabel = 'e2ee.sframe.badge_label';
  static const String e2eeSframeTooltip = 'e2ee.sframe.tooltip';
  static const String e2eeSafetyNumberTitle = 'e2ee.safety_number.title';
  static const String e2eeSafetyNumberVerified = 'e2ee.safety_number.verified';
  static const String e2eeSafetyNumberUnverified = 'e2ee.safety_number.unverified';
  static const String e2eeSafetyNumberMarkVerified = 'e2ee.safety_number.mark_verified';
  static const String e2eeSafetyNumberScanCompare = 'e2ee.safety_number.scan_compare';
  static const String e2eeSafetyNumberCompareHint = 'e2ee.safety_number.compare_hint';
  static const String e2eeSafetyNumberCompareAction = 'e2ee.safety_number.compare_action';
  static const String e2eeSafetyNumberMatched = 'e2ee.safety_number.matched';
  static const String e2eeSafetyNumberMismatch = 'e2ee.safety_number.mismatch';
  static const String e2eeSafetyNumberEmpty = 'e2ee.safety_number.empty';
  static const String e2eeSafetyNumberWaitingMembers = 'e2ee.safety_number.waiting_members';
  static const String e2eeKeyChangeBanner = 'e2ee.key_change.banner';
  static const String e2eeKeyChangeVerifyAction = 'e2ee.key_change.verify_action';
  static const String e2eeKeyChangeAcceptAction = 'e2ee.key_change.accept_action';
  static const String e2eeDesyncPlaceholder = 'e2ee.desync.placeholder';
  static const String e2eeDesyncHint = 'e2ee.desync.hint';
  static const String e2eeDesyncRetryAction = 'e2ee.desync.retry_action';
  static const String e2eeDesyncRetrying = 'e2ee.desync.retrying';
  static const String storageSecurityTitle = 'storage.security.title';
  static const String storageDbEncryptedLabel = 'storage.db.encrypted_label';
  static const String storageDbUnencryptedLabel = 'storage.db.unencrypted_label';
  static const String storageDbEncryptAction = 'storage.db.encrypt_action';
  static const String storageDbMigratingProgress = 'storage.db.migrating_progress';
  static const String storageDbUnlockTitle = 'storage.db.unlock_title';
  static const String storageDbUnlockAction = 'storage.db.unlock_action';
  static const String backupWizardTitle = 'backup.wizard.title';
  static const String backupTabExport = 'backup.tab.export';
  static const String backupTabImport = 'backup.tab.import';
  static const String backupPassphraseLabel = 'backup.passphrase.label';
  static const String backupPassphraseConfirmLabel = 'backup.passphrase.confirm_label';
  static const String backupPassphraseWarning = 'backup.passphrase.warning';
  static const String backupInvalidPassphrase = 'backup.passphrase.invalid';
  static const String backupStrengthWeak = 'backup.passphrase.strength_weak';
  static const String backupStrengthMedium = 'backup.passphrase.strength_medium';
  static const String backupStrengthStrong = 'backup.passphrase.strength_strong';
  static const String backupExportStart = 'backup.export.start';
  static const String backupImportStart = 'backup.import.start';
  static const String backupEmptyHint = 'backup.empty_hint';
  static const String backupDoneSummary = 'backup.done_summary';
  static const String lanTransferTitle = 'lan.transfer.title';
  static const String lanTransferSendRole = 'lan.transfer.send_role';
  static const String lanTransferReceiveRole = 'lan.transfer.receive_role';
  static const String lanTransferSasLabel = 'lan.transfer.sas_label';
  static const String lanTransferWaitingPeer = 'lan.transfer.waiting_peer';
  static const String lanTransferSasConfirm = 'lan.transfer.sas_confirm';
  static const String lanTransferSasReject = 'lan.transfer.sas_reject';
  static const String lanTransferSasMismatch = 'lan.transfer.sas_mismatch';
  static const String lanTransferChunkProgress = 'lan.transfer.chunk_progress';
  static const String lanTransferInterrupted = 'lan.transfer.interrupted';
  static const String lanTransferResumeAction = 'lan.transfer.resume_action';
  static const String lanTransferRollbackAction = 'lan.transfer.rollback_action';
  static const String lanTransferRollbackDone = 'lan.transfer.rollback_done';
  static const String storageLowBannerTitle = 'storage.low.banner_title';
  static const String storageLowKeepTextNotice = 'storage.low.keep_text_notice';
  static const String storageLowClearCacheAction = 'storage.low.clear_cache_action';
  static const String storageLowCacheClearedNotice = 'storage.low.cache_cleared_notice';
  static const String storageLowCacheEmptyHint = 'storage.low.cache_empty_hint';
  static const String telemetryOptInTitle = 'telemetry.opt_in.title';
  static const String telemetryOptInSubtitle = 'telemetry.opt_in.subtitle';
  static const String telemetryOptInOffLabel = 'telemetry.opt_in.off_label';
  static const String telemetryPreviewAction = 'telemetry.preview_action';
  static const String transportBadgeQuic = 'transport.badge.quic';
  static const String transportBadgeWss = 'transport.badge.wss';
  static const String transportSmartHeartbeatLabel = 'transport.smart_heartbeat_label';
  static const String mediaRegionAutoLabel = 'media.region.auto_label';
  static const String mediaRegionFailoverNotice = 'media.region.failover_notice';

  // Wave 5.1A Typed Conversation Preview keys (`message-preview-architecture.md` §5.1)
  static const String previewCallAudioCompleted = 'preview.call.audio.completed';
  static const String previewCallAudioMissed = 'preview.call.audio.missed';
  static const String previewCallAudioUnanswered = 'preview.call.audio.unanswered';
  static const String previewCallAudioCanceled = 'preview.call.audio.canceled';
  static const String previewCallAudioRejected = 'preview.call.audio.rejected';
  static const String previewCallVideoCompleted = 'preview.call.video.completed';
  static const String previewCallVideoMissed = 'preview.call.video.missed';
  static const String previewCallVideoUnanswered = 'preview.call.video.unanswered';
  static const String previewCallVideoCanceled = 'preview.call.video.canceled';
  static const String previewCallVideoRejected = 'preview.call.video.rejected';
  static const String previewCallGenericUnanswered = 'preview.call.generic.unanswered';
  static const String previewMediaImage = 'preview.media.image';
  static const String previewMediaVideo = 'preview.media.video';
  static const String previewMediaAudio = 'preview.media.audio';
  static const String previewMediaFilePrefix = 'preview.media.file_prefix';
  static const String previewMediaFileFallback = 'preview.media.file_fallback';
  static const String previewSysCreated = 'preview.sys.created';
  static const String previewSysUpdatedTitle = 'preview.sys.updated_title';
  static const String previewSysUpdatedFallback = 'preview.sys.updated_fallback';
  static const String previewSysMemberAdded = 'preview.sys.member_added';
  static const String previewSysMemberAddedFallback = 'preview.sys.member_added_fallback';
  static const String previewSysMemberRemoved = 'preview.sys.member_removed';
  static const String previewSysMemberRemovedFallback = 'preview.sys.member_removed_fallback';
  static const String previewSysRoleChanged = 'preview.sys.role_changed';
  static const String previewSysOther = 'preview.sys.other';
  static const String previewRevoked = 'preview.revoked';
  static const String previewE2eeEncrypted = 'preview.e2ee.encrypted';
  static const String previewMarkerSyncGap = 'preview.marker.sync_gap';
  static const String previewMarkerEpochReset = 'preview.marker.epoch_reset';
  static const String previewEmptyGroup = 'preview.empty.group';
  static const String previewEmptyDirect = 'preview.empty.direct';
  static const String previewUnknown = 'preview.unknown';

  static const Map<String, String> _defaultMessages = <String, String>{
    appTitle: 'Chat & Video Call',
    bootstrapReady: 'Client workspace ready',
    errorInvalidInput: 'Dữ liệu nhập không hợp lệ.',
    errorUnauthenticated: 'Phiên đăng nhập đã hết hạn, vui lòng đăng nhập lại.',
    errorSessionRevoked: 'Thiết bị này đã bị đăng xuất từ xa.',
    errorSessionCompromised: 'Phát hiện bất thường bảo mật, vui lòng đăng nhập lại.',
    errorForbidden: 'Bạn không có quyền thực hiện thao tác này.',
    errorSignupDisabled: 'Máy chủ chỉ cho phép đăng ký qua mã mời.',
    errorNotFound: 'Không tìm thấy nội dung yêu cầu.',
    errorConflict: 'Yêu cầu xung đột với trạng thái hiện tại.',
    errorRateLimited: 'Bạn thao tác quá nhanh, vui lòng thử lại sau.',
    errorPayloadTooLarge: 'Nội dung hoặc tệp vượt quá dung lượng cho phép.',
    errorImageDimensionsExceeded: 'Ảnh vượt quá kích thước điểm ảnh tối đa cho phép.',
    errorDailyQuotaExceeded: 'Bạn đã đạt hạn mức tải tệp 100 MB trong ngày.',
    errorMediaExpired: 'Tệp đã hết hạn lưu trữ trên máy chủ.',
    infoSyncGapExpired: 'Một số tin nhắn cũ hơn thời hạn lưu trữ máy chủ đã được bỏ qua.',
    infoSyncEpochReset: 'Lịch sử đồng bộ đã được khôi phục về mốc mới nhất từ máy chủ.',
    errorUpgradeRequired: 'Vui lòng cập nhật ứng dụng lên phiên bản mới hơn.',
    errorRoomCapacityReached: 'Phòng gọi đã đạt giới hạn tối đa 16 người.',
    errorServiceUnavailable: 'Máy chủ đang bận hoặc bảo trì, vui lòng thử lại.',
    errorInternal: 'Đã xảy ra lỗi hệ thống, vui lòng thử lại sau.',
  };

  static const Map<String, String> _englishMessages = <String, String>{
    appTitle: 'Chat & Video Call',
    bootstrapReady: 'Client workspace ready',
    errorInvalidInput: 'Invalid input.',
    errorUnauthenticated: 'Session expired, please sign in again.',
    errorSessionRevoked: 'This device session has been revoked remotely.',
    errorSessionCompromised: 'Security anomaly detected, please sign in again.',
    errorForbidden: 'You do not have permission to perform this action.',
    errorSignupDisabled: 'Registration requires an invite code.',
    errorNotFound: 'Requested resource not found.',
    errorConflict: 'Request conflicts with current state.',
    errorRateLimited: 'Too many requests, please retry later.',
    errorPayloadTooLarge: 'Content or file exceeds allowed size.',
    errorImageDimensionsExceeded: 'Image dimensions exceed maximum allowed pixels.',
    errorDailyQuotaExceeded: 'Daily 100 MB upload quota exceeded.',
    errorMediaExpired: 'Media file has expired on the server.',
    infoSyncGapExpired: 'Older messages outside server retention window were skipped.',
    infoSyncEpochReset: 'Sync timeline was reset to the latest server checkpoint.',
    errorUpgradeRequired: 'Please upgrade to a newer app version.',
    errorRoomCapacityReached: 'Call room has reached the 16-participant limit.',
    errorServiceUnavailable: 'Server is busy or under maintenance, please retry.',
    errorInternal: 'System error occurred, please try again later.',
  };

  static String resolve(String key, {String locale = localeVi}) {
    if (L10nMediaMessages.supports(key)) {
      return L10nMediaMessages.resolve(key, locale: locale);
    }
    if (locale == localeEn) {
      return L10nPhase2Messages.en[key] ??
          L10nPhase3Messages.en[key] ??
          L10nPhase4Messages.en[key] ??
          L10nPreviewMessages.en[key] ??
          L10nStorageMessages.en[key] ??
          _englishMessages[key] ??
          L10nPhase2Messages.vi[key] ??
          L10nPhase3Messages.vi[key] ??
          L10nPhase4Messages.vi[key] ??
          L10nPreviewMessages.vi[key] ??
          L10nStorageMessages.vi[key] ??
          _defaultMessages[key] ??
          _englishMessages[errorInternal]!;
    }
    return L10nPhase2Messages.vi[key] ??
        L10nPhase3Messages.vi[key] ??
        L10nPhase4Messages.vi[key] ??
        L10nPreviewMessages.vi[key] ??
        L10nStorageMessages.vi[key] ??
        _defaultMessages[key] ??
        _defaultMessages[errorInternal]!;
  }

  /// Resolves a template key replacing `{name}` placeholders cleanly.
  static String resolveParams(
    String key,
    Map<String, String> params, {
    String locale = localeVi,
  }) {
    var resolved = resolve(key, locale: locale);
    for (final entry in params.entries) {
      resolved = resolved.replaceAll('{${entry.key}}', entry.value);
    }
    return resolved;
  }
}
