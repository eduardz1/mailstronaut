//! The database's tables, and the steps that bring an older database up to date.

use std::{fs, os::unix::fs::PermissionsExt as _, path::Path};

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::{Error, mailbox};

/// Everything a new database needs.
const SCHEMA: &str = include_str!("schema.sql");
/// The version `SCHEMA` creates, kept in the database's `user_version`.
pub(super) const VERSION: u32 = 26;
/// The oldest version that can still be brought up to date.
const OLDEST: u32 = 18;

const _: () = assert!(OLDEST as usize + STEPS.len() == VERSION as usize);

type Step = fn(&Transaction<'_>) -> rusqlite::Result<()>;
/// Step `n` turns version `OLDEST + n` into the next one.
const STEPS: [Step; 8] = [
    // Previews no longer begin with the message being answered.
    mailbox::renew_previews,
    // Whether a message has files.
    |tx| {
        tx.execute_batch(
            "ALTER TABLE messages ADD COLUMN files INTEGER CHECK(files IN (0,1));
             CREATE INDEX files_unknown ON messages(received_at) WHERE files IS NULL;",
        )
    },
    // Which event a sent draft answers for. The answer itself is part of the content.
    |tx| {
        tx.execute_batch(
            "ALTER TABLE drafts ADD COLUMN event TEXT;
             CREATE INDEX answered_events ON drafts(account_id,event) WHERE event IS NOT NULL;",
        )
    },
    // Up to where a folder has no gap. Not known yet, so each is walked once more.
    |tx| tx.execute_batch("ALTER TABLE backfill ADD COLUMN covered INTEGER NOT NULL DEFAULT 0;"),
    // Which event a message is about. Mail with files is looked at once more to find out.
    |tx| {
        tx.execute_batch(
            "CREATE TABLE events (
              message_id INTEGER PRIMARY KEY,
              account_id TEXT NOT NULL,
              event TEXT NOT NULL,
              sequence INTEGER NOT NULL,
              cancelled INTEGER NOT NULL CHECK(cancelled IN (0,1)),
              FOREIGN KEY(account_id,message_id) REFERENCES messages(account_id,id) ON DELETE CASCADE
             );
             CREATE INDEX event_mail ON events(account_id,event);
             UPDATE messages SET files=NULL WHERE files=1;",
        )
    },
    // Whose images are loaded without asking.
    |tx| tx.execute_batch("CREATE TABLE image_sources (source TEXT PRIMARY KEY NOT NULL);"),
    // Many messages are marked with one command, and there can be many to mark. And whether all
    // of a folder was fetched once.
    |tx| {
        tx.execute_batch(
            "DROP INDEX one_flag_attempt;
             CREATE INDEX flags_to_send ON pending_operations(account_id,state,attempted) WHERE kind IS NOT NULL;
             ALTER TABLE backfill ADD COLUMN fetched INTEGER NOT NULL DEFAULT 0;
             UPDATE backfill SET fetched=1;",
        )
    },
    // Rules that sort new mail, and what it is compared with. What is there already is not new.
    |tx| {
        tx.execute_batch(
            "ALTER TABLE folders ADD COLUMN sorted_from INTEGER;
             UPDATE folders SET sorted_from=(SELECT MAX(s.uid)+1 FROM memberships s
              WHERE s.folder_id=folders.id AND s.uidvalidity=folders.uidvalidity) WHERE is_inbox=1;
             ALTER TABLE messages ADD COLUMN unsorted INTEGER NOT NULL DEFAULT 0 CHECK(unsorted IN (0,1));
             ALTER TABLE messages ADD COLUMN attention INTEGER CHECK(attention IN (0,1));
             CREATE INDEX unsorted_mail ON messages(account_id) WHERE unsorted=1;
             CREATE INDEX mail_of_sender ON messages(account_id,sender,received_at);
             CREATE INDEX message_answers ON messages(account_id,thread_parent) WHERE thread_parent IS NOT NULL;
             CREATE TABLE rules_used (
              account_id TEXT NOT NULL REFERENCES accounts(id),
              rule TEXT NOT NULL,
              messages INTEGER NOT NULL DEFAULT 0,
              last INTEGER NOT NULL,
              PRIMARY KEY(account_id,rule)
             );
             CREATE TABLE older_wanted (only INTEGER PRIMARY KEY CHECK(only=0), yes INTEGER NOT NULL CHECK(yes IN (0,1)));",
        )
    },
];

/// Create the tables of a new database, or bring an existing one up to date after a backup.
/// Nothing is changed if any step fails.
pub(super) fn prepare(connection: &mut Connection, root: &Path) -> Result<(), Error> {
    let version = version(connection)?;
    if version != 0 && !(OLDEST..=VERSION).contains(&version) {
        return Err(Error::UnsupportedSchema);
    }
    if version != VERSION {
        if version != 0 {
            back_up(connection, root, version)?;
        }
        upgrade(connection).map_err(Error::Migration)?;
    }
    connection.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

fn version(connection: &Connection) -> rusqlite::Result<u32> {
    connection.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn upgrade(connection: &mut Connection) -> rusqlite::Result<()> {
    // As SQLite documents for rebuilding tables: foreign keys are off during the transaction,
    // and are all checked before it commits.
    connection.pragma_update(None, "foreign_keys", "OFF")?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Read again under the lock: another handle may have been first.
    let version = version(&tx)?;
    if version == 0 {
        tx.execute_batch(SCHEMA)?;
    } else {
        let done = usize::try_from(version.saturating_sub(OLDEST)).unwrap_or(usize::MAX);
        for step in STEPS.iter().skip(done) {
            step(&tx)?;
        }
    }
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
            None,
        ));
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()
}

/// SQLite creates a consistent backup that includes committed WAL state. A
/// filesystem copy of the main database file alone would not provide that.
fn back_up(connection: &Connection, root: &Path, version: u32) -> Result<(), Error> {
    let directory = root.join("backups");
    fs::create_dir_all(&directory)?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    let backup = tempfile::Builder::new()
        .prefix(&format!("schema-{version}-"))
        .suffix(".sqlite3")
        .tempfile_in(&directory)?;
    let path = backup.path().to_str().ok_or(Error::InvalidInput)?;
    connection.execute("VACUUM INTO ?1", params![path])?;
    backup.as_file().sync_all()?;
    let _retained = backup.keep().map_err(|error| error.error)?;
    fs::File::open(directory)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests;
