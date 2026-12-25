//! The database runs on a thread of its own, and everything else asks it from here.

mod finding;
mod judging;
mod mirroring;
mod moving;
mod reading;
mod reminding;
mod writing;

use core::{error::Error as StdError, fmt};
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    thread,
};

use tokio::sync::{mpsc, oneshot};

use crate::store::{self, Store};

/// Maximum queued store operations. Full-size originals are separately bounded
/// to 8 MiB, so this queue cannot retain an unbounded mailbox in RAM.
pub const QUEUE_CAPACITY: usize = 16;

/// Redacted store-worker failures that can cross the UI/engine channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// A draft revision or submission intent changed before it was applied.
    Conflict,
    /// Another live application owner holds this profile's advisory lock.
    ProfileInUse,
    /// The owner stopped or could not be started.
    Closed,
    /// A UID/provider identity conflicts with cached mail.
    IdentityConflict,
    /// A malformed or oversized request was rejected.
    InvalidRequest,
    /// The message is not in this account or folder any more.
    MessageGone,
    /// The original failed its integrity check.
    MessageUnavailable,
    /// The original cannot be projected within the MIME budget.
    UnsupportedMessage,
    /// Another version of the application made the database.
    OtherVersion,
    /// The database could not be brought up to date.
    Migration,
    /// The folder of the mail cannot be written.
    Unwritable,
    /// The mailbox generation changed; resynchronize before retrying.
    StaleMailbox,
    /// Local filesystem/database access failed.
    Storage,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Conflict => "mail operation changed; refresh before retrying",
            Self::ProfileInUse => "another Mailstronaut instance is using this profile",
            Self::Closed => "mail storage worker unavailable",
            Self::IdentityConflict => "server identity conflicts with cached mail",
            Self::InvalidRequest => "invalid or oversized mail storage request",
            Self::MessageUnavailable => "cached message unavailable or damaged",
            Self::MessageGone => "this message is no longer here",
            Self::UnsupportedMessage => "message exceeds supported MIME limits",
            Self::OtherVersion => {
                "The mail on this computer was last used by another version of Mailstronaut, and this one cannot read it"
            }
            Self::Migration => {
                "The mail on this computer could not be brought up to date. Nothing was changed"
            }
            Self::Unwritable => {
                "Mailstronaut may not write in its folder. Look at the permissions of ~/.local/share/mailstronaut"
            }
            Self::StaleMailbox => "mailbox generation changed; resynchronization required",
            Self::Storage => "mail storage operation failed",
        })
    }
}

impl StdError for Error {}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        match error {
            store::Error::OperationConflict => Self::Conflict,
            store::Error::IdentityConflict => Self::IdentityConflict,
            store::Error::InvalidInput => Self::InvalidRequest,
            store::Error::MissingMessage => Self::MessageGone,
            store::Error::CorruptBlob => Self::MessageUnavailable,
            store::Error::StaleMailbox => Self::StaleMailbox,
            store::Error::UnsupportedSchema => Self::OtherVersion,
            store::Error::Migration(_) => Self::Migration,
            store::Error::Io(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
                ) =>
            {
                Self::Unwritable
            }
            store::Error::Mime(_) => Self::UnsupportedMessage,
            store::Error::Io(_) | store::Error::Sql(_) | store::Error::Metadata(_) => Self::Storage,
        }
    }
}

/// One operation on the store, with the means to answer whoever asked for it.
type Job = Box<dyn FnOnce(&mut Store) + Send>;

enum Message {
    Run(Job),
    Shutdown(oneshot::Sender<()>),
}

/// Cloneable request handle; no SQLite connection or filesystem work runs here.
#[derive(Clone)]
pub struct Handle(mpsc::Sender<Message>);

impl Handle {
    /// Run an operation unless whoever asked has gone by the time it is its turn. A
    /// transaction that has begun completes all the same.
    async fn ask<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T, store::Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.claim(operation, |_, _| {}).await
    }

    /// Run an operation in any case: a view that closes must not lose a draft or the known
    /// outcome of a submission.
    async fn commit<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T, store::Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.request(|reply| {
            Box::new(move |store| {
                let _sent = reply.send(operation(store).map_err(Error::from));
            })
        })
        .await
    }

    /// Like [`Self::ask`], and give back what was claimed if nobody is there to receive it.
    async fn claim<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T, store::Error> + Send + 'static,
        give_back: impl FnOnce(&mut Store, T) + Send + 'static,
    ) -> Result<T, Error> {
        self.request(|reply: oneshot::Sender<Result<T, Error>>| {
            Box::new(move |store| {
                if reply.is_closed() {
                    return;
                }
                if let Err(Ok(claimed)) = reply.send(operation(store).map_err(Error::from)) {
                    give_back(store, claimed);
                }
            })
        })
        .await
    }

    /// Call `seen` for every statement from now on. Only tests do, to count what is asked of the
    /// database.
    ///
    /// # Errors
    /// Fails when the database is closed.
    pub async fn trace(&self, seen: fn()) -> Result<(), Error> {
        self.ask(move |store| store.trace(seen)).await
    }

    async fn request<T>(
        &self,
        job: impl FnOnce(oneshot::Sender<Result<T, Error>>) -> Job + Send,
    ) -> Result<T, Error> {
        let (reply, response) = oneshot::channel();
        self.0
            .send(Message::Run(job(reply)))
            .await
            .map_err(|_| Error::Closed)?;
        response.await.map_err(|_| Error::Closed)?
    }
}

/// Lifetime of the single blocking database owner.
///
/// Retain this in the engine;
/// give only its Handle to consumers. Call shutdown before the Tokio driver ends.
/// Dropping the last handle closes the channel and lets the thread finish queued
/// work; explicit shutdown also waits for that thread off the GUI thread.
pub struct Worker {
    handle: Handle,
    thread: thread::JoinHandle<()>,
}

impl Worker {
    /// Open/migrate the store on its owning thread. No raw connection crosses
    /// the async boundary; a failed startup is joined before returning the error.
    ///
    /// # Errors
    /// Returns a redacted open/migration/thread error without resetting data.
    pub async fn open(root: PathBuf) -> Result<Self, Error> {
        let (sender, receiver) = mpsc::channel(QUEUE_CAPACITY);
        let (ready, opened) = oneshot::channel();
        let thread = thread::Builder::new()
            .name("mailstronaut-store".into())
            .spawn(move || match open_profile(&root) {
                Ok((_profile, mut store)) => {
                    if ready.send(Ok(())).is_ok() {
                        run(&mut store, receiver);
                    }
                }
                Err(error) => {
                    let _sent = ready.send(Err(error));
                }
            })
            .map_err(|_| Error::Closed)?;
        match opened.await.unwrap_or(Err(Error::Closed)) {
            Ok(()) => Ok(Self {
                handle: Handle(sender),
                thread,
            }),
            Err(error) => {
                let _joined = tokio::task::spawn_blocking(move || thread.join()).await;
                Err(error)
            }
        }
    }
    /// A lightweight clone for the engine and immutable view queries.
    #[must_use]
    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
    /// Stop after previously queued commands and await the owner thread. Any
    /// consumer requests queued after Shutdown fail closed when its receiver drops.
    ///
    /// # Errors
    /// Returns Closed if the owner panicked or had already exited.
    pub async fn shutdown(self) -> Result<(), Error> {
        let (reply, response) = oneshot::channel();
        let sent = self.handle.0.send(Message::Shutdown(reply)).await.is_ok();
        let acknowledged = sent && response.await.is_ok();
        tokio::task::spawn_blocking(move || self.thread.join())
            .await
            .map_err(|_| Error::Closed)?
            .map_err(|_| Error::Closed)?;
        if acknowledged {
            Ok(())
        } else {
            Err(Error::Closed)
        }
    }
}

// The application owner holds this lock before migration/recovery and until its
// queue drains. Independent Store handles used for integrity/GC retain their
// SQLite transaction coordination, but cannot become a second app worker.
fn open_profile(root: &Path) -> Result<(fs::File, Store), Error> {
    let io = |error: std::io::Error| Error::from(store::Error::Io(error));
    fs::create_dir_all(root).map_err(io)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).map_err(io)?;
    let lock = fs::File::from(
        rustix::fs::open(
            root.join("profile.lock"),
            rustix::fs::OFlags::RDWR
                | rustix::fs::OFlags::CREATE
                | rustix::fs::OFlags::CLOEXEC
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::NONBLOCK,
            rustix::fs::Mode::from_bits_truncate(0o600),
        )
        .map_err(|error| io(error.into()))?,
    );
    if !lock.metadata().map_err(|_| Error::Storage)?.is_file() {
        return Err(Error::Storage);
    }
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).map_err(
        |error| {
            if error == rustix::io::Errno::WOULDBLOCK {
                Error::ProfileInUse
            } else {
                Error::Storage
            }
        },
    )?;
    let store = Store::open(root).map_err(Error::from)?;
    store.recover_submissions().map_err(Error::from)?;
    store.recover_flags().map_err(Error::from)?;
    store.recover_reminders().map_err(Error::from)?;
    store.recover_moves().map_err(Error::from)?;
    Ok((lock, store))
}

fn run(store: &mut Store, mut receiver: mpsc::Receiver<Message>) {
    while let Some(message) = receiver.blocking_recv() {
        match message {
            Message::Run(job) => job(store),
            Message::Shutdown(reply) => {
                let _sent = reply.send(());
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
