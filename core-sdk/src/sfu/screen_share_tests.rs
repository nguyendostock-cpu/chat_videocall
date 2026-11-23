use super::{
    ScreenShareBlockReason, ScreenShareCloseReason, ScreenShareEffect, ScreenShareEncodingConfig,
    ScreenShareSource, ScreenShareState, ScreenShareStateMachine,
};

#[test]
fn screen_share_enforces_detail_hint_5_to_15_fps_and_200_to_800_kbps() {
    // Arrange
    let mut fsm = ScreenShareStateMachine::new("call-1", Some("room-1".to_owned()));
    let source = ScreenShareSource {
        source_id: "wgc:monitor:1".to_owned(),
        title: "Display 1".to_owned(),
        is_window: false,
        dpi_scale_pct: 150,
    };

    // Act 1: request out-of-bounds 60 fps and 2_500 kbps -> clamped strictly to 15 fps / 800 kbps
    let start_eff = fsm
        .start_sharing(source, "scr-prod-1", 60, 2_500)
        .expect("start sharing");

    // Assert 1
    assert_eq!(fsm.state(), ScreenShareState::Active);
    assert!(fsm.call_remains_active());
    assert_eq!(fsm.encoding().content_hint, "detail");
    assert_eq!(fsm.encoding().target_fps, 15);
    assert_eq!(fsm.encoding().target_bitrate_kbps, 800);
    assert!(start_eff.iter().any(|e| matches!(
        e,
        ScreenShareEffect::BroadcastCallMediaState {
            screen_share_active: true,
            ..
        }
    )));

    // Act 2: severe uplink drop + static content clamps down cleanly to 5 fps / 200 kbps
    let low_net = fsm.adapt_network(100, true);
    assert_eq!(fsm.encoding().content_hint, "detail");
    assert_eq!(fsm.encoding().target_fps, 5);
    assert_eq!(fsm.encoding().target_bitrate_kbps, 200);
    assert!(matches!(
        low_net[0],
        ScreenShareEffect::ApplyTrackEncoding { .. }
    ));

    let static_cfg = ScreenShareEncodingConfig::for_network(900, true);
    assert_eq!(static_cfg.content_hint, "detail");
    assert!((5..=15).contains(&static_cfg.target_fps));
    assert!((200..=800).contains(&static_cfg.target_bitrate_kbps));
}

#[test]
fn screen_share_source_closed_or_os_stop_ends_sharing_cleanly_without_dropping_call() {
    // Arrange
    let mut fsm = ScreenShareStateMachine::new("call-9", Some("room-9".to_owned()));
    let _ = fsm
        .start_sharing(
            ScreenShareSource {
                source_id: "win:vscode".to_owned(),
                title: "Visual Studio Code".to_owned(),
                is_window: true,
                dpi_scale_pct: 100,
            },
            "scr-prod-9",
            10,
            400,
        )
        .expect("start");

    // Act: shared window closed abruptly (`onCaptureSourceClosed`)
    let end_eff = fsm.on_capture_source_closed(ScreenShareCloseReason::CaptureSourceClosed);

    // Assert: sharing stops, room notified (`screen_share_active = false`), call stays active!
    assert_eq!(fsm.state(), ScreenShareState::Idle);
    assert!(fsm.active_source().is_none());
    assert!(fsm.call_remains_active());
    assert!(end_eff.iter().any(|e| matches!(
        e,
        ScreenShareEffect::StopNativeCapture { source_id } if source_id == "win:vscode"
    )));
    assert!(end_eff.iter().any(|e| matches!(
        e,
        ScreenShareEffect::CloseSfuScreenProducer { producer_id, .. } if producer_id == "scr-prod-9"
    )));
    assert!(end_eff.iter().any(|e| matches!(
        e,
        ScreenShareEffect::BroadcastCallMediaState {
            call_id,
            screen_share_active: false,
        } if call_id == "call-9"
    )));
    assert!(end_eff.iter().any(|e| matches!(
        e,
        ScreenShareEffect::NotifyRoomShareEnded {
            reason: ScreenShareCloseReason::CaptureSourceClosed,
            keep_call_active: true,
            ..
        }
    )));
}

#[test]
fn screen_share_preflight_block_and_portal_cancel_preserve_active_call() {
    // Arrange
    let mut fsm = ScreenShareStateMachine::new("call-mac-lin", None);

    // Act 1: macOS TCC denied
    let tcc_eff = fsm.on_preflight_blocked(ScreenShareBlockReason::MacosTccDenied);
    assert_eq!(fsm.state(), ScreenShareState::PreflightBlocked);
    assert!(fsm.call_remains_active());
    assert!(matches!(
        tcc_eff[0],
        ScreenShareEffect::ShowPermissionGuide {
            reason: ScreenShareBlockReason::MacosTccDenied
        }
    ));

    // Act 2: Wayland Portal picker opened then canceled by user
    let _ = fsm.begin_system_picker("linux-wayland").expect("picker");
    assert_eq!(fsm.state(), ScreenShareState::AwaitingSystemPicker);
    let cancel_eff = fsm.on_portal_canceled();
    assert!(cancel_eff.is_empty());
    assert_eq!(fsm.state(), ScreenShareState::Idle);
    assert!(fsm.call_remains_active());
}
