//! Unit tests for `SecretStore` wrappers, Desktop keyring fallback, and Mobile callback bridge.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zeroize::Zeroize;

use super::desktop::KeyringAdapter;
use super::{
    KEY_REFRESH_TOKEN, KeyringSecretStore, MobileCallbackSecretStore, SecretBackendKind,
    SecretBytes, SecretError, SecretStore, SecretString,
};

#[derive(Debug)]
struct UnavailableKeyringAdapter;

impl KeyringAdapter for UnavailableKeyringAdapter {
    fn is_available(&self) -> bool {
        false
    }

    fn set_password(&self, _service: &str, _key: &str, _value: &str) -> Result<(), keyring::Error> {
        Err(keyring::Error::NoDefaultStore)
    }

    fn get_password(&self, _service: &str, _key: &str) -> Result<String, keyring::Error> {
        Err(keyring::Error::NoDefaultStore)
    }

    fn delete_credential(&self, _service: &str, _key: &str) -> Result<(), keyring::Error> {
        Err(keyring::Error::NoDefaultStore)
    }
}

#[derive(Debug, Default)]
struct MockOsKeyringAdapter {
    entries: Mutex<HashMap<(String, String), String>>,
    fail_runtime: bool,
}

impl KeyringAdapter for MockOsKeyringAdapter {
    fn is_available(&self) -> bool {
        true
    }

    fn set_password(&self, service: &str, key: &str, value: &str) -> Result<(), keyring::Error> {
        if self.fail_runtime {
            return Err(keyring::Error::NoStorageAccess(Box::new(
                std::io::Error::other("dbus secret service locked"),
            )));
        }
        let mut map = self.entries.lock().expect("lock");
        map.insert((service.to_owned(), key.to_owned()), value.to_owned());
        Ok(())
    }

    fn get_password(&self, service: &str, key: &str) -> Result<String, keyring::Error> {
        if self.fail_runtime {
            return Err(keyring::Error::NoStorageAccess(Box::new(
                std::io::Error::other("dbus secret service locked"),
            )));
        }
        let map = self.entries.lock().expect("lock");
        map.get(&(service.to_owned(), key.to_owned()))
            .cloned()
            .ok_or(keyring::Error::NoEntry)
    }

    fn delete_credential(&self, service: &str, key: &str) -> Result<(), keyring::Error> {
        if self.fail_runtime {
            return Err(keyring::Error::NoStorageAccess(Box::new(
                std::io::Error::other("dbus secret service locked"),
            )));
        }
        let mut map = self.entries.lock().expect("lock");
        map.remove(&(service.to_owned(), key.to_owned()))
            .map(|_| ())
            .ok_or(keyring::Error::NoEntry)
    }
}

#[test]
fn secret_wrappers_redact_debug_display_and_zeroize() {
    // Arrange
    let mut s = SecretString::new("rt_super_sensitive_token_999");
    let mut b = SecretBytes::new(vec![0xAA; 32]);

    // Act
    let dbg_s = format!("{s:?}");
    let disp_s = format!("{s}");
    let dbg_b = format!("{b:?}");
    s.zeroize();
    b.zeroize();

    // Assert
    assert_eq!(dbg_s, "[REDACTED]");
    assert_eq!(disp_s, "[REDACTED]");
    assert_eq!(dbg_b, "[REDACTED]");
    assert!(!dbg_s.contains("rt_super_sensitive"));
    assert!(s.is_empty());
    assert!(b.expose().is_empty());
}

#[test]
fn keyring_store_uses_os_backend_and_crud_roundtrip() {
    // Arrange
    let store = KeyringSecretStore::with_adapter(
        "test-svc".to_owned(),
        Box::new(MockOsKeyringAdapter::default()),
    );
    let token = SecretString::new("refresh-token-abc");

    // Act
    assert_eq!(store.backend_kind(), SecretBackendKind::OsKeychain);
    assert!(store.is_persistent());
    store
        .set_secret(KEY_REFRESH_TOKEN, &token)
        .expect("set secret");
    let loaded = store
        .get_secret(KEY_REFRESH_TOKEN)
        .expect("get secret")
        .expect("must exist");
    store
        .delete_secret(KEY_REFRESH_TOKEN)
        .expect("delete secret");
    let after_delete = store
        .get_secret(KEY_REFRESH_TOKEN)
        .expect("get after delete");

    // Assert
    assert_eq!(loaded.expose(), "refresh-token-abc");
    assert!(after_delete.is_none());
}

#[test]
fn keyring_store_falls_back_to_ram_when_secret_service_missing_or_locked() {
    // Arrange
    let startup_fallback = KeyringSecretStore::with_adapter(
        "headless-linux".to_owned(),
        Box::new(UnavailableKeyringAdapter),
    );
    let runtime_fallback = KeyringSecretStore::with_adapter(
        "locked-linux".to_owned(),
        Box::new(MockOsKeyringAdapter {
            entries: Mutex::new(HashMap::new()),
            fail_runtime: true,
        }),
    );

    // Act
    startup_fallback
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("mem-token-1"))
        .expect("set in startup fallback");
    let got1 = startup_fallback
        .get_secret(KEY_REFRESH_TOKEN)
        .expect("get from startup fallback");

    assert_eq!(
        runtime_fallback.backend_kind(),
        SecretBackendKind::OsKeychain
    );
    runtime_fallback
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("mem-token-2"))
        .expect("auto fallback on locked secret service");
    let got2 = runtime_fallback
        .get_secret(KEY_REFRESH_TOKEN)
        .expect("get from runtime fallback");

    // Assert
    assert_eq!(
        startup_fallback.backend_kind(),
        SecretBackendKind::VolatileMemoryFallback
    );
    assert!(!startup_fallback.is_persistent());
    assert_eq!(got1.as_ref().map(SecretString::expose), Some("mem-token-1"));

    assert_eq!(
        runtime_fallback.backend_kind(),
        SecretBackendKind::VolatileMemoryFallback
    );
    assert!(runtime_fallback.is_using_memory_fallback());
    assert_eq!(got2.as_ref().map(SecretString::expose), Some("mem-token-2"));
}

#[test]
fn mobile_callback_secret_store_hydrates_and_notifies_native_host() {
    type HostEventLog = Arc<Mutex<Vec<(String, Option<String>)>>>;

    // Arrange
    let events: HostEventLog = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    let store = MobileCallbackSecretStore::new(Arc::new(move |key, val| {
        let mut log = events_clone.lock().expect("lock");
        log.push((key.to_owned(), val.map(|s| s.expose().to_owned())));
    }));

    // Act
    store
        .hydrate_from_host(KEY_REFRESH_TOKEN, Some(SecretString::new("initial-rt")))
        .expect("hydrate");
    let hydrated = store.get_secret(KEY_REFRESH_TOKEN).expect("get hydrated");
    store
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rotated-rt"))
        .expect("set rotated");
    store
        .delete_secret(KEY_REFRESH_TOKEN)
        .expect("delete rotated");
    let empty_key_err = store.get_secret("   ");

    // Assert
    assert_eq!(store.backend_kind(), SecretBackendKind::MobileCallback);
    assert!(store.is_persistent());
    assert_eq!(
        hydrated.as_ref().map(SecretString::expose),
        Some("initial-rt")
    );
    let recorded = events.lock().expect("lock");
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0],
        (KEY_REFRESH_TOKEN.to_owned(), Some("rotated-rt".to_owned()))
    );
    assert_eq!(recorded[1], (KEY_REFRESH_TOKEN.to_owned(), None));
    assert!(matches!(empty_key_err, Err(SecretError::InvalidKey(_))));
}
