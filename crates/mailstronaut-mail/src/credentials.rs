//! Passwords and tokens, in the desktop's keyring.

use core::{
    error::Error as StdError,
    fmt,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use std::sync::Arc;

use secrecy::{ExposeSecret as _, SecretString};
use tokio::time::timeout;

const APPLICATION: &str = include_str!("../../../assets/app-id");
/// Maximum stored password or refresh token size.
pub const MAX_SECRET_BYTES: usize = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// Separate password and OAuth refresh-token namespaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    /// IMAP/SMTP password or app password.
    Password,
    /// OAuth refresh token, never a browser authorization code.
    RefreshToken,
}

/// Exact application/account/reference identity; no credential material.
#[derive(Clone, Debug)]
pub struct Key {
    account: String,
    reference: String,
    purpose: Purpose,
    oauth_context: Option<String>,
}
impl Key {
    /// Validate a stable config identity before any backend access.
    ///
    /// # Errors
    /// Rejects empty, oversized or malformed identifiers.
    pub fn new(account: &str, reference: &str, purpose: Purpose) -> Result<Self, Error> {
        let valid = |value: &str| {
            !value.is_empty()
                && value.len() <= 256
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        };
        if !valid(account) || !valid(reference) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            account: account.into(),
            reference: reference.into(),
            purpose,
            oauth_context: None,
        })
    }

    /// Bind a refresh credential to a SHA-256 digest of its public OAuth metadata.
    /// Different clients/issuers/scopes cannot retrieve each other's stored token.
    ///
    /// # Errors
    /// Only refresh credentials and lowercase 64-hex context hashes are accepted.
    pub fn bind_oauth(mut self, context: String) -> Result<Self, Error> {
        if self.purpose != Purpose::RefreshToken
            || context.len() != 64
            || !context
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(Error::Invalid);
        }
        self.oauth_context = Some(context);
        Ok(self)
    }

    fn attributes(&self) -> Vec<(&str, &str)> {
        let mut attributes = vec![
            ("application", APPLICATION),
            ("account", &self.account),
            ("reference", &self.reference),
            (
                "purpose",
                match self.purpose {
                    Purpose::Password => "password",
                    Purpose::RefreshToken => "oauth-refresh",
                },
            ),
        ];
        if let Some(context) = &self.oauth_context {
            attributes.push(("oauth-context", context));
        }
        attributes
    }
}

/// Redacted failures. Backend messages and credential contents are never retained.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// More than one matching item exists; user reconciliation is required.
    Ambiguous,
    /// Invalid identity or unsupported secret encoding/size.
    Invalid,
    /// Foreground unlock is required.
    Locked,
    /// The operation exceeded its time budget.
    TimedOut,
    /// The encrypted backend is unavailable or refused the request.
    Unavailable,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ambiguous => "multiple stored credentials match; reconcile them in the keyring",
            Self::Invalid => "invalid credential identity, encoding or size",
            Self::Locked => "the keyring with your passwords is locked",
            Self::TimedOut => "keyring operation timed out",
            Self::Unavailable => "the desktop password store is locked or not available",
        })
    }
}
impl StdError for Error {}

/// Standard encrypted backend. Debug output deliberately omits backend state.
#[derive(Clone)]
pub struct Store {
    keyring: Arc<oo7::Keyring>,
    lost: Arc<AtomicBool>,
}
impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CredentialStore([REDACTED])")
    }
}
impl Store {
    fn new(keyring: oo7::Keyring) -> Self {
        Self {
            keyring: Arc::new(keyring),
            lost: Arc::default(),
        }
    }

    /// Whether the keyring failed to answer. One that was started again does not know this
    /// connection any more, so that only a new one helps.
    #[must_use]
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    fn within<T>(
        &self,
        limit: Duration,
        work: impl Future<Output = Result<T, Error>>,
    ) -> impl Future<Output = Result<T, Error>> {
        let answer = timeout(limit, Box::pin(work));
        async move {
            let result = answer.await.unwrap_or(Err(Error::TimedOut));
            if matches!(result, Err(Error::TimedOut | Error::Unavailable)) {
                self.lost.store(true, Ordering::Relaxed);
            }
            result
        }
    }

    /// Connect only to an existing, unlocked Secret Service collection.
    ///
    /// This never creates a collection or requests unlock. Automatic work
    /// may use it before the UI opens. Sandboxed callers must instead retain a
    /// store initialized through the foreground portal; this native-only method
    /// does not select or initialize the sandbox backend.
    ///
    /// # Errors
    /// Fails closed for missing/locked storage, access refusal or a timeout.
    pub async fn connect_native_background() -> Result<Self, Error> {
        timeout(IO_TIMEOUT, async {
            let service = oo7::dbus::Service::encrypted()
                .await
                .map_err(|_| Error::Unavailable)?;
            let collection = service
                .with_alias("default")
                .await
                .map_err(|_| Error::Unavailable)?
                .ok_or(Error::Unavailable)?;
            let store = Self::new(oo7::Keyring::DBus(collection));
            store.ready().await?;
            Ok(store)
        })
        .await
        .map_err(|_| Error::TimedOut)?
    }

    /// Open the sandbox's encrypted keyring through the Secret portal. The portal
    /// returns the keyring key without a prompt, and oo7 creates the file keyring on
    /// first use, so automatic work may call this. It is the only store automatic
    /// work may open inside a sandbox, and it fails closed outside one.
    ///
    /// # Errors
    /// Fails closed when the process is not sandboxed, the portal is missing, or the
    /// keyring is unusable or times out.
    pub async fn connect_sandboxed() -> Result<Self, Error> {
        if !oo7::ashpd::is_sandboxed() {
            return Err(Error::Unavailable);
        }
        timeout(IO_TIMEOUT, async {
            let backend = oo7::Keyring::new().await.map_err(|_| Error::Unavailable)?;
            let store = Self::new(backend);
            store.ready().await?;
            Ok(store)
        })
        .await
        .map_err(|_| Error::TimedOut)?
    }

    /// Connect after an explicit foreground user action. oo7 may request a portal
    /// secret or create a missing default collection, both potentially interactive.
    /// Do not invoke this constructor from automatic background retries.
    ///
    /// # Errors
    /// Fails closed if encrypted storage is unavailable, denied or times out.
    pub async fn connect_foreground() -> Result<Self, Error> {
        let backend = timeout(PROMPT_TIMEOUT, oo7::Keyring::new())
            .await
            .map_err(|_| Error::TimedOut)?
            .map_err(|_| Error::Unavailable)?;
        Ok(Self::new(backend))
    }

    /// Explicitly request foreground unlock. Reads and writes never call this.
    ///
    /// # Errors
    /// Returns a redacted error if unlocking fails, is cancelled or times out.
    pub async fn unlock_foreground(&self) -> Result<(), Error> {
        self.within(PROMPT_TIMEOUT, async {
            self.keyring.unlock().await.map_err(|_| Error::Unavailable)
        })
        .await
    }

    /// Whether secrets can be read now. This never asks to unlock.
    ///
    /// # Errors
    /// Reports a locked or unavailable store.
    pub async fn ready(&self) -> Result<(), Error> {
        self.within(IO_TIMEOUT, self.unlocked()).await
    }

    async fn unlocked(&self) -> Result<(), Error> {
        if self
            .keyring
            .is_locked()
            .await
            .map_err(|_| Error::Unavailable)?
        {
            Err(Error::Locked)
        } else {
            Ok(())
        }
    }

    /// Retrieve one exact credential without prompting or creating fallback files.
    /// A missing credential is distinct from a locked or unavailable backend.
    ///
    /// # Errors
    /// Rejects ambiguity, locked storage, invalid/oversized values and backend failures.
    pub async fn get(&self, key: &Key) -> Result<Option<SecretString>, Error> {
        self.within(IO_TIMEOUT, async {
            self.ready().await?;
            let items = self
                .keyring
                .search_items(&key.attributes())
                .await
                .map_err(|_| Error::Unavailable)?;
            if items.len() > 1 {
                return Err(Error::Ambiguous);
            }
            let Some(item) = items.first() else {
                return Ok(None);
            };
            if item.is_locked().await.map_err(|_| Error::Unavailable)? {
                return Err(Error::Locked);
            }
            let secret = item.secret().await.map_err(|_| Error::Unavailable)?;
            let value = core::str::from_utf8(secret.as_bytes()).map_err(|_| Error::Invalid)?;
            if value.is_empty() || value.len() > MAX_SECRET_BYTES {
                return Err(Error::Invalid);
            }
            Ok(Some(SecretString::from(value)))
        })
        .await
    }

    /// Store or rotate one exact credential; the caller retains a zeroizing value.
    /// No account removal/config reload invokes this operation implicitly.
    ///
    /// # Errors
    /// Rejects invalid values, ambiguity, locked storage and backend failures.
    pub async fn put(&self, key: &Key, value: &SecretString) -> Result<(), Error> {
        if value.expose_secret().is_empty() || value.expose_secret().len() > MAX_SECRET_BYTES {
            return Err(Error::Invalid);
        }
        self.within(IO_TIMEOUT, async {
            self.ready().await?;
            if self
                .keyring
                .search_items(&key.attributes())
                .await
                .map_err(|_| Error::Unavailable)?
                .len()
                > 1
            {
                return Err(Error::Ambiguous);
            }
            self.keyring
                .create_item(
                    "Mailstronaut credential",
                    &key.attributes(),
                    oo7::Secret::text(value.expose_secret()),
                    true,
                )
                .await
                .map_err(|_| Error::Unavailable)
        })
        .await
    }

    /// Replace an existing item without creating one, which could ask for a new keyring.
    /// A missing item returns `false`.
    ///
    /// In the file of a sandbox, an item deleted at the same moment would come back. Whoever
    /// deletes one has to hold the lock of the account in `auth::Session`, as a renewal does.
    ///
    /// # Errors
    /// Rejects invalid values, ambiguous or locked items, timeouts and storage failures.
    pub async fn replace_existing(&self, key: &Key, value: &SecretString) -> Result<bool, Error> {
        if value.expose_secret().is_empty() || value.expose_secret().len() > MAX_SECRET_BYTES {
            return Err(Error::Invalid);
        }
        self.within(IO_TIMEOUT, async {
            self.ready().await?;
            let items = self
                .keyring
                .search_items(&key.attributes())
                .await
                .map_err(|_| Error::Unavailable)?;
            if items.len() > 1 {
                return Err(Error::Ambiguous);
            }
            let Some(item) = items.first() else {
                return Ok(false);
            };
            if item.is_locked().await.map_err(|_| Error::Unavailable)? {
                return Err(Error::Locked);
            }
            item.set_secret(oo7::Secret::text(value.expose_secret()))
                .await
                .map_err(|_| Error::Unavailable)?;
            Ok(true)
        })
        .await
    }

    /// Delete this scoped credential on explicit removal or confirmed provider revocation.
    ///
    /// # Errors
    /// Rejects ambiguity and locked/unavailable storage; never broadens the query.
    pub async fn delete(&self, key: &Key) -> Result<(), Error> {
        self.within(IO_TIMEOUT, async {
            self.ready().await?;
            let items = self
                .keyring
                .search_items(&key.attributes())
                .await
                .map_err(|_| Error::Unavailable)?;
            if items.len() > 1 {
                return Err(Error::Ambiguous);
            }
            if let Some(item) = items.first() {
                if item.is_locked().await.map_err(|_| Error::Unavailable)? {
                    return Err(Error::Locked);
                }
                item.delete().await.map_err(|_| Error::Unavailable)?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
impl Store {
    /// A store in one unlocked file, as an application in a sandbox has.
    pub(crate) async fn file_backed_for_tests(
        path: &std::path::Path,
        key: &[u8],
    ) -> Result<Self, Error> {
        let backend = oo7::Keyring::sandboxed_with_path(path, oo7::Secret::from(key.to_vec()))
            .await
            .map_err(|_| Error::Unavailable)?;
        Ok(Self::new(backend))
    }
}
