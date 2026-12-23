//! What an account can be asked to do: sign in, fetch, send and move.

mod cycle;
mod fetching;
mod sending;

pub use cycle::{Cycle, Report};

use std::{collections::HashMap, num::NonZeroU32, sync::Arc};

use mailstronaut_config::{Account, Auth, Config};
use mailstronaut_core::sync;
use mailstronaut_mail::{
    auth,
    credentials::{Key, Purpose, Store},
    imap, oauth,
    smtp::Outcome,
};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

const CANCELLED: &str = "Account operation cancelled.";

/// Four active accounts at one connection each, per the architecture's initial target.
const MAX_CONNECTIONS: usize = 4;

#[derive(Clone)]
struct Open {
    store: Store,
    session: auth::Session,
    automatic: bool,
}

/// Whether a send froze the draft. An unfrozen draft stays editable; a frozen one
/// lives in the outbox and is only ever resubmitted by an explicit user action.
pub enum Sent {
    NotQueued(String),
    Queued(Result<Outcome, String>),
}

/// Whether trying again later could help without the user changing anything.
pub enum SyncFailure {
    Retry(String),
    Stop(String),
    Cancelled,
}

impl SyncFailure {
    /// Refused or unusable credentials and invalid trust must not be retried
    /// automatically: repeated failures can lock an account at the server.
    pub fn from_imap(error: imap::Error) -> Self {
        let text = error.to_string();
        match error {
            imap::Error::Cancelled => Self::Cancelled,
            imap::Error::Authentication
            | imap::Error::AuthenticationUnavailable
            | imap::Error::Configuration
            | imap::Error::StarttlsRequired
            | imap::Error::Tls
            | imap::Error::TrustStore => Self::Stop(text),
            _ => Self::Retry(text),
        }
    }

    fn text(self) -> String {
        match self {
            Self::Retry(text) | Self::Stop(text) => text,
            Self::Cancelled => CANCELLED.into(),
        }
    }

    fn from_sync(error: sync::Error) -> Self {
        match error {
            sync::Error::Transport(error) | sync::Error::Message(_, error) => {
                Self::from_imap(error)
            }
            sync::Error::Storage(error) => Self::Retry(error.to_string()),
        }
    }
}

/// Messages a server could not deliver, by account and folder.
type Unreadable = Arc<std::sync::Mutex<HashMap<(String, String), Vec<NonZeroU32>>>>;

/// One encrypted backend and shared IMAP/SMTP refresh session for the workspace.
#[derive(Clone)]
pub struct Access {
    opened: Arc<Mutex<Option<Open>>>,
    connections: Arc<Semaphore>,
    unreadable: Unreadable,
}

impl Default for Access {
    fn default() -> Self {
        Self {
            opened: Arc::default(),
            connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            unreadable: Arc::default(),
        }
    }
}

impl Access {
    async fn background(&self, cancel: &CancellationToken) -> Result<Open, String> {
        let mut current = cancel
            .run_until_cancelled(self.opened.lock())
            .await
            .ok_or(CANCELLED)?;
        if let Some(opened) = current.as_ref() {
            let mut opened = opened.clone();
            opened.automatic = true;
            return Ok(opened);
        }
        // A sandbox keeps its keyring behind the Secret portal, which needs no prompt, so
        // automatic work may open that store silently. Its file-backed store cannot replace
        // items natively, so automatic OAuth refresh stays refused before provider contact.
        let store = if ashpd::is_sandboxed() {
            cancel
                .run_until_cancelled(Store::connect_sandboxed())
                .await
                .ok_or(CANCELLED)?
                .map_err(|error| error.to_string())?
        } else {
            cancel
                .run_until_cancelled(Store::connect_native_background())
                .await
                .ok_or(CANCELLED)?
                .map_err(|error| error.to_string())?
        };
        let opened = Open {
            session: auth::Session::new(store.clone()),
            store,
            automatic: false,
        };
        *current = Some(opened.clone());
        drop(current);
        let mut automatic = opened;
        automatic.automatic = true;
        Ok(automatic)
    }

    async fn foreground(&self, cancel: &CancellationToken) -> Result<Open, String> {
        let mut current = cancel
            .run_until_cancelled(self.opened.lock())
            .await
            .ok_or(CANCELLED)?;
        let opened = if let Some(opened) = current.as_ref() {
            opened.clone()
        } else {
            let store = cancel
                .run_until_cancelled(Store::connect_foreground())
                .await
                .ok_or(CANCELLED)?
                .map_err(|error| error.to_string())?;
            Open {
                session: auth::Session::new(store.clone()),
                store,
                automatic: false,
            }
        };
        cancel
            .run_until_cancelled(opened.store.unlock_foreground())
            .await
            .ok_or(CANCELLED)?
            .map_err(|error| error.to_string())?;
        *current = Some(opened.clone());
        drop(current);
        Ok(opened)
    }

    /// Open the keyring, asking for its password if it is locked.
    pub async fn unlock(&self, cancel: &CancellationToken) -> Result<(), String> {
        self.foreground(cancel).await.map(drop)
    }

    pub async fn save_password(
        &self,
        account: &Account,
        outgoing: bool,
        value: String,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        if value.is_empty() || value.len() > mailstronaut_mail::credentials::MAX_SECRET_BYTES {
            return Err("Enter a nonempty password within the supported size limit.".into());
        }
        let Auth::Password { secret_ref } = selected_auth(account, outgoing) else {
            return Err("This connection uses browser sign-in.".into());
        };
        let key = Key::new(&account.id, secret_ref, Purpose::Password)
            .map_err(|error| error.to_string())?;
        let secret = value.into();
        let opened = self.foreground(cancel).await?;
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        // Once issued, finish the encrypted write instead of aborting it.
        opened
            .store
            .put(&key, &secret)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn sign_in(
        &self,
        account: &Account,
        outgoing: bool,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        if matches!(selected_auth(account, outgoing), Auth::Password { .. }) {
            return Err("This connection uses a password, not browser sign-in.".into());
        }
        let provider = cancel
            .run_until_cancelled(oauth::Provider::prepare(
                selected_auth(account, outgoing),
                &account.tls,
            ))
            .await
            .ok_or(CANCELLED)?
            .map_err(|error| error.to_string())?;
        let opened = self.foreground(cancel).await?;
        let flow = cancel
            .run_until_cancelled(provider.begin(&account.address))
            .await
            .ok_or(CANCELLED)?
            .map_err(|error| error.to_string())?;
        let uri = flow
            .authorization_url()
            .as_str()
            .parse()
            .map_err(|_| "Invalid browser authorization request.")?;
        // The standard desktop portal opens the external browser. Neither the URL
        // nor portal diagnostics (which can contain it) enter application errors.
        let request = cancel
            .run_until_cancelled(
                ashpd::desktop::open_uri::OpenFileRequest::default().send_uri(&uri),
            )
            .await
            .ok_or(CANCELLED)?
            .map_err(|_| "Browser portal is unavailable or refused the request.")?;
        request
            .response()
            .map_err(|_| "Browser sign-in was cancelled or refused.")?;
        let grant = flow
            .finish(cancel)
            .await
            .map_err(|error| error.to_string())?;
        // A completed grant must be committed even if the view closes now.
        opened
            .session
            .accept(account, outgoing, grant)
            .await
            .map_err(|error| error.to_string())
    }

    async fn connect(
        opened: &Open,
        account: &Account,
        cancel: &CancellationToken,
    ) -> Result<imap::Connection, SyncFailure> {
        Self::connect_for(opened, account, false, cancel).await
    }

    /// A connection for a `download` may carry one large file and is then given up.
    async fn connect_for(
        opened: &Open,
        account: &Account,
        download: bool,
        cancel: &CancellationToken,
    ) -> Result<imap::Connection, SyncFailure> {
        let credential = if opened.automatic {
            opened
                .session
                .resolve_automatic(account, false, cancel)
                .await
        } else {
            opened.session.resolve(account, false, cancel).await
        }
        .map_err(|error| SyncFailure::Stop(error.to_string()))?;
        let endpoint = account
            .incoming_endpoint()
            .ok_or_else(|| SyncFailure::Stop("Incoming server is not configured.".into()))?;
        let (tls, user) = (&account.tls, &account.user_name);
        let authentication = credential.authentication();
        let connected = if download {
            imap::Connection::connect_for_download(&endpoint, tls, user, authentication, cancel)
                .await
        } else {
            imap::Connection::connect(&endpoint, tls, user, authentication, cancel).await
        };
        match connected {
            Ok(connection) => Ok(connection),
            Err(error) => {
                if error == imap::Error::Authentication {
                    opened.session.invalidate(account, false).await;
                }
                Err(SyncFailure::from_imap(error))
            }
        }
    }

    /// A connection for watching a folder. The permit covers only sign-in: an idling
    /// connection can wait for hours and must not hold back another account's sync.
    pub async fn connect_watcher(
        &self,
        account: &Account,
        cancel: &CancellationToken,
    ) -> Result<imap::Connection, SyncFailure> {
        let opened = self.background(cancel).await.map_err(SyncFailure::Stop)?;
        let _permit = cancel
            .run_until_cancelled(self.connections.acquire())
            .await
            .ok_or(SyncFailure::Cancelled)?
            .map_err(|_| SyncFailure::Retry("Mail connection queue is unavailable.".into()))?;
        Self::connect(&opened, account, cancel).await
    }
}

/// The oldest arrival time that sync fetches. Without a declared age limit the complete
/// history is wanted, so nothing is older than the floor.
pub fn history_floor(config: &Config, now: i64) -> i64 {
    config.sync.initial_days.map_or(i64::MIN, |days| {
        now.saturating_sub(i64::from(days) * 86_400)
    })
}

pub fn selected_auth(account: &Account, outgoing: bool) -> &Auth {
    if outgoing {
        account.smtp_auth.as_ref().unwrap_or(&account.auth)
    } else {
        &account.auth
    }
}

#[cfg(test)]
mod tests;
