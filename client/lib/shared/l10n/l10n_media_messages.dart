import 'package:chat_client/shared/l10n/l10n_keys.dart';

/// Bilingual (VI + EN) labels for Media Attachment M1 (picker, staging tray, bubble, lightbox).
abstract final class L10nMediaMessages {
  static const String pickerTitle = 'media.picker.title';
  static const String pickerVisualMedia = 'media.picker.visual_media';
  static const String pickerDocument = 'media.picker.document';
  static const String pickerCapturePhoto = 'media.picker.capture_photo';
  static const String pickerLimitNote = 'media.picker.limit_note';

  static const String stagingOriginalQuality = 'media.staging.original_quality';
  static const String stagingE2eeM1Note = 'media.staging.e2ee_m1_note';
  static const String stagingRemoveTooltip = 'media.staging.remove_tooltip';
  static const String stagingCaptionHint = 'media.staging.caption_hint';

  static const String errorTooLarge = 'media.error.too_large';
  static const String errorForbiddenExtension = 'media.error.forbidden_extension';
  static const String errorPermissionDenied = 'media.error.permission_denied';
  static const String errorUnavailable = 'media.error.unavailable';
  static const String errorInvalidFile = 'media.error.invalid_file';
  static const String errorDownloadFailed = 'media.error.download_failed';

  static const String bubbleLoading = 'media.bubble.loading';
  static const String bubbleCancelTransfer = 'media.bubble.cancel_transfer';
  static const String bubbleRetry = 'media.bubble.retry';
  static const String bubbleTapToLoad = 'media.bubble.tap_to_load';
  static const String bubbleDownloadFailed = 'media.bubble.download_failed';
  static const String bubbleDownloaded = 'media.bubble.downloaded';
  static const String bubbleDefaultFileName = 'media.bubble.default_file_name';

  static const String actionSave = 'media.action.save';
  static const String actionShare = 'media.action.share';
  static const String actionOpenExternal = 'media.action.open_external';
  static const String actionClose = 'media.action.close';

  static const String lightboxSaved = 'media.lightbox.saved';
  static const String lightboxActionFailed = 'media.lightbox.action_failed';
  static const String fileReadyHint = 'media.file.ready_hint';
  static const String multiDropSingleNotice = 'media.dnd.single_notice';

  static const Map<String, String> vi = <String, String>{
    pickerTitle: 'Đính kèm tệp',
    pickerVisualMedia: 'Ảnh & Video',
    pickerDocument: 'Tệp tài liệu',
    pickerCapturePhoto: 'Chụp ảnh',
    pickerLimitNote: 'Tối đa 25 MB/tệp · Hạn mức 100 MB/ngày',
    stagingOriginalQuality: 'Gửi ảnh gốc (không nén)',
    stagingE2eeM1Note: 'Phòng E2EE: tệp nhị phân sẽ mã hóa hoàn toàn từ M3',
    stagingRemoveTooltip: 'Gỡ tệp đính kèm',
    stagingCaptionHint: 'Thêm chú thích...',
    errorTooLarge: 'Tệp vượt quá giới hạn tối đa 25 MB.',
    errorForbiddenExtension: 'Định dạng tệp bị chặn vì lý do bảo mật.',
    errorPermissionDenied: 'Cần cấp quyền truy cập thư viện ảnh, tệp hoặc máy ảnh.',
    errorUnavailable: 'Tính năng này không khả dụng trên thiết bị hiện tại.',
    errorInvalidFile: 'Tệp đính kèm không hợp lệ.',
    errorDownloadFailed: 'Không thể tải tệp đính kèm.',
    bubbleLoading: 'Đang tải ảnh...',
    bubbleCancelTransfer: 'Hủy truyền tải',
    bubbleRetry: 'Thử lại',
    bubbleTapToLoad: 'Chạm để xem ảnh',
    bubbleDownloadFailed: 'Không thể tải ảnh',
    bubbleDownloaded: 'Đã tải về máy',
    bubbleDefaultFileName: 'Tệp đính kèm',
    actionSave: 'Lưu',
    actionShare: 'Chia sẻ',
    actionOpenExternal: 'Mở ngoài',
    actionClose: 'Đóng',
    lightboxSaved: 'Đã lưu tệp thành công.',
    lightboxActionFailed: 'Không thể hoàn tất thao tác trên thiết bị này.',
    fileReadyHint: 'Tệp đã sẵn sàng để lưu, chia sẻ hoặc mở bằng ứng dụng ngoài.',
    multiDropSingleNotice: 'Chỉ nhận tệp đầu tiên ở phiên bản M1.',
  };

  static const Map<String, String> en = <String, String>{
    pickerTitle: 'Attach media',
    pickerVisualMedia: 'Photos & Videos',
    pickerDocument: 'Documents',
    pickerCapturePhoto: 'Take Photo',
    pickerLimitNote: 'Max 25 MB/file · 100 MB/day quota',
    stagingOriginalQuality: 'Send original quality (uncompressed)',
    stagingE2eeM1Note: 'E2EE room: binary files will be end-to-end encrypted in M3',
    stagingRemoveTooltip: 'Remove attachment',
    stagingCaptionHint: 'Add a caption...',
    errorTooLarge: 'File exceeds the 25 MB maximum size limit.',
    errorForbiddenExtension: 'This file format is blocked for security reasons.',
    errorPermissionDenied: 'Permission is required to access media, files, or camera.',
    errorUnavailable: 'This action is unavailable on the current device.',
    errorInvalidFile: 'Attachment file is invalid.',
    errorDownloadFailed: 'Could not download attachment.',
    bubbleLoading: 'Loading image...',
    bubbleCancelTransfer: 'Cancel transfer',
    bubbleRetry: 'Retry',
    bubbleTapToLoad: 'Tap to load image',
    bubbleDownloadFailed: 'Could not load image',
    bubbleDownloaded: 'Downloaded',
    bubbleDefaultFileName: 'Attachment',
    actionSave: 'Save',
    actionShare: 'Share',
    actionOpenExternal: 'Open externally',
    actionClose: 'Close',
    lightboxSaved: 'File saved successfully.',
    lightboxActionFailed: 'Could not complete action on this device.',
    fileReadyHint: 'File is ready to save, share, or open with an external app.',
    multiDropSingleNotice: 'Only the first file is attached in M1.',
  };

  static String resolve(String key, {String locale = L10nKeys.localeVi}) {
    if (locale == L10nKeys.localeEn) {
      return en[key] ?? vi[key] ?? L10nKeys.resolve(L10nKeys.errorInternal, locale: locale);
    }
    return vi[key] ?? en[key] ?? L10nKeys.resolve(L10nKeys.errorInternal);
  }
}
