use super::{DEFAULT_TTL_DAYS, RuntimeConfig, RuntimeConfigStore};

#[test]
fn runtime_config_rejects_ttl_outside_7_to_30_days() {
    // Arrange
    let too_low = RuntimeConfig {
        server_ttl_days: 6,
        ..RuntimeConfig::default()
    };
    let too_high = RuntimeConfig {
        server_ttl_days: 31,
        ..RuntimeConfig::default()
    };

    // Act & Assert
    assert!(too_low.validate().is_err());
    assert!(too_high.validate().is_err());
}

#[test]
fn runtime_config_store_reloads_and_sets_draining_atomically() {
    // Arrange
    let store = RuntimeConfigStore::new(RuntimeConfig::default()).expect("default valid");
    assert_eq!(store.load().server_ttl_days, DEFAULT_TTL_DAYS);
    assert!(!store.load().allow_public_signup);

    // Act
    store
        .reload(RuntimeConfig {
            server_ttl_days: 30,
            allow_public_signup: true,
            ..RuntimeConfig::default()
        })
        .expect("reload must succeed");
    store.set_draining(true);

    // Assert
    let current = store.load();
    assert_eq!(current.server_ttl_days, 30);
    assert!(current.allow_public_signup);
    assert!(current.is_draining);
}
