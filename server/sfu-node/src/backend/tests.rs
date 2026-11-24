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
    let forbidden_err = SfuError::Forbidden {
        reason: "producer_ownership_mismatch",
    };
    let not_found_err = SfuError::ProducerNotFound {
        room_id: "room-1".to_owned(),
        producer_id: Uuid::now_v7(),
    };

    // Act
    let cap_code = cap_err.error_code();
    let app_cap: AppError = cap_err.into();
    let app_kicked: AppError = kicked_err.into();
    let app_unauth: AppError = unauth_err.into();
    let app_forbidden: AppError = forbidden_err.into();
    let app_not_found: AppError = not_found_err.into();

    // Assert
    assert_eq!(cap_code, ErrorCode::RoomCapacityReached);
    assert_eq!(app_cap.error_code(), ErrorCode::RoomCapacityReached);
    assert_eq!(app_kicked.error_code(), ErrorCode::Forbidden);
    assert_eq!(app_unauth.error_code(), ErrorCode::Unauthenticated);
    assert_eq!(app_forbidden.error_code(), ErrorCode::Forbidden);
    assert_eq!(app_not_found.error_code(), ErrorCode::NotFound);
}

#[test]
fn sfu_control_action_roundtrips_all_ten_wire_actions() {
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
        ("CLOSE_PRODUCER", SfuControlAction::CloseProducer),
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
