/// Localization keys aligned 1:1 with `api-design.md` §5 (`user_hint_key`).
abstract final class L10nKeys {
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
  static const String errorMediaExpired = 'error.media.expired';
  static const String infoSyncGapExpired = 'info.sync.gap_expired';
  static const String infoSyncEpochReset = 'info.sync.epoch_reset';
  static const String errorUpgradeRequired = 'error.app.upgrade_required';
  static const String errorRoomCapacityReached = 'error.call.room_capacity_reached';
  static const String errorServiceUnavailable = 'error.common.service_unavailable';
  static const String errorInternal = 'error.common.internal';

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

  static String resolve(String key) {
    return _defaultMessages[key] ?? _defaultMessages[errorInternal]!;
  }
}
