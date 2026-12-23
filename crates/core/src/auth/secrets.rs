//! Where the refresh token or the app password is kept.

use crate::{AuthError, Result};
use apple_native_keyring_store::keychain::Store;
use keyring_core::api::CredentialStoreApi;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn set(&self, key: &str, v: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
}

/// The macOS login Keychain, service `mailclient`.
pub struct KeychainStore {
    store: Arc<Store>,
}

const SERVICE: &str = "mailclient";

impl KeychainStore {
    pub fn new() -> Result<Self> {
        Ok(KeychainStore {
            store: Store::new().map_err(keychain_err)?,
        })
    }

    fn entry(&self, key: &str) -> Result<keyring_core::Entry> {
        self.store.build(SERVICE, key, None).map_err(keychain_err)
    }
}

impl SecretStore for KeychainStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_err(e)),
        }
    }

    fn set(&self, key: &str, v: &str) -> Result<()> {
        self.entry(key)?.set_password(v).map_err(keychain_err)
    }

    fn delete(&self, key: &str) -> Result<()> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_err(e)),
        }
    }
}

fn keychain_err(e: keyring_core::Error) -> crate::CoreError {
    AuthError::Keychain(e.to_string()).into()
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.map.lock().expect("lock").get(key).cloned())
    }

    fn set(&self, key: &str, v: &str) -> Result<()> {
        self.map.lock().expect("lock").insert(key.into(), v.into());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<()> {
        self.map.lock().expect("lock").remove(key);
        Ok(())
    }
}
