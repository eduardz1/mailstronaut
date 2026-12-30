//! The database of cached mail, drafts and reminders.

use core::time::Duration;
use std::{
    collections::HashSet,
    fs, io,
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
};

use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, TransactionBehavior, params};

pub mod analysis;
pub mod backfill;
pub mod browse;
pub mod conversations;
pub mod drafts;
pub mod events;
pub mod flags;
pub mod folders;
pub mod history;
pub mod images;
pub mod mailbox;
pub mod moves;
pub mod outbox;
pub mod people;
pub mod personal;
pub mod reminders;
pub mod retention;
pub mod search;
pub mod semantic;
pub mod sorting;

mod blobs;
mod kinds;
mod schema;

use blobs::{blob_start, read_blob, write_blob};

/// Database and blob root. The caller must serialize access on a blocking owner.
pub struct Store {
    /// Blob directory.
    blobs: PathBuf,
    /// Sole database connection.
    connection: Connection,
}

/// Errors produced by local persistence.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A draft revision or submission attempt is no longer current.
    OperationConflict,
    /// Invalid identity, page size or filesystem encoding.
    InvalidInput,
    /// A server UID cannot be rebound to a different message.
    IdentityConflict,
    /// The requested message is not cached in this account.
    MissingMessage,
    /// SELECT's generation has changed; old work must be discarded.
    StaleMailbox,
    /// A newer version of the application made the database, or a very old one.
    UnsupportedSchema,
    /// Original MIME could not be projected within its resource budget.
    Mime(crate::mime::Error),
    /// Cached metadata serialization failed.
    Metadata(serde_json::Error),
    /// A hash-named destination is not the expected regular file.
    CorruptBlob,
    /// Filesystem access failed.
    Io(io::Error),
    /// Schema migration failed.
    Migration(rusqlite::Error),
    /// SQLite operation failed.
    Sql(rusqlite::Error),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::OperationConflict => "mail operation changed; refresh before retrying",
            Self::InvalidInput => "invalid mailbox identity or request limit",
            Self::IdentityConflict => "server message identity conflicts with cached mail",
            Self::MissingMessage => "message is not cached in this account",
            Self::StaleMailbox => "mailbox generation changed; resynchronization required",
            Self::UnsupportedSchema => {
                "mail database belongs to another version of the application"
            }
            Self::Mime(_) => "message exceeds supported MIME parsing limits",
            Self::Metadata(_) => "cached message metadata is invalid",
            Self::CorruptBlob => "cached original failed its integrity check",
            Self::Io(_) => "mail storage filesystem operation failed",
            Self::Migration(_) => "mail database migration failed; original data retained",
            Self::Sql(_) => "mail database operation failed",
        })
    }
}
impl core::error::Error for Error {}
impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        Self::Metadata(value)
    }
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sql(value)
    }
}

impl Store {
    /// Open or migrate a database under a private data directory.
    ///
    /// # Errors
    /// Returns an error on filesystem, SQLite, or migration failure.
    pub fn open(root: &Path) -> Result<Self, Error> {
        fs::create_dir_all(root)?;
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        let blobs = root.join("blobs");
        fs::create_dir_all(&blobs)?;
        fs::set_permissions(&blobs, fs::Permissions::from_mode(0o700))?;
        let database = root.join("mail.sqlite3");
        let _file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&database)?;
        fs::set_permissions(&database, fs::Permissions::from_mode(0o600))?;
        let mut connection = Connection::open(database)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        schema::prepare(&mut connection, root)?;
        Ok(Self { blobs, connection })
    }

    /// Call `seen` for every statement that begins from now on.
    ///
    /// # Errors
    /// Returns an error if SQLite refuses.
    pub fn trace(&mut self, seen: fn()) -> Result<(), Error> {
        let begins = TraceEventCodes::SQLITE_TRACE_STMT;
        self.connection
            .trace_v2(begins, Some(move |_: TraceEvent<'_>| seen()))?;
        Ok(())
    }

    /// Ensure an account with this stable configuration ID exists.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot save the account.
    pub fn ensure_account(&mut self, account_id: &str) -> Result<(), Error> {
        self.connection.execute(
            "INSERT OR IGNORE INTO accounts (id) VALUES (?1)",
            params![account_id],
        )?;
        Ok(())
    }

    /// Persist an original message and commit its reference, returning its local ID.
    ///
    /// The account must already exist. The immediate transaction coordinates with
    /// collection by other store handles; an unsuccessful insert can leave an orphan.
    /// Each call creates a distinct message, even for identical content, and it is in no
    /// folder. Mail from a server goes through [`Self::cache_message`] instead.
    ///
    /// # Errors
    /// Returns an error on an invalid existing blob, filesystem, or SQLite failure.
    pub fn ingest_message(&mut self, account_id: &str, bytes: &[u8]) -> Result<i64, Error> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let hash = write_blob(&self.blobs, bytes)?;
        transaction.execute(
            "INSERT INTO messages (account_id, blob_hash) VALUES (?1, ?2)",
            params![account_id, hash],
        )?;
        let id = transaction.last_insert_rowid();
        transaction.commit()?;
        Ok(id)
    }

    /// Remove the files that no message, draft or outbox entry has any more.
    ///
    /// # Errors
    /// Returns an error if SQLite or filesystem access fails.
    pub fn collect_orphan_blobs(&mut self) -> Result<(), Error> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let used = transaction
            .prepare(
                "SELECT blob_hash FROM messages UNION SELECT blob_hash FROM draft_attachments
                 UNION SELECT blob_hash FROM outbox WHERE blob_hash IS NOT NULL",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<Result<HashSet<String>, _>>()?;
        for result in fs::read_dir(&self.blobs)? {
            let entry = result?;
            let filename = entry.file_name();
            let Some(name) = filename.to_str() else {
                continue;
            };
            if name.len() != 64
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                continue;
            }
            if !used.contains(name) && entry.file_type()?.is_file() {
                fs::remove_file(entry.path())?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

/// Messages with local user state, which removing old cached mail leaves alone.
/// Takes the account as `?1`.
const OWNED: &str =
    "SELECT message_id FROM reminders WHERE account_id=?1 AND message_id IS NOT NULL
    UNION SELECT message_id FROM pending_moves WHERE account_id=?1
    UNION SELECT message_id FROM pending_operations WHERE account_id=?1 AND message_id IS NOT NULL
    UNION SELECT c.message_id FROM deadline_corrections c JOIN messages m ON m.id=c.message_id WHERE m.account_id=?1";

/// Seconds since 1970, as the database keeps every time.
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Test setup uses concise assertions and propagates fixture errors."
)]
mod tests;

#[cfg(test)]
mod scale_tests;
