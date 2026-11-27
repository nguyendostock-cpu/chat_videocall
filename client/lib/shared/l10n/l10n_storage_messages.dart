/// Bilingual (VI + EN) storage management, 3-tier warning, and cleanup consent messages
/// aligned with `docs/03-system-design/client-storage-management-review.md` (§2.4 & §3).
abstract final class L10nStorageMessages {
  static const String errorInsufficientHeadroom = 'error.storage.insufficient_headroom';

  static const String alertInfoTitle = 'storage.alert.info.title';
  static const String alertInfoBody = 'storage.alert.info.body';
  static const String alertWarningTitle = 'storage.alert.warning.title';
  static const String alertWarningBody = 'storage.alert.warning.body';
  static const String alertCriticalCompact = 'storage.alert.critical.compact';
  static const String alertActionReviewAndFree = 'storage.alert.action.review_free';
  static const String alertActionChooseItems = 'storage.alert.action.choose_items';
  static const String alertActionDismiss24h = 'storage.alert.action.dismiss_24h';
  static const String probeFallbackNotice = 'storage.probe.fallback_notice';

  static const String cleanupDialogTitle = 'storage.cleanup.dialog.title';
  static const String cleanupDialogSubtitle = 'storage.cleanup.dialog.subtitle';
  static const String cleanupItemTempTitle = 'storage.cleanup.item.temp.title';
  static const String cleanupItemTempSubtitle = 'storage.cleanup.item.temp.subtitle';
  static const String cleanupItemRecoverableTitle = 'storage.cleanup.item.recoverable.title';
  static const String cleanupItemRecoverableSubtitle = 'storage.cleanup.item.recoverable.subtitle';
  static const String cleanupItemLocalOnlyTitle = 'storage.cleanup.item.local_only.title';
  static const String cleanupItemLocalOnlyWarning = 'storage.cleanup.item.local_only.warning';
  static const String cleanupActionBackupFirst = 'storage.cleanup.action.backup_first';
  static const String cleanupItemSqliteTitle = 'storage.cleanup.item.sqlite.title';
  static const String cleanupItemSqliteSubtitle = 'storage.cleanup.item.sqlite.subtitle';
  static const String cleanupLiveSummary = 'storage.cleanup.live_summary';
  static const String cleanupConfirmAction = 'storage.cleanup.action.confirm';
  static const String cleanupDestructiveTitle = 'storage.cleanup.destructive.title';
  static const String cleanupDestructiveBody = 'storage.cleanup.destructive.body';
  static const String cleanupDestructiveConfirm = 'storage.cleanup.destructive.confirm';
  static const String cleanupDoneNotice = 'storage.cleanup.done_notice';
  static const String cleanupSecurityCardTitle = 'storage.cleanup.security_card.title';
  static const String cleanupSecurityCardSubtitle = 'storage.cleanup.security_card.subtitle';
  static const String lanTransferCardSubtitle = 'storage.lan_transfer.card_subtitle';
  static const String dbEncryptConfirmBody = 'storage.db.encrypt_confirm_body';
  static const String dbEncryptedSummary = 'storage.db.encrypted_summary';
  static const String dbUnencryptedSummary = 'storage.db.unencrypted_summary';
  static const String backupFileLabel = 'storage.backup.file_label';
  static const String actionRetry = 'storage.action.retry';

  // Wave 5.2 S-Phase 2 Dashboard, Policy, Per-Room Cleanup & SQLite Labels
  static const String dashboardTitle = 'storage.dashboard.title';
  static const String dashboardSubtitle = 'storage.dashboard.subtitle';
  static const String dashboardNavShort = 'storage.dashboard.nav_short';
  static const String actionFreeSpace = 'storage.action.free_space';
  static const String actionOptimizeSqlite = 'storage.action.optimize_sqlite';
  static const String actionOptimizingSqlite = 'storage.action.optimizing_sqlite';
  static const String sqliteReclaimedSummary = 'storage.sqlite.reclaimed_summary';
  static const String breakdownTitle = 'storage.breakdown.title';
  static const String breakdownAppUsed = 'storage.breakdown.app_used';
  static const String breakdownProbeSource = 'storage.breakdown.probe_source';
  static const String groupSqlite = 'storage.breakdown.group.sqlite';
  static const String groupImages = 'storage.breakdown.group.images';
  static const String groupVideos = 'storage.breakdown.group.videos';
  static const String groupAudio = 'storage.breakdown.group.audio';
  static const String groupDocuments = 'storage.breakdown.group.documents';
  static const String groupTempOrphans = 'storage.breakdown.group.temp_orphans';
  static const String badgeRecoverable14d = 'storage.breakdown.badge.recoverable_14d';
  static const String badgeLocalOnly14d = 'storage.breakdown.badge.local_only_14d';
  static const String breakdownEmpty = 'storage.breakdown.empty';
  static const String breakdownError = 'storage.breakdown.error';
  static const String policyTitle = 'storage.policy.title';
  static const String policyQuotaLabel = 'storage.policy.quota_label';
  static const String policyAutoCleanTitle = 'storage.policy.auto_clean.title';
  static const String policyAutoCleanSubtitle = 'storage.policy.auto_clean.subtitle';
  static const String policySaving = 'storage.policy.saving';
  static const String perRoomTitle = 'storage.per_room.title';
  static const String perRoomEmpty = 'storage.per_room.empty';
  static const String perRoomItemMeta = 'storage.per_room.item_meta';
  static const String perRoomCleanAction = 'storage.per_room.clean_action';
  static const String perRoomFilterLabel = 'storage.per_room.filter_label';

  static const Map<String, String> vi = <String, String>{
    errorInsufficientHeadroom: 'Bộ nhớ trống thiết bị không đủ cho thao tác này. '
        'Hãy giải phóng thêm dung lượng rồi thử lại.',
    alertInfoTitle: 'Dung lượng trống sắp xuống thấp (còn {freeSize} < 500 MB)',
    alertInfoBody: 'Ứng dụng không tự xóa tệp khi chưa có xác nhận của bạn. '
        'Bạn có thể xem và chọn mục giải phóng.',
    alertWarningTitle: 'Cảnh báo dung lượng trống thấp (còn {freeSize} < 200 MB)',
    alertWarningBody:
        'Cần thêm chỗ trống để sao lưu & mã hóa CSDL. Toàn bộ tin nhắn chữ được bảo toàn 100%.',
    alertCriticalCompact: 'Bộ nhớ cực thấp ({freeSize} < 50 MB) — Chọn giải phóng',
    alertActionReviewAndFree: 'Xem & Chọn giải phóng',
    alertActionChooseItems: 'Chọn mục giải phóng...',
    alertActionDismiss24h: 'Ẩn 24 giờ',
    probeFallbackNotice:
        'Không đo được dung lượng trống trực tiếp từ hệ điều hành (đang dùng chế độ dự phòng).',
    cleanupDialogTitle: 'Chọn mục giải phóng dung lượng',
    cleanupDialogSubtitle:
        'Chỉ các mục bạn chọn mới được dọn. Toàn bộ tin nhắn chữ & FTS5 được bảo toàn 100%.',
    cleanupItemTempTitle: 'Tệp tạm, .part, media_staging (> 1 giờ) & ảnh thu nhỏ',
    cleanupItemTempSubtitle: 'An toàn 100% — tự tạo lại khi cần ({size})',
    cleanupItemRecoverableTitle: 'Ảnh & tệp còn trên máy chủ (< 14 ngày)',
    cleanupItemRecoverableSubtitle: 'Có thể tải lại bất cứ lúc nào ({size})',
    cleanupItemLocalOnlyTitle: 'Ảnh & tệp đã hết hạn trên máy chủ (>= 14 ngày)',
    cleanupItemLocalOnlyWarning: 'Cảnh báo: Xóa là mất vĩnh viễn! ({size})',
    cleanupActionBackupFirst: 'Sao lưu trước',
    cleanupItemSqliteTitle: 'Nén & tối ưu CSDL SQLite tại chỗ',
    cleanupItemSqliteSubtitle: 'Bảo toàn 100% tin nhắn chữ & FTS5 ({size})',
    cleanupLiveSummary: 'Sẽ giải phóng ~{size}. Toàn bộ tin nhắn chữ được bảo toàn 100%.',
    cleanupConfirmAction: 'Giải phóng ngay',
    cleanupDestructiveTitle: 'Xác nhận xóa vĩnh viễn tệp >= 14 ngày?',
    cleanupDestructiveBody:
        'Ảnh và tệp đã hết hạn trên máy chủ (>= 14 ngày) không thể tải lại sau khi xóa. '
            'Toàn bộ tin nhắn chữ vẫn được bảo toàn 100%.',
    cleanupDestructiveConfirm: 'Tôi hiểu, xóa vĩnh viễn',
    cleanupDoneNotice: 'Đã giải phóng {size}. Toàn bộ tin nhắn chữ được bảo toàn 100%.',
    cleanupSecurityCardTitle: 'Giải phóng bộ nhớ có chọn lọc',
    cleanupSecurityCardSubtitle:
        'Chọn tệp tạm, ảnh/tệp < 14 ngày hoặc tối ưu SQLite mà không ảnh hưởng tin nhắn chữ.',
    lanTransferCardSubtitle: 'Chuyển lịch sử > 30 ngày qua Wi-Fi nội bộ, hỗ trợ nối lại tại 60%.',
    dbEncryptConfirmBody: 'Vui lòng giữ ứng dụng mở trong vài giây để mã hóa tại chỗ.',
    dbEncryptedSummary: '100% tin nhắn ({count}) & chỉ mục FTS5 được mã hóa page-level.',
    dbUnencryptedSummary:
        'Toàn bộ tin nhắn & chỉ mục FTS5 sẽ được mã hóa tại chỗ, giữ nguyên 100% lịch sử.',
    backupFileLabel: 'Tệp sao lưu (.cchatbak)',
    actionRetry: 'Thử lại',
    dashboardTitle: 'Quản lý dung lượng & Dữ liệu',
    dashboardSubtitle: 'Phân tích SQLite, bộ nhớ đệm media, hạn mức & dọn từng phòng.',
    dashboardNavShort: 'Quản lý dung lượng',
    actionFreeSpace: 'Giải phóng dung lượng...',
    actionOptimizeSqlite: 'Tối ưu CSDL SQLite (không xóa tin nhắn)',
    actionOptimizingSqlite: 'Đang tối ưu SQLite...',
    sqliteReclaimedSummary: 'Đã thu hồi {size} (WAL checkpoint: {wal}).',
    breakdownTitle: 'Phân tích dung lượng ứng dụng',
    breakdownAppUsed: 'Ứng dụng đang dùng {used} • Thiết bị còn {free}',
    breakdownProbeSource: 'Nguồn đo: {source}',
    groupSqlite: 'SQLite+WAL',
    groupImages: 'Hình ảnh',
    groupVideos: 'Video',
    groupAudio: 'Âm thanh',
    groupDocuments: 'Tài liệu',
    groupTempOrphans: 'Tệp tạm/mồ côi',
    badgeRecoverable14d: '< 14 ngày (khôi phục được): {size}',
    badgeLocalOnly14d: '>= 14 ngày (chỉ còn trên máy): {size}',
    breakdownEmpty: 'Chưa có dữ liệu bộ nhớ đệm.',
    breakdownError: 'Không tải được phân tích dung lượng.',
    policyTitle: 'Hạn mức đệm & Tự động dọn',
    policyQuotaLabel: 'Hạn mức đệm mềm media',
    policyAutoCleanTitle: 'Tự dọn ảnh & tệp < 14 ngày khi vượt hạn mức',
    policyAutoCleanSubtitle:
        'Mặc định tắt (luôn hỏi trước khi giải phóng). Không bao giờ xóa tin nhắn chữ hay >= 14 ngày.',
    policySaving: 'Đang lưu chính sách...',
    perRoomTitle: 'Dung lượng theo cuộc trò chuyện',
    perRoomEmpty: 'Không có tệp media cục bộ theo từng phòng.',
    perRoomItemMeta: '{count} tệp • < 14d: {rec} • >= 14d: {local}',
    perRoomCleanAction: 'Dọn phòng...',
    perRoomFilterLabel: 'Lọc dọn riêng phòng: {room}',
  };

  static const Map<String, String> en = <String, String>{
    errorInsufficientHeadroom:
        'Not enough free device storage for this operation. Free up space and try again.',
    alertInfoTitle: 'Device storage is getting low ({freeSize} < 500 MB free)',
    alertInfoBody:
        'The app never deletes files without your confirmation. Review and choose items to free.',
    alertWarningTitle: 'Low storage warning ({freeSize} < 200 MB free)',
    alertWarningBody:
        'Extra headroom is needed for backup & DB encryption. 100% of text messages are preserved.',
    alertCriticalCompact: 'Critical storage ({freeSize} < 50 MB) — Free up',
    alertActionReviewAndFree: 'Review & Free Space',
    alertActionChooseItems: 'Choose items to free...',
    alertActionDismiss24h: 'Dismiss 24h',
    probeFallbackNotice:
        'Unable to read free disk space directly from the OS (using fallback mode).',
    cleanupDialogTitle: 'Choose items to free space',
    cleanupDialogSubtitle:
        'Only selected items will be removed. 100% of text messages & FTS5 search stay intact.',
    cleanupItemTempTitle: 'Temporary files, .part, media_staging (> 1h) & thumbnails',
    cleanupItemTempSubtitle: '100% safe — recreated automatically when needed ({size})',
    cleanupItemRecoverableTitle: 'Photos & files still on server (< 14 days)',
    cleanupItemRecoverableSubtitle: 'Can be re-downloaded anytime ({size})',
    cleanupItemLocalOnlyTitle: 'Photos & files expired on server (>= 14 days)',
    cleanupItemLocalOnlyWarning: 'Warning: Deleting causes permanent loss! ({size})',
    cleanupActionBackupFirst: 'Backup first',
    cleanupItemSqliteTitle: 'Compact & optimize SQLite database in place',
    cleanupItemSqliteSubtitle: 'Preserves 100% of text messages & FTS5 ({size})',
    cleanupLiveSummary: 'Will free ~{size}. 100% of text messages are preserved.',
    cleanupConfirmAction: 'Free up space',
    cleanupDestructiveTitle: 'Confirm permanent deletion of >= 14 day files?',
    cleanupDestructiveBody:
        'Photos and files expired on the server (>= 14 days) cannot be re-downloaded once '
            'deleted. 100% of text messages remain preserved.',
    cleanupDestructiveConfirm: 'I understand, delete permanently',
    cleanupDoneNotice: 'Freed {size}. 100% of text messages were preserved.',
    cleanupSecurityCardTitle: 'Selective storage cleanup',
    cleanupSecurityCardSubtitle:
        'Clean temp files, < 14 day media, or compact SQLite while keeping all text messages.',
    lanTransferCardSubtitle:
        'Transfer > 30 days of history over local Wi-Fi, with resume support at 60%.',
    dbEncryptConfirmBody: 'Please keep the app open for a few seconds to encrypt in place.',
    dbEncryptedSummary: '100% of messages ({count}) & FTS5 index are page-level encrypted.',
    dbUnencryptedSummary:
        'All messages & FTS5 index will be encrypted in place, preserving 100% of history.',
    backupFileLabel: 'Backup file (.cchatbak)',
    actionRetry: 'Retry',
    dashboardTitle: 'Storage & Data Management',
    dashboardSubtitle: 'Inspect SQLite, media cache, soft quota & per-room cleanup.',
    dashboardNavShort: 'Manage storage',
    actionFreeSpace: 'Free up space...',
    actionOptimizeSqlite: 'Optimize SQLite database (keeps messages)',
    actionOptimizingSqlite: 'Optimizing SQLite...',
    sqliteReclaimedSummary: 'Reclaimed {size} (WAL checkpoint: {wal}).',
    breakdownTitle: 'App storage breakdown',
    breakdownAppUsed: 'App using {used} • Device free {free}',
    breakdownProbeSource: 'Probe: {source}',
    groupSqlite: 'SQLite+WAL',
    groupImages: 'Images',
    groupVideos: 'Videos',
    groupAudio: 'Audio',
    groupDocuments: 'Documents',
    groupTempOrphans: 'Temp/orphans',
    badgeRecoverable14d: '< 14 days (recoverable): {size}',
    badgeLocalOnly14d: '>= 14 days (local only): {size}',
    breakdownEmpty: 'No cached storage data yet.',
    breakdownError: 'Failed to load storage breakdown.',
    policyTitle: 'Cache quota & Auto-cleanup',
    policyQuotaLabel: 'Soft media cache quota',
    policyAutoCleanTitle: 'Auto-clean < 14 day media over quota',
    policyAutoCleanSubtitle:
        'Off by default (always ask before freeing). Never deletes text messages or >= 14d files.',
    policySaving: 'Saving policy...',
    perRoomTitle: 'Storage by conversation',
    perRoomEmpty: 'No locally cached media per conversation.',
    perRoomItemMeta: '{count} files • < 14d: {rec} • >= 14d: {local}',
    perRoomCleanAction: 'Clean room...',
    perRoomFilterLabel: 'Filtering cleanup for room: {room}',
  };
}
