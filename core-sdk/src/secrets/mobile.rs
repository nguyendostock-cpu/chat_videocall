//! Mobile `SecretStore` bridging iOS Keychain / Android Keystore through Flutter callbacks.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use zeroize::Zeroize;

use super::{SecretBackendKind, SecretError, SecretStore, SecretString, validate_secret_key};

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
