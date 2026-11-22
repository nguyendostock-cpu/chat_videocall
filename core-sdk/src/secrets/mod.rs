//! 5-OS `SecretStore` trait (Desktop `keyring` + RAM fallback + Mobile bridge + `Zeroize`)
//! (`WP-04`, `US-005`, `coding-standards.md` §3.1 #5 & §5).

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use thiserror::Error;
use tracing::warn;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Default OS credential service identifier for `core-sdk`.
pub const DEFAULT_SECRET_SERVICE: &str = "chat-videocall-core-sdk";

/// Canonical key for the rotating Refresh Token stored in the OS Keychain / Keystore.
pub const KEY_REFRESH_TOKEN: &str = "refresh_token";

/// Canonical key for the 32-byte `SQLCipher` database encryption key (GĐ4 `encrypted-db`).
pub const KEY_DB_ENCRYPTION_HEX: &str = "db_encryption_key_hex";

/// Zero-PII secret string wrapper: redacts `Debug`/`Display` and zeroes heap memory on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretString(String);

impl SecretString {
    /// Wraps a sensitive string value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the underlying secret string at the exact point of cryptographic/storage use.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Returns `true` if the secret string is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl PartialEq for SecretString {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for SecretString {}

/// Zero-PII secret byte buffer wrapper: redacts `Debug` and zeroes RAM on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Wraps sensitive bytes.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Exposes the underlying secret bytes at the exact point of cryptographic use.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Active persistence backend used by a [`SecretStore`] instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackendKind {
    /// Native OS Keychain / Credential Manager / Secret Service via `keyring`.
    OsKeychain,
    /// Ephemeral RAM-only fallback when the OS Secret Service daemon is missing (e.g. headless Linux).
    VolatileMemoryFallback,
    /// Mobile native bridge (iOS Keychain / Android Keystore via Flutter callback hook).
    MobileCallback,
}

/// Errors returned by [`SecretStore`] implementations.
#[derive(Debug, Error)]
pub enum SecretError {
    /// Secret key identifier was empty or invalid.
    #[error("invalid secret key: {0}")]
    InvalidKey(String),

    /// Underlying OS keyring backend failed unexpectedly.
    #[error("secret store backend error: {0}")]
    Backend(String),

    /// Internal mutex synchronization failure.
    #[error("secret store lock poisoned")]
    LockPoisoned,
}

/// Cross-platform secure credential store contract (`US-005`, `ADR-002`).
pub trait SecretStore: Send + Sync + fmt::Debug {
    /// Reports which backend is currently active.
    fn backend_kind(&self) -> SecretBackendKind;

    /// Returns `true` if secrets persist across process restarts.
    fn is_persistent(&self) -> bool {
        self.backend_kind() != SecretBackendKind::VolatileMemoryFallback
    }

    /// Stores or overwrites a secret under `key`.
    fn set_secret(&self, key: &str, value: &SecretString) -> Result<(), SecretError>;

    /// Retrieves a secret by `key`, returning `Ok(None)` if absent.
    fn get_secret(&self, key: &str) -> Result<Option<SecretString>, SecretError>;

    /// Deletes a secret by `key` (idempotent if already absent).
    fn delete_secret(&self, key: &str) -> Result<(), SecretError>;
}

/// Internal adapter decoupling `KeyringSecretStore` from the real OS `keyring` crate for tests.
trait KeyringAdapter: Send + Sync + fmt::Debug {
    fn is_available(&self) -> bool;
    fn set_password(&self, service: &str, key: &str, value: &str) -> Result<(), keyring::Error>;
    fn get_password(&self, service: &str, key: &str) -> Result<String, keyring::Error>;
    fn delete_credential(&self, service: &str, key: &str) -> Result<(), keyring::Error>;
}

#[derive(Debug, Default)]
struct SystemKeyringAdapter;

impl KeyringAdapter for SystemKeyringAdapter {
    fn is_available(&self) -> bool {
        keyring::Entry::store_status().is_ok()
    }

    fn set_password(&self, service: &str, key: &str, value: &str) -> Result<(), keyring::Error> {
        let entry = keyring::Entry::new(service, key)?;
        entry.set_password(value)
    }

    fn get_password(&self, service: &str, key: &str) -> Result<String, keyring::Error> {
        let entry = keyring::Entry::new(service, key)?;
        entry.get_password()
    }

    fn delete_credential(&self, service: &str, key: &str) -> Result<(), keyring::Error> {
        let entry = keyring::Entry::new(service, key)?;
        entry.delete_credential()
    }
}

/// Returns `true` if a `keyring::Error` indicates the OS Secret Service / Keychain is unavailable.
const fn is_keyring_unavailable(err: &keyring::Error) -> bool {
    matches!(
        err,
        keyring::Error::NoDefaultStore
            | keyring::Error::NoStorageAccess(_)
            | keyring::Error::PlatformFailure(_)
            | keyring::Error::Invalid(_, _)
            | keyring::Error::NotSupportedByStore(_)
    )
}

/// Desktop `SecretStore` backed by the native OS Keychain (`keyring` crate) with automatic
/// RAM-only fallback + structured warning when Secret Service is unavailable (e.g. headless Linux).
pub struct KeyringSecretStore {
    service_name: String,
    adapter: Box<dyn KeyringAdapter>,
    memory_fallback: Mutex<HashMap<String, SecretString>>,
    using_memory_fallback: AtomicBool,
}

impl fmt::Debug for KeyringSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringSecretStore")
            .field("service_name", &self.service_name)
            .field("backend_kind", &self.backend_kind())
            .finish_non_exhaustive()
    }
}

impl Drop for KeyringSecretStore {
    fn drop(&mut self) {
        if let Ok(mut map) = self.memory_fallback.lock() {
            for (_, mut secret) in map.drain() {
                secret.zeroize();
            }
        }
    }
}

impl KeyringSecretStore {
    /// Creates a `KeyringSecretStore` targeting the native OS credential manager.
    ///
    /// If the OS Secret Service is unavailable at startup, automatically switches to volatile
    /// RAM-only storage and logs a Zero-PII warning so UI can display a banner (`US-005`).
    #[must_use]
    pub fn new(service_name: impl Into<String>) -> Self {
        Self::with_adapter(service_name.into(), Box::new(SystemKeyringAdapter))
    }

    /// Creates a `KeyringSecretStore` forced into volatile RAM-only fallback mode.
    #[must_use]
    pub fn new_volatile_fallback(service_name: impl Into<String>) -> Self {
        let service = service_name.into();
        warn!(
            target: "core_sdk::secrets",
            service = %service,
            "os keyring disabled; using volatile RAM-only secret fallback"
        );
        Self {
            service_name: service,
            adapter: Box::new(SystemKeyringAdapter),
            memory_fallback: Mutex::new(HashMap::new()),
            using_memory_fallback: AtomicBool::new(true),
        }
    }

    fn with_adapter(service_name: String, adapter: Box<dyn KeyringAdapter>) -> Self {
        let fallback_needed = !adapter.is_available();
        if fallback_needed {
            warn!(
                target: "core_sdk::secrets",
                service = %service_name,
                "os keyring / secret service unavailable; falling back to volatile RAM-only store"
            );
        }
        Self {
            service_name,
            adapter,
            memory_fallback: Mutex::new(HashMap::new()),
            using_memory_fallback: AtomicBool::new(fallback_needed),
        }
    }

    /// Returns `true` when operating in volatile RAM-only fallback mode (for Linux UI warning banner).
    #[must_use]
    pub fn is_using_memory_fallback(&self) -> bool {
        self.using_memory_fallback.load(Ordering::Acquire)
    }

    fn activate_fallback(&self, reason: &str) {
        let previously_active = self.using_memory_fallback.swap(true, Ordering::AcqRel);
        if !previously_active {
            warn!(
                target: "core_sdk::secrets",
                service = %self.service_name,
                reason = %reason,
                "os keyring operation failed; switching to volatile RAM-only secret fallback"
            );
        }
    }

    fn set_in_memory(&self, key: &str, value: &SecretString) -> Result<(), SecretError> {
        let mut map = self
            .memory_fallback
            .lock()
            .map_err(|_| SecretError::LockPoisoned)?;
        if let Some(mut old) = map.insert(key.to_owned(), value.clone()) {
            old.zeroize();
        }
        Ok(())
    }

    fn get_from_memory(&self, key: &str) -> Result<Option<SecretString>, SecretError> {
        let map = self
            .memory_fallback
            .lock()
            .map_err(|_| SecretError::LockPoisoned)?;
        Ok(map.get(key).cloned())
    }

    fn delete_from_memory(&self, key: &str) -> Result<(), SecretError> {
        let mut map = self
            .memory_fallback
            .lock()
            .map_err(|_| SecretError::LockPoisoned)?;
        if let Some(mut old) = map.remove(key) {
            old.zeroize();
        }
        Ok(())
    }
}

impl SecretStore for KeyringSecretStore {
    fn backend_kind(&self) -> SecretBackendKind {
        if self.is_using_memory_fallback() {
            SecretBackendKind::VolatileMemoryFallback
        } else {
            SecretBackendKind::OsKeychain
        }
    }

    fn set_secret(&self, key: &str, value: &SecretString) -> Result<(), SecretError> {
        validate_secret_key(key)?;
        if self.is_using_memory_fallback() {
            return self.set_in_memory(key, value);
        }

        match self
            .adapter
            .set_password(&self.service_name, key, value.expose())
        {
            Ok(()) => Ok(()),
            Err(err) if is_keyring_unavailable(&err) => {
                self.activate_fallback("secret_service_unavailable_on_set");
                self.set_in_memory(key, value)
            }
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }

    fn get_secret(&self, key: &str) -> Result<Option<SecretString>, SecretError> {
        validate_secret_key(key)?;
        if self.is_using_memory_fallback() {
            return self.get_from_memory(key);
        }

        match self.adapter.get_password(&self.service_name, key) {
            Ok(secret) => Ok(Some(SecretString::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) if is_keyring_unavailable(&err) => {
                self.activate_fallback("secret_service_unavailable_on_get");
                self.get_from_memory(key)
            }
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<(), SecretError> {
        validate_secret_key(key)?;
        if self.is_using_memory_fallback() {
            return self.delete_from_memory(key);
        }

        match self.adapter.delete_credential(&self.service_name, key) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) if is_keyring_unavailable(&err) => {
                self.activate_fallback("secret_service_unavailable_on_delete");
                self.delete_from_memory(key)
            }
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }
}

/// Callback hook invoked by [`MobileCallbackSecretStore`] whenever a secret must be persisted or
/// cleared in native iOS Keychain / Android Keystore via Flutter (`CoreEvent::SecretStoreSaveRequested`).
pub type MobileSecretPersistCallback =
    Arc<dyn Fn(&str, Option<&SecretString>) + Send + Sync + 'static>;

/// Mobile `SecretStore` bridging Android Keystore / iOS Keychain through Flutter callbacks
/// (`api-design.md` §4.2 `set_mobile_secret_tokens` + `CoreEvent::SecretStoreSaveRequested`).
pub struct MobileCallbackSecretStore {
    cache: Mutex<HashMap<String, SecretString>>,
    on_change: MobileSecretPersistCallback,
}

impl fmt::Debug for MobileCallbackSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.cache.lock().map_or(0, |m| m.len());
        f.debug_struct("MobileCallbackSecretStore")
            .field("cached_keys_count", &count)
            .finish_non_exhaustive()
    }
}

impl Drop for MobileCallbackSecretStore {
    fn drop(&mut self) {
        if let Ok(mut map) = self.cache.lock() {
            for (_, mut secret) in map.drain() {
                secret.zeroize();
            }
        }
    }
}

impl MobileCallbackSecretStore {
    /// Creates a mobile callback-backed secret store.
    #[must_use]
    pub fn new(on_change: MobileSecretPersistCallback) -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
            on_change,
        }
    }

    /// Hydrates an initial secret pushed from native iOS Keychain / Android Keystore at startup
    /// (does NOT re-trigger `on_change`).
    pub fn hydrate_from_host(
        &self,
        key: &str,
        value: Option<SecretString>,
    ) -> Result<(), SecretError> {
        validate_secret_key(key)?;
        let mut map = self.cache.lock().map_err(|_| SecretError::LockPoisoned)?;
        match value {
            Some(secret) => {
                if let Some(mut old) = map.insert(key.to_owned(), secret) {
                    old.zeroize();
                }
            }
            None => {
                if let Some(mut old) = map.remove(key) {
                    old.zeroize();
                }
            }
        }
        Ok(())
    }
}

impl SecretStore for MobileCallbackSecretStore {
    fn backend_kind(&self) -> SecretBackendKind {
        SecretBackendKind::MobileCallback
    }

    fn set_secret(&self, key: &str, value: &SecretString) -> Result<(), SecretError> {
        validate_secret_key(key)?;
        {
            let mut map = self.cache.lock().map_err(|_| SecretError::LockPoisoned)?;
            if let Some(mut old) = map.insert(key.to_owned(), value.clone()) {
                old.zeroize();
            }
        }
        (self.on_change)(key, Some(value));
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<SecretString>, SecretError> {
        validate_secret_key(key)?;
        let map = self.cache.lock().map_err(|_| SecretError::LockPoisoned)?;
        Ok(map.get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<(), SecretError> {
        validate_secret_key(key)?;
        {
            let mut map = self.cache.lock().map_err(|_| SecretError::LockPoisoned)?;
            if let Some(mut old) = map.remove(key) {
                old.zeroize();
            }
        }
        (self.on_change)(key, None);
        Ok(())
    }
}

fn validate_secret_key(key: &str) -> Result<(), SecretError> {
    if key.trim().is_empty() {
        return Err(SecretError::InvalidKey(
            "secret key must not be empty".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use zeroize::Zeroize;

    use super::{
        KEY_REFRESH_TOKEN, KeyringAdapter, KeyringSecretStore, MobileCallbackSecretStore,
        SecretBackendKind, SecretBytes, SecretError, SecretStore, SecretString,
    };

    #[derive(Debug)]
    struct UnavailableKeyringAdapter;

    impl KeyringAdapter for UnavailableKeyringAdapter {
        fn is_available(&self) -> bool {
            false
        }

        fn set_password(
            &self,
            _service: &str,
            _key: &str,
            _value: &str,
        ) -> Result<(), keyring::Error> {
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

        fn set_password(
            &self,
            service: &str,
            key: &str,
            value: &str,
        ) -> Result<(), keyring::Error> {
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
}
