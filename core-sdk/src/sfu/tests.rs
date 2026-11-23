use super::{
    DEFAULT_VIEWPORT_DEBOUNCE_MS, MAX_VISIBLE_TILES_DESKTOP, MAX_VISIBLE_TILES_MOBILE,
    SCREEN_SHARE_CONTENT_HINT, SCREEN_SHARE_MAX_BITRATE_KBPS, SCREEN_SHARE_MAX_FPS,
    SCREEN_SHARE_MIN_BITRATE_KBPS, SCREEN_SHARE_MIN_FPS, SFU_MAX_DOWNLOAD_KBPS,
    SFU_MAX_UPLOAD_KBPS, ScreenShareProfile, SfuBandwidthBudget, SfuViewportProfile,
};

#[test]
fn sfu_bandwidth_budget_matches_phase3_viewport_and_bitrate_caps() {
    // Arrange & Act
    let mobile = SfuBandwidthBudget::for_profile(SfuViewportProfile::Mobile);
    let desktop = SfuBandwidthBudget::for_profile(SfuViewportProfile::Desktop);
    let share = ScreenShareProfile::default();

    // Assert
    assert_eq!(mobile.max_visible_tiles, MAX_VISIBLE_TILES_MOBILE);
    assert_eq!(desktop.max_visible_tiles, MAX_VISIBLE_TILES_DESKTOP);
    assert_eq!(mobile.viewport_debounce_ms, DEFAULT_VIEWPORT_DEBOUNCE_MS);
    assert_eq!(mobile.max_upload_kbps, SFU_MAX_UPLOAD_KBPS);
    assert_eq!(mobile.max_download_kbps, SFU_MAX_DOWNLOAD_KBPS);
    assert_eq!(share.content_hint, SCREEN_SHARE_CONTENT_HINT);
    assert_eq!(share.min_fps, SCREEN_SHARE_MIN_FPS);
    assert_eq!(share.max_fps, SCREEN_SHARE_MAX_FPS);
    assert_eq!(share.min_bitrate_kbps, SCREEN_SHARE_MIN_BITRATE_KBPS);
    assert_eq!(share.max_bitrate_kbps, SCREEN_SHARE_MAX_BITRATE_KBPS);
}
