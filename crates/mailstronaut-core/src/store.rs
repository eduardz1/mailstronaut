//! SQLite schema and content-addressed message blobs.

use core::time::Duration;
use std::{
    fs, io,
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, TransactionBehavior, params};

pub mod analysis;
/// Durable per-folder history passes: resumable, fenced and never deleting mail.
pub mod backfill;
pub mod browse;
pub mod conversations;
pub mod flags;
pub mod mailbox;
/// Durable archive, trash and move intentions.
pub mod moves;
/// Durable drafts and immutable, explicitly submitted outbox records.
pub mod outbox;
pub mod people;
pub mod reminders;
pub mod retention;
pub mod search;
pub mod semantic;

mod blobs;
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
    /// A server UID cannot be rebound to a different canonical message.
    IdentityConflict,
    /// The requested message is not cached in this account.
    MissingMessage,
    /// SELECT's generation has changed; old work must be discarded.
    StaleMailbox,
    /// Another version of the application made the database, and this one cannot read it.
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
    #[inline]
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<rusqlite::Error> for Error {
    #[inline]
    fn from(value: rusqlite::Error) -> Self {
        Self::Sql(value)
    }
}

impl Store {
    /// Open or migrate a database under a private data directory.
    ///
    /// # Errors
    /// Returns an error on filesystem, SQLite, or migration failure.
    #[inline]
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

    /// Ensure an account with this stable configuration ID exists.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot save the account.
    #[inline]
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
    #[inline]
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

    /// Remove blobs not referenced by any cached message.
    ///
    /// # Errors
    /// Returns an error if SQLite or filesystem access fails.
    #[inline]
    pub fn collect_orphan_blobs(&mut self) -> Result<(), Error> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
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
            let count: i64 = transaction.query_row(
                "SELECT (SELECT count(*) FROM messages WHERE blob_hash=?1)+(SELECT count(*) FROM outbox WHERE blob_hash=?1)+(SELECT count(*) FROM draft_attachments WHERE blob_hash=?1)",
                params![name],
                |row| row.get(0),
            )?;
            if count == 0 && entry.file_type()?.is_file() {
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

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Test setup uses concise assertions and propagates fixture errors."
)]
mod tests {
    use super::Store;
    use core::time::Duration;
    use rusqlite::params;
    use std::fs;

    #[test]
    fn ingestion_reopens_and_shares_blobs_without_collapsing_messages() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        store.ensure_account("a").unwrap();
        store.ensure_account("b").unwrap();
        let first = store.ingest_message("a", b"synthetic mail").unwrap();
        let second = store.ingest_message("a", b"synthetic mail").unwrap();
        let third = store.ingest_message("b", b"synthetic mail").unwrap();
        assert_ne!(first, second);
        assert_ne!(second, third);
        drop(store);
        let mut reopened = Store::open(dir.path()).unwrap();
        let (rows, hashes): (i64, i64) = reopened
            .connection
            .query_row(
                "SELECT count(*), count(DISTINCT blob_hash) FROM messages",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((rows, hashes), (3, 1));
        reopened.collect_orphan_blobs().unwrap();
        assert_eq!(fs::read_dir(&reopened.blobs).unwrap().count(), 1);
    }

    #[test]
    fn writer_lock_prevents_collection_before_reference_commit() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = Store::open(dir.path()).unwrap();
        writer.ensure_account("a").unwrap();
        let mut collector = Store::open(dir.path()).unwrap();
        collector.connection.busy_timeout(Duration::ZERO).unwrap();
        let tx = writer
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let hash = super::write_blob(&writer.blobs, b"in flight").unwrap();
        collector.collect_orphan_blobs().unwrap_err();
        assert!(writer.blobs.join(&hash).exists());
        tx.execute(
            "INSERT INTO messages (account_id, blob_hash) VALUES ('a', ?1)",
            params![hash],
        )
        .unwrap();
        tx.commit().unwrap();
        collector.collect_orphan_blobs().unwrap();
        assert!(writer.blobs.join(&hash).exists());
        let collector_tx = collector
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        writer.connection.busy_timeout(Duration::ZERO).unwrap();
        writer.ingest_message("a", b"blocked").unwrap_err();
        collector_tx.rollback().unwrap();
    }

    #[test]
    fn failed_insert_leaves_collectible_orphan() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        store.ensure_account("a").unwrap();
        store.connection.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
        store.ingest_message("a", b"orphan").unwrap_err();
        assert_eq!(fs::read_dir(&store.blobs).unwrap().count(), 1);
        let count: i64 = store
            .connection
            .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
        store.collect_orphan_blobs().unwrap();
        assert_eq!(fs::read_dir(&store.blobs).unwrap().count(), 0);
    }

    #[test]
    fn corruption_and_symlinks_are_rejected_and_unknown_files_retained() {
        use sha2::Digest as _;
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        store.ensure_account("a").unwrap();
        let hash = hex::encode(sha2::Sha256::digest(b"synthetic"));
        let path = store.blobs.join(&hash);
        fs::write(&path, b"corrupted").unwrap();
        assert!(matches!(
            store.ingest_message("a", b"synthetic"),
            Err(super::Error::CorruptBlob)
        ));
        fs::remove_file(&path).unwrap();
        let unrelated = store.blobs.join("unrelated");
        fs::write(&unrelated, b"synthetic").unwrap();
        symlink(&unrelated, &path).unwrap();
        assert!(matches!(
            store.ingest_message("a", b"synthetic"),
            Err(super::Error::CorruptBlob)
        ));
        store.collect_orphan_blobs().unwrap();
        assert!(path.is_symlink());
        assert!(unrelated.exists());
    }
}

#[cfg(test)]
mod scale_tests;
