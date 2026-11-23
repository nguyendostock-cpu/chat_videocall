use std::str::FromStr as _;

use uuid::Uuid;

use chat_common::error::{AppError, ErrorCode};

use super::{SfuControlAction, SfuError, SfuEventKind, SfuLayerSelection};

#[test]
fn sfu_error_maps_to_expected_error_codes_and_app_errors() {
    // Arrange
    let cap_err = SfuError::RoomCapacityReached {
        room_id: "room-1".to_owned(),
        max_participants: 16,
    };
    let kicked_err = SfuError::PeerKicked {
        room_id: "room-1".to_owned(),
        user_id: Uuid::now_v7(),
    };
    let unauth_err = SfuError::Unauthorized { reason: "expired" };

    // Act
    let cap_code = cap_err.error_code();
    let app_cap: AppError = cap_err.into();
    let app_kicked: AppError = kicked_err.into();
    let app_unauth: AppError = unauth_err.into();

    // Assert
    assert_eq!(cap_code, ErrorCode::RoomCapacityReached);
    assert_eq!(app_cap.error_code(), ErrorCode::RoomCapacityReached);
    assert_eq!(app_kicked.error_code(), ErrorCode::Forbidden);
    assert_eq!(app_unauth.error_code(), ErrorCode::Unauthenticated);
}

#[test]
fn sfu_control_action_roundtrips_all_nine_wire_actions() {
    // Arrange
    let cases = [
        ("JOIN", SfuControlAction::Join),
        ("CREATE_TRANSPORT", SfuControlAction::CreateTransport),
        ("CONNECT_TRANSPORT", SfuControlAction::ConnectTransport),
        ("PRODUCE", SfuControlAction::Produce),
        ("CONSUME", SfuControlAction::Consume),
        ("PAUSE_CONSUMER", SfuControlAction::PauseConsumer),
        ("RESUME_CONSUMER", SfuControlAction::ResumeConsumer),
        ("SET_LAYERS", SfuControlAction::SetLayers),
        ("LEAVE", SfuControlAction::Leave),
    ];

    // Act & Assert
    for (wire, expected) in cases {
        let parsed = SfuControlAction::from_str(wire).expect("valid action");
        assert_eq!(parsed, expected);
        assert_eq!(parsed.as_str(), wire);
    }
    assert!(SfuControlAction::from_str("UNKNOWN").is_err());
    assert_eq!(SfuEventKind::ActiveSpeakers.as_str(), "ACTIVE_SPEAKERS");
    assert_eq!(
        SfuLayerSelection::clamped(5, 9),
        SfuLayerSelection {
            spatial: 2,
            temporal: 2,
        }
    );
}
