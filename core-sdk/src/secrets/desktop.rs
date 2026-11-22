//! Desktop `SecretStore` backed by the native OS Keychain (`keyring`) with automatic volatile
//! RAM-only fallback when Secret Service is unavailable (e.g. headless Linux).

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::warn;
use zeroize::Zeroize;

use super::{SecretBackendKind, SecretError, SecretStore, SecretString, validate_secret_key};

/// Internal adapter decoupling `KeyringSecretStore` from the real OS `keyring` crate for tests.
pub(super) trait KeyringAdapter: Send + Sync + fmt::Debug {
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

    /// Returns `true` when operating in volatile RAM-only fallback mode (for Linux UI warning banner).
    #[must_use]
    pub fn is_using_memory_fallback(&self) -> bool {
        self.using_memory_fallback.load(Ordering::Acquire)
    }

    pub(super) fn with_adapter(service_name: String, adapter: Box<dyn KeyringAdapter>) -> Self {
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
