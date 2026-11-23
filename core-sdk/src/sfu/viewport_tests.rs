use crate::transport::CoreErrorCode;

use crate::sfu::{
    DEFAULT_VIEWPORT_DEBOUNCE_MS, MAX_VISIBLE_TILES_DESKTOP, MAX_VISIBLE_TILES_MOBILE,
    RemoteMediaStream, SFU_MAX_DOWNLOAD_KBPS, SFU_MAX_UPLOAD_KBPS, SfuViewportProfile,
    SvcLayerPreference, ViewportControlAction, ViewportController, ViewportTrackKind,
};

fn seed_streams(ctrl: &mut ViewportController, video_count: usize, include_screen: bool) {
    for i in 1..=video_count {
        ctrl.upsert_stream(
            RemoteMediaStream {
                consumer_id: format!("aud-c-{i}"),
                producer_id: format!("aud-p-{i}"),
                peer_user_id: format!("u-{i}"),
                kind: ViewportTrackKind::OpusAudio,
            },
            0,
        );
        ctrl.upsert_stream(
            RemoteMediaStream {
                consumer_id: format!("vid-c-{i}"),
                producer_id: format!("vid-p-{i}"),
                peer_user_id: format!("u-{i}"),
                kind: ViewportTrackKind::CameraVideo,
            },
            0,
        );
    }
    if include_screen {
        ctrl.upsert_stream(
            RemoteMediaStream {
                consumer_id: "scr-c-1".to_owned(),
                producer_id: "scr-p-1".to_owned(),
                peer_user_id: "u-99".to_owned(),
                kind: ViewportTrackKind::ScreenShare,
            },
            0,
        );
    }
}

#[test]
fn viewport_paginates_4_mobile_vs_9_desktop_prioritizes_speakers_and_uses_low180p() {
    // Arrange: 12 peers + 1 ScreenShare, top-4 speakers u-12..u-9
    let mut mobile = ViewportController::new("room-v", SfuViewportProfile::Mobile);
    seed_streams(&mut mobile, 12, true);
    mobile.set_active_speakers(
        vec![
            "u-12".to_owned(),
            "u-11".to_owned(),
            "u-10".to_owned(),
            "u-9".to_owned(),
            "u-8".to_owned(),
        ],
        10,
    );

    // Act
    let m_plan = mobile.current_plan();
    let mut desktop = mobile.clone();
    desktop.set_profile(SfuViewportProfile::Desktop, 20);
    let d_plan = desktop.current_plan();

    // Assert: Mobile shows 4 tiles (ScreenShare + top 3 speakers), Desktop shows up to 9 tiles
    assert_eq!(m_plan.page_size, MAX_VISIBLE_TILES_MOBILE);
    assert_eq!(m_plan.visible_video_producer_ids.len(), 4);
    assert_eq!(m_plan.visible_video_producer_ids[0], "scr-p-1");
    assert_eq!(m_plan.visible_video_producer_ids[1], "vid-p-12");
    assert_eq!(m_plan.visible_video_producer_ids[2], "vid-p-11");
    assert_eq!(m_plan.visible_video_producer_ids[3], "vid-p-10");
    assert_eq!(m_plan.active_audio_consumer_ids.len(), 12);
    assert!(m_plan.estimated_download_kbps <= SFU_MAX_DOWNLOAD_KBPS);
    assert!(
        m_plan
            .selected_layers
            .iter()
            .filter(|(id, _)| id != "scr-p-1")
            .all(|(_, layer)| *layer == SvcLayerPreference::Low180p)
    );

    assert_eq!(d_plan.page_size, MAX_VISIBLE_TILES_DESKTOP);
    assert!(d_plan.visible_video_producer_ids.len() <= 9);
    assert!(d_plan.estimated_download_kbps <= SFU_MAX_DOWNLOAD_KBPS);
}

#[test]
fn viewport_debounces_250ms_fast_swipes_coalescing_deltas_without_bursts() {
    // Arrange: debounce outside 200..=300 ms must fail
    assert_eq!(
        ViewportController::with_debounce_ms("r", SfuViewportProfile::Mobile, 150)
            .expect_err("too low")
            .code(),
        CoreErrorCode::InvalidInput
    );
    assert_eq!(
        ViewportController::with_debounce_ms("r", SfuViewportProfile::Mobile, 350)
            .expect_err("too high")
            .code(),
        CoreErrorCode::InvalidInput
    );

    let mut ctrl = ViewportController::new("room-swipe", SfuViewportProfile::Mobile);
    assert_eq!(ctrl.debounce_ms(), DEFAULT_VIEWPORT_DEBOUNCE_MS);
    seed_streams(&mut ctrl, 12, false);
    let _initial = ctrl.flush_now();

    // Act: user swipes rapidly 0 -> page 1 -> page 2 -> page 3 inside < 250 ms
    ctrl.set_page(1, 1_000);
    assert!(ctrl.poll(1_100).is_none());
    ctrl.set_page(2, 1_120);
    assert!(ctrl.poll(1_250).is_none());
    ctrl.set_page(0, 1_260); // flips back to page 0 after passing page 1 & 2!
    assert!(
        ctrl.poll(1_509).is_none(),
        "must wait full 250 ms quiet window"
    );

    let coalesced = ctrl.poll(1_510).expect("debounce fires at +250 ms");

    // Assert: swiping through intermediate pages back to page 0 produces ZERO burst requests!
    assert!(
        coalesced.is_empty(),
        "coalesced fast swipe back to page 0 should emit 0 burst commands: {coalesced:?}"
    );

    // Act 2: swipe to page 1 and hold >= 250 ms -> emits single net delta (4 pauses + 4 resumes)
    ctrl.set_page(1, 2_000);
    let delta = ctrl.poll(2_250).expect("page 1 delta");
    let pauses = delta
        .iter()
        .filter(|a| matches!(a, ViewportControlAction::PauseConsumer { .. }))
        .count();
    let resumes = delta
        .iter()
        .filter(|a| matches!(a, ViewportControlAction::ResumeConsumer { .. }))
        .count();

    // Assert 2: only video tiles swapped; Opus audio consumers were NEVER paused
    assert_eq!(pauses, 4);
    assert_eq!(resumes, 4);
    assert!(delta.iter().all(|a| match a {
        ViewportControlAction::PauseConsumer { producer_id, .. }
        | ViewportControlAction::ResumeConsumer { producer_id, .. } =>
            !producer_id.starts_with("aud-"),
        ViewportControlAction::SetLayers { .. } => true,
    }));
}

#[test]
fn viewport_minimized_pauses_all_video_preserves_opus_and_enforces_uplink_downlink_caps() {
    // Arrange
    let mut ctrl = ViewportController::new("room-min", SfuViewportProfile::Desktop);
    seed_streams(&mut ctrl, 16, false);
    let _ = ctrl.flush_now();

    // Verify full 16-peer desktop 9-tile download budget <= 1_500 kbps
    let full_plan = ctrl.current_plan();
    assert_eq!(full_plan.visible_video_producer_ids.len(), 9);
    assert_eq!(full_plan.active_audio_consumer_ids.len(), 16);
    assert!(full_plan.estimated_download_kbps <= SFU_MAX_DOWNLOAD_KBPS);

    // Verify uplink budget <= 1_200 kbps even with camera + screen share at max request
    let uplink = ctrl.compute_uplink_budget(true, true, 800);
    assert!(uplink.total_upload_kbps <= SFU_MAX_UPLOAD_KBPS);
    assert_eq!(uplink.screen_share_kbps, 800);

    // Act: minimize app -> after 250 ms debounce, all video paused, all 16 Opus audio kept
    ctrl.set_app_minimized(true, 5_000);
    let actions = ctrl.poll(5_250).expect("minimized flush");
    let min_plan = ctrl.current_plan();

    // Assert
    assert!(min_plan.is_app_minimized);
    assert!(min_plan.visible_video_producer_ids.is_empty());
    assert_eq!(min_plan.paused_video_producer_ids.len(), 16);
    assert_eq!(min_plan.active_audio_consumer_ids.len(), 16);
    let paused_count = actions
        .iter()
        .filter(|a| matches!(a, ViewportControlAction::PauseConsumer { .. }))
        .count();
    // Only the 9 previously-visible video tiles emit new PAUSE_CONSUMER deltas (the other 7 were already paused)
    assert_eq!(paused_count, 9);
    assert!(actions.iter().all(|a| match a {
        ViewportControlAction::PauseConsumer { producer_id, .. } => {
            !producer_id.starts_with("aud-")
        }
        _ => true,
    }));
}
