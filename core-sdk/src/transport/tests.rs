//! Unit tests for `CoreErrorCode` wire mappings and `TransportError` size guarantees.

use super::{CoreErrorCode, TransportError};

#[test]
fn all_17_core_error_codes_roundtrip_with_proto_and_str() {
    // Arrange & Act & Assert
    assert_eq!(CoreErrorCode::ALL.len(), 17);
    for (idx, code) in CoreErrorCode::ALL.iter().copied().enumerate() {
        let wire = code.to_proto();
        assert_eq!(wire as usize, idx + 1);
        assert_eq!(CoreErrorCode::from_proto(wire), code);
        assert_eq!(CoreErrorCode::from_str_code(code.as_str()), Some(code));
        assert!(!code.user_hint_key().is_empty());
    }
}

#[test]
fn transport_error_stays_compact_within_clippy_large_error_limit() {
    // Arrange & Act
    let size = std::mem::size_of::<TransportError>();

    // Assert
    assert!(
        size <= 128,
        "TransportError ({size} bytes) must stay <= 128 bytes"
    );
}
