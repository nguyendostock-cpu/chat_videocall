import 'package:chat_client/shared/l10n/l10n_keys.dart';

/// Bilingual (VI + EN) labels for Media Attachment M1/M2 (picker, DnD, tray, avatar, lightbox).
abstract final class L10nMediaMessages {
  static const String pickerTitle = 'media.picker.title';
  static const String pickerVisualMedia = 'media.picker.visual_media';
  static const String pickerDocument = 'media.picker.document';
  static const String pickerCapturePhoto = 'media.picker.capture_photo';
  static const String pickerLimitNote = 'media.picker.limit_note';

  static const String stagingOriginalQuality = 'media.staging.original_quality';
  static const String stagingE2eeM1Note = 'media.staging.e2ee_m1_note';
  static const String stagingE2eeActiveNote = stagingE2eeM1Note;
  static const String stagingRemoveTooltip = 'media.staging.remove_tooltip';
  static const String stagingCaptionHint = 'media.staging.caption_hint';
  static const String stagingUploading = 'media.staging.uploading';
  static const String stagingTotalSizeLabel = 'media.staging.total_size';
  static const String stagingFilesUnit = 'media.staging.files_unit';

  static const String dndOverlayTitle = 'media.dnd.overlay_title';
  static const String dndOverlaySubtitle = 'media.dnd.overlay_subtitle';
  static const String multiDropSingleNotice = 'media.dnd.single_notice';
  static const String multiDropLimitNotice = 'media.dnd.limit_5_notice';

  static const String avatarChoosePhoto = 'media.avatar.choose_photo';
  static const String avatarRemovePhoto = 'media.avatar.remove_photo';
  static const String avatarLimitNote = 'media.avatar.limit_note';
  static const String avatarErrorFormat = 'media.avatar.error_format';
  static const String avatarErrorTooLarge = 'media.avatar.error_too_large';
  static const String profileDialogTitle = 'media.avatar.profile_dialog_title';
  static const String profileDisplayNameLabel = 'media.avatar.profile_display_name';
  static const String groupDialogTitle = 'media.avatar.group_dialog_title';
  static const String groupTitleLabel = 'media.avatar.group_title';
  static const String dialogCancel = 'media.dialog.cancel';
  static const String dialogSave = 'media.dialog.save';

  static const String composerInputHint = 'media.composer.input_hint';
  static const String composerSendTooltip = 'media.composer.send_tooltip';
  static const String composerSendDesktopTooltip = 'media.composer.send_desktop_tooltip';

  static const String errorTooLarge = 'media.error.too_large';
  static const String errorForbiddenExtension = 'media.error.forbidden_extension';
  static const String errorBlockedExecutable = 'media.error.blocked_executable';
  static const String errorPickerAlreadyActive = 'media.error.already_active';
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

  static const String inspectorSectionTitle = 'media.inspector.section_title';
  static const String inspectorEmptyTitle = 'media.inspector.empty_title';
  static const String inspectorTypeImage = 'media.inspector.type.image';
  static const String inspectorTypeVideo = 'media.inspector.type.video';
  static const String inspectorTypeAudio = 'media.inspector.type.audio';
  static const String inspectorTypeDocument = 'media.inspector.type.document';
  static const String inspectorTypeFile = 'media.inspector.type.file';

  static const String actionSave = 'media.action.save';
  static const String actionShare = 'media.action.share';
  static const String actionOpenExternal = 'media.action.open_external';
  static const String actionClose = 'media.action.close';

  static const String lightboxSaved = 'media.lightbox.saved';
  static const String lightboxActionFailed = 'media.lightbox.action_failed';
  static const String fileReadyHint = 'media.file.ready_hint';

  static const Map<String, String> vi = <String, String>{
    pickerTitle: 'Đính kèm tệp',
    pickerVisualMedia: 'Ảnh & Video',
    pickerDocument: 'Tệp tài liệu',
    pickerCapturePhoto: 'Chụp ảnh',
    pickerLimitNote: 'Tối đa 25 MB/tệp · Hạn mức 100 MB/ngày',
    stagingOriginalQuality: 'Gửi ảnh gốc (không nén)',
    stagingE2eeM1Note: 'Phòng E2EE: tệp & ảnh thu nhỏ được mã hóa đầu-cuối (ChaCha20-Poly1305)',
    stagingRemoveTooltip: 'Gỡ tệp đính kèm',
    stagingCaptionHint: 'Thêm chú thích...',
    stagingUploading: 'Đang tải tệp lên...',
    stagingTotalSizeLabel: 'Tổng dung lượng',
    stagingFilesUnit: 'tệp',
    dndOverlayTitle: 'Thả tệp vào đây để đính kèm',
    dndOverlaySubtitle: 'Tối đa 5 tệp/lần · 25 MB/tệp',
    multiDropSingleNotice: 'Chỉ nhận tệp đầu tiên ở phiên bản M1.',
    multiDropLimitNotice: 'Chỉ giữ tối đa 5 tệp/lần. Các tệp vượt quá đã được bỏ qua.',
    avatarChoosePhoto: 'Chọn ảnh...',
    avatarRemovePhoto: 'Gỡ ảnh',
    avatarLimitNote: 'Tối đa 5 MB · Chỉ hỗ trợ JPEG, PNG, WebP',
    avatarErrorFormat: 'Ảnh đại diện chỉ hỗ trợ định dạng JPEG, PNG hoặc WebP.',
    avatarErrorTooLarge: 'Ảnh đại diện vượt quá giới hạn tối đa 5 MB.',
    profileDialogTitle: 'Cập nhật hồ sơ',
    profileDisplayNameLabel: 'Tên hiển thị',
    groupDialogTitle: 'Cập nhật thông tin nhóm',
    groupTitleLabel: 'Tên nhóm',
    dialogCancel: 'Hủy',
    dialogSave: 'Lưu',
    composerInputHint: 'Nhập tin nhắn...',
    composerSendTooltip: 'Gửi',
    composerSendDesktopTooltip: 'Gửi (Enter · Shift+Enter xuống dòng)',
    errorTooLarge: 'Tệp vượt quá giới hạn tối đa 25 MB.',
    errorForbiddenExtension: 'Định dạng tệp bị chặn vì lý do bảo mật.',
    errorBlockedExecutable: 'Định dạng tệp thực thi bị chặn vì lý do bảo mật.',
    errorPickerAlreadyActive: 'Trình chọn tệp đang mở, vui lòng hoàn tất thao tác hiện tại.',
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
    inspectorSectionTitle: 'Media & tệp gần đây',
    inspectorEmptyTitle: 'Chưa có ảnh hoặc tệp nào.',
    inspectorTypeImage: 'Ảnh',
    inspectorTypeVideo: 'Video',
    inspectorTypeAudio: 'Âm thanh',
    inspectorTypeDocument: 'Tài liệu',
    inspectorTypeFile: 'Tệp',
    actionSave: 'Lưu',
    actionShare: 'Chia sẻ',
    actionOpenExternal: 'Mở ngoài',
    actionClose: 'Đóng',
    lightboxSaved: 'Đã lưu tệp thành công.',
    lightboxActionFailed: 'Không thể hoàn tất thao tác trên thiết bị này.',
    fileReadyHint: 'Tệp đã sẵn sàng để lưu, chia sẻ hoặc mở bằng ứng dụng ngoài.',
  };

  static const Map<String, String> en = <String, String>{
    pickerTitle: 'Attach media',
    pickerVisualMedia: 'Photos & Videos',
    pickerDocument: 'Documents',
    pickerCapturePhoto: 'Take Photo',
    pickerLimitNote: 'Max 25 MB/file · 100 MB/day quota',
    stagingOriginalQuality: 'Send original quality (uncompressed)',
    stagingE2eeM1Note: 'E2EE room: files & thumbnails are end-to-end encrypted (ChaCha20-Poly1305)',
    stagingRemoveTooltip: 'Remove attachment',
    stagingCaptionHint: 'Add a caption...',
    stagingUploading: 'Uploading attachment...',
    stagingTotalSizeLabel: 'Total size',
    stagingFilesUnit: 'files',
    dndOverlayTitle: 'Drop files here to attach',
    dndOverlaySubtitle: 'Up to 5 files at once · 25 MB/file',
    multiDropSingleNotice: 'Only the first file is attached in M1.',
    multiDropLimitNotice: 'Maximum 5 files per batch. Extra files were ignored.',
    avatarChoosePhoto: 'Choose photo...',
    avatarRemovePhoto: 'Remove photo',
    avatarLimitNote: 'Max 5 MB · JPEG, PNG, WebP only',
    avatarErrorFormat: 'Avatar must be a JPEG, PNG, or WebP image.',
    avatarErrorTooLarge: 'Avatar exceeds the 5 MB maximum size limit.',
    profileDialogTitle: 'Update profile',
    profileDisplayNameLabel: 'Display name',
    groupDialogTitle: 'Update group info',
    groupTitleLabel: 'Group name',
    dialogCancel: 'Cancel',
    dialogSave: 'Save',
    composerInputHint: 'Type a message...',
    composerSendTooltip: 'Send',
    composerSendDesktopTooltip: 'Send (Enter · Shift+Enter for new line)',
    errorTooLarge: 'File exceeds the 25 MB maximum size limit.',
    errorForbiddenExtension: 'This file format is blocked for security reasons.',
    errorBlockedExecutable: 'Executable file format is blocked for security reasons.',
    errorPickerAlreadyActive: 'File picker is already active, please finish the current selection.',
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
    inspectorSectionTitle: 'Recent media & files',
    inspectorEmptyTitle: 'No photos or files yet.',
    inspectorTypeImage: 'Photo',
    inspectorTypeVideo: 'Video',
    inspectorTypeAudio: 'Audio',
    inspectorTypeDocument: 'Document',
    inspectorTypeFile: 'File',
    actionSave: 'Save',
    actionShare: 'Share',
    actionOpenExternal: 'Open externally',
    actionClose: 'Close',
    lightboxSaved: 'File saved successfully.',
    lightboxActionFailed: 'Could not complete action on this device.',
    fileReadyHint: 'File is ready to save, share, or open with an external app.',
  };

  static bool supports(String key) => vi.containsKey(key) || en.containsKey(key);

  static String resolve(String key, {String locale = L10nKeys.localeVi}) {
    if (locale == L10nKeys.localeEn) {
      return en[key] ?? vi[key] ?? L10nKeys.resolve(L10nKeys.errorInternal, locale: locale);
    }
    return vi[key] ?? en[key] ?? L10nKeys.resolve(L10nKeys.errorInternal);
  }
}
