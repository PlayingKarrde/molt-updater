//! The GitHub token's home: the OS credential store.

use std::sync::Mutex;

use molt_core::MoltError;

/// Service name in the OS credential store.
pub const KEYRING_SERVICE: &str = "Molt Updater";
/// Account (user) name of the GitHub token entry.
pub const KEYRING_ACCOUNT: &str = "github-token";

/// The GitHub token's home: the OS credential store (Credential Manager, Keychain, Secret
/// Service). A trait so the engine's tests never touch the real keyring.
pub trait SecretStore: Send + Sync + 'static {
    fn get_token(&self) -> Result<Option<String>, MoltError>;
    /// `NoCredentialStore` when the OS has none.
    fn set_token(&self, token: &str) -> Result<(), MoltError>;
    fn clear_token(&self) -> Result<(), MoltError>;
}

/// The real store (`keyring` crate), service name `Molt Updater`.
#[derive(Debug, Default)]
pub struct Keyring;

impl SecretStore for Keyring {
    fn get_token(&self) -> Result<Option<String>, MoltError> {
        get_at(KEYRING_SERVICE, KEYRING_ACCOUNT)
    }
    fn set_token(&self, token: &str) -> Result<(), MoltError> {
        set_at(KEYRING_SERVICE, KEYRING_ACCOUNT, token)
    }
    fn clear_token(&self) -> Result<(), MoltError> {
        clear_at(KEYRING_SERVICE, KEYRING_ACCOUNT)
    }
}

fn entry(service: &str, account: &str) -> Result<keyring::Entry, MoltError> {
    keyring::Entry::new(service, account).map_err(|e| map_err("open", e))
}

/// No store at all (headless Linux with no Secret Service, an unsupported platform) is
/// `NoCredentialStore`, which the UI answers with "set GITHUB_TOKEN instead". Anything
/// else is a failure of this one operation.
fn map_err(op: &str, e: keyring::Error) -> MoltError {
    match e {
        keyring::Error::NoDefaultStore | keyring::Error::NotSupportedByStore(_) => {
            MoltError::NoCredentialStore
        }
        // A locked or unreachable store reads like no store to the user.
        keyring::Error::NoStorageAccess(_) => MoltError::NoCredentialStore,
        other => MoltError::Io {
            op: format!("{op} the GitHub token"),
            path: "OS credential store".into(),
            detail: other.to_string(),
        },
    }
}

pub(crate) fn get_at(service: &str, account: &str) -> Result<Option<String>, MoltError> {
    match entry(service, account)?.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(map_err("read", e)),
    }
}

pub(crate) fn set_at(service: &str, account: &str, token: &str) -> Result<(), MoltError> {
    entry(service, account)?
        .set_password(token)
        .map_err(|e| map_err("save", e))
}

/// Deleting a token that is not there is success.
pub(crate) fn clear_at(service: &str, account: &str) -> Result<(), MoltError> {
    match entry(service, account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(map_err("remove", e)),
    }
}

/// A [`SecretStore`] that lives in memory: for tests of the engine and the apps, so they
/// never touch the real credential store.
#[derive(Default)]
pub struct MemorySecretStore {
    token: Mutex<Option<String>>,
    no_store: bool,
}

/// Never prints the token itself.
impl std::fmt::Debug for MemorySecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = self.token.lock().map(|t| t.is_some()).unwrap_or(false);
        f.debug_struct("MemorySecretStore")
            .field("token", &if held { "<redacted>" } else { "None" })
            .field("no_store", &self.no_store)
            .finish()
    }
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts holding `token`.
    pub fn with_token(token: impl Into<String>) -> Self {
        MemorySecretStore {
            token: Mutex::new(Some(token.into())),
            no_store: false,
        }
    }

    /// Behaves like a machine with no credential store: every call is
    /// `MoltError::NoCredentialStore`.
    pub fn unavailable() -> Self {
        MemorySecretStore {
            token: Mutex::new(None),
            no_store: true,
        }
    }

    fn guard(&self) -> Result<std::sync::MutexGuard<'_, Option<String>>, MoltError> {
        if self.no_store {
            return Err(MoltError::NoCredentialStore);
        }
        Ok(self.token.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

impl SecretStore for MemorySecretStore {
    fn get_token(&self) -> Result<Option<String>, MoltError> {
        Ok(self.guard()?.clone())
    }
    fn set_token(&self, token: &str) -> Result<(), MoltError> {
        *self.guard()? = Some(token.to_string());
        Ok(())
    }
    fn clear_token(&self) -> Result<(), MoltError> {
        *self.guard()? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trips_and_clears() {
        let s = MemorySecretStore::new();
        assert_eq!(s.get_token().unwrap(), None);
        s.set_token("ghp_test").unwrap();
        assert_eq!(s.get_token().unwrap().as_deref(), Some("ghp_test"));
        s.set_token("ghp_other").unwrap();
        assert_eq!(s.get_token().unwrap().as_deref(), Some("ghp_other"));
        s.clear_token().unwrap();
        assert_eq!(s.get_token().unwrap(), None);
        s.clear_token().unwrap();
    }

    #[test]
    fn unavailable_store_refuses_everything() {
        let s = MemorySecretStore::unavailable();
        assert_eq!(s.get_token(), Err(MoltError::NoCredentialStore));
        assert_eq!(s.set_token("x"), Err(MoltError::NoCredentialStore));
        assert_eq!(s.clear_token(), Err(MoltError::NoCredentialStore));
    }

    #[test]
    fn missing_store_maps_to_no_credential_store() {
        assert_eq!(
            map_err("read", keyring::Error::NoDefaultStore),
            MoltError::NoCredentialStore
        );
        assert!(matches!(
            map_err("read", keyring::Error::BadEncoding(vec![0xff])),
            MoltError::Io { .. }
        ));
    }

    /// Talks to the real credential store, using an account name no real token uses, and
    /// removes what it wrote.
    #[test]
    #[ignore = "live: reads and writes the real OS credential store (needs Secret Service, Keychain or Credential Manager)"]
    fn live_keyring_round_trip() {
        let account = format!("molt-store-live-test-{}", std::process::id());
        assert_eq!(get_at(KEYRING_SERVICE, &account).unwrap(), None);
        set_at(KEYRING_SERVICE, &account, "ghp_live_test_value").unwrap();
        assert_eq!(
            get_at(KEYRING_SERVICE, &account).unwrap().as_deref(),
            Some("ghp_live_test_value")
        );
        clear_at(KEYRING_SERVICE, &account).unwrap();
        assert_eq!(get_at(KEYRING_SERVICE, &account).unwrap(), None);
        clear_at(KEYRING_SERVICE, &account).unwrap();
    }
}
