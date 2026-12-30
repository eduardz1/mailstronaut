//! Messages marked as read or starred here, until the server knows.

use core::num::NonZeroU32;

use mailstronaut_config::Account;
use mailstronaut_mail::imap::{FlagChange, Metadata};
use rusqlite::{OptionalExtension as _, Transaction, TransactionBehavior, params};
use sha2::{Digest as _, Sha256};

use super::{Error, Store, browse::Scope};

/// A new intention supersedes old failures/conflicts, but never changes the immutable snapshot of
/// an already running STORE.
const SUPERSEDE: &str = "ON CONFLICT(account_id,folder_id,uidvalidity,uid,kind) DO UPDATE SET attempted=CASE WHEN pending_operations.context!=excluded.context OR pending_operations.message_id!=excluded.message_id THEN 0 ELSE pending_operations.attempted END, message_id=excluded.message_id, desired=excluded.desired, revision=pending_operations.revision+1, context=excluded.context, error=NULL, state=CASE WHEN pending_operations.state='submitted' THEN 'submitted' ELSE 'pending' END";

/// The most messages that are marked with one command.
const TOGETHER: u32 = 250;
const _: () = assert!(TOGETHER as usize <= mailstronaut_mail::imap::MAX_BATCH);

/// The same read or star change of some messages of one folder, on its way to the server. The
/// token tells a late answer from an earlier attempt apart.
#[derive(Clone, Debug)]
pub struct Attempt {
    changes: Vec<Change>,
    token: String,
    /// Configuration account ID, never inferred from a message header.
    pub account: String,
    /// Exact server mailbox wire name.
    pub folder: String,
    /// Nonzero SELECT namespace required before any STORE.
    pub validity: NonZeroU32,
    /// The only permitted system flag to change.
    pub flag: FlagChange,
    /// Frozen value for this attempt, unaffected by later local edits.
    pub desired: bool,
}

/// One message of an attempt.
#[derive(Clone, Debug)]
struct Change {
    id: String,
    revision: i64,
    uid: NonZeroU32,
}

impl Attempt {
    /// The messages in this namespace, never sequence numbers. There is at least one.
    #[must_use]
    pub fn uids(&self) -> Vec<NonZeroU32> {
        self.changes.iter().map(|change| change.uid).collect()
    }
}

/// What became of the messages of an attempt.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Confirmed {
    /// The server shows the mark.
    pub done: u32,
    /// The server still shows the old value, so these are tried again later.
    pub refused: u32,
}

/// Bind UID operations to the configured mailbox: whose it is, and on which server. How one signs
/// in there does not make it another. It is not an authorization token.
///
/// # Errors
/// Rejects missing endpoints or invalid public serialization.
pub fn context(account: &Account) -> Result<String, Error> {
    let endpoint = account.incoming_endpoint().ok_or(Error::InvalidInput)?;
    let public = serde_json::to_vec(&(&account.address, &account.user_name, &endpoint.host))?;
    Ok(hex::encode(Sha256::digest(public)))
}

impl Store {
    /// Bind cached UID namespaces to an authenticated account configuration.
    /// On a change (or when the origin is unknown), withdraw old operations
    /// and memberships, retaining originals and all user-owned message state.
    /// Call only after connecting/authenticating the supplied configuration.
    ///
    /// # Errors
    /// Rejects unknown accounts, invalid contexts and storage failures.
    pub fn bind_mailbox_context(&mut self, account: &str, context: &str) -> Result<bool, Error> {
        validate_context(context)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: Option<Option<String>> = tx
            .query_row(
                "SELECT imap_context FROM accounts WHERE id=?1",
                [account],
                |row| row.get(0),
            )
            .optional()?;
        let previous = previous.ok_or(Error::InvalidInput)?;
        let changed = previous.as_deref() != Some(context);
        if changed {
            tx.execute("UPDATE pending_operations SET state='conflict',attempt_id=NULL,attempt_revision=NULL,attempt_desired=NULL,error='identity_changed' WHERE account_id=?1 AND kind IS NOT NULL AND state IN ('pending','submitted','failed')",[account])?;
            tx.execute("DELETE FROM memberships WHERE account_id=?1", [account])?;
            // Provider IDs belong to that authenticated mailbox too. Reusing
            // one on a different server/principal must not replace an old
            // original or transfer its reminders/read history to unrelated mail.
            tx.execute("DELETE FROM provider_ids WHERE account_id=?1", [account])?;
            tx.execute(
                "UPDATE folders SET uidvalidity=NULL WHERE account_id=?1",
                [account],
            )?;
            tx.execute(
                "UPDATE accounts SET imap_context=?2,move_unavailable=0 WHERE id=?1",
                params![account, context],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Queue a read or star change for every current folder copy of this
    /// message. Local queries overlay it immediately, including offline.
    /// No network I/O occurs and another account can never acquire its UIDs.
    ///
    /// # Errors
    /// Rejects missing/oversized targets, invalid context and stale storage.
    pub fn set_flag(
        &mut self,
        account: &str,
        message: i64,
        flag: FlagChange,
        desired: bool,
        context: &str,
    ) -> Result<(), Error> {
        validate_context(context)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !bound(&tx, account, context)? {
            return Err(Error::StaleMailbox);
        }
        let targets = {
            let mut query = tx.prepare("SELECT s.folder_id,s.uidvalidity,s.uid FROM memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id WHERE s.account_id=?1 AND s.message_id=?2 AND f.uidvalidity=s.uidvalidity LIMIT 257")?;
            query
                .query_map(params![account, message], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, u32>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        if targets.is_empty() {
            return Err(Error::MissingMessage);
        }
        if targets.len() > 256 {
            return Err(Error::InvalidInput);
        }
        for (folder, validity, uid) in targets {
            if validity == 0 || uid == 0 {
                return Err(Error::StaleMailbox);
            }
            tx.execute(&format!("INSERT INTO pending_operations(id,account_id,folder_id,uidvalidity,uid,state,message_id,kind,desired,context) VALUES(?1,?2,?3,?4,?5,'pending',?6,?7,?8,?9) {SUPERSEDE}"),params![uuid::Uuid::new_v4().to_string(),account,folder,validity,uid,message,kind(flag),desired,context])?;
        }
        if flag == FlagChange::Seen && desired {
            tx.execute(
                "UPDATE messages SET read_cleared=1 WHERE account_id=?1 AND id=?2",
                params![account, message],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Mark everything unread in a place as read, in one go, as [`Self::set_flag`] does with one
    /// message. Returns how many messages there were.
    ///
    /// # Errors
    /// Rejects a disabled account, a foreign folder, invalid context and stale storage.
    pub fn mark_all_read(
        &mut self,
        account: &str,
        scope: &Scope,
        context: &str,
    ) -> Result<usize, Error> {
        validate_context(context)?;
        let (_, folder, wanted) = scope.parts(&[account.to_owned()])?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !bound(&tx, account, context)? {
            return Err(Error::StaleMailbox);
        }
        tx.execute_batch("CREATE TEMP TABLE unread(id INTEGER PRIMARY KEY);")?;
        let count = tx.execute(
            &format!(
                "INSERT INTO unread SELECT DISTINCT s.message_id FROM effective_memberships s {}",
                unread_in("?1", "?2", "?3")
            ),
            params![account, folder, wanted],
        )?;
        tx.execute(&format!("INSERT INTO pending_operations(id,account_id,folder_id,uidvalidity,uid,state,message_id,kind,desired,context) SELECT lower(hex(randomblob(16))),s.account_id,s.folder_id,s.uidvalidity,s.uid,'pending',s.message_id,'seen',1,?2 FROM effective_memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity WHERE s.account_id=?1 AND s.seen=0 AND s.uid>0 AND s.message_id IN unread {SUPERSEDE}"),params![account,context])?;
        tx.execute(
            "UPDATE messages SET read_cleared=1 WHERE id IN unread AND read_cleared=0",
            [],
        )?;
        tx.execute_batch("DROP TABLE unread;")?;
        tx.commit()?;
        Ok(count)
    }

    /// How many messages [`Self::mark_all_read`] would mark in these accounts.
    ///
    /// # Errors
    /// Rejects a disabled account or a foreign folder, and storage failures.
    pub fn unread_in(&self, accounts: &[String], scope: &Scope) -> Result<u32, Error> {
        let (only, folder, wanted) = scope.parts(accounts)?;
        let mut count = 0;
        for account in accounts
            .iter()
            .filter(|id| only.is_none_or(|only| only == *id))
        {
            count += self.connection.query_row(
                &format!(
                    "SELECT COUNT(DISTINCT s.message_id) FROM effective_memberships s {}",
                    unread_in("?1", "?2", "?3")
                ),
                params![account, folder, wanted],
                |row| row.get::<_, u32>(0),
            )?;
        }
        Ok(count)
    }

    /// Claim queued changes that one command can make, and commit their token before network
    /// handoff. Those that were not tried yet come first, and each that was tried goes alone, so
    /// that one which always fails holds up no other. Stale configuration/expunged/changed
    /// namespace targets become conflicts. Only one caller may have submitted flag operations per
    /// account.
    ///
    /// # Errors
    /// Rejects invalid context, concurrent claims and storage failures.
    pub fn begin_flags(&mut self, account: &str, context: &str) -> Result<Option<Attempt>, Error> {
        validate_context(context)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pending_operations WHERE account_id=?1 AND kind IS NOT NULL AND state='submitted')",[account],|row|row.get(0))?;
        if busy {
            return Err(Error::OperationConflict);
        }
        let mut claimed = None;
        while let Some((attempt, stale)) = next_changes(&tx, account, context)? {
            for id in &stale {
                tx.execute("UPDATE pending_operations SET state='conflict',error='identity_changed' WHERE id=?1",[id])?;
            }
            if !attempt.changes.is_empty() {
                claimed = Some(attempt);
                break;
            }
        }
        for change in claimed.iter().flat_map(|attempt| &attempt.changes) {
            let token = claimed.as_ref().map(|attempt| &attempt.token);
            tx.prepare_cached("UPDATE pending_operations SET state='submitted',attempted=1,attempt_id=?2,attempt_revision=revision,attempt_desired=desired WHERE id=?1")?.execute(params![change.id,token])?;
        }
        tx.commit()?;
        Ok(claimed)
    }

    /// Compare the attempt with what a fresh UID FETCH observed. A message that is missing from it
    /// is gone, and its change is given up. A stale acknowledgment cannot delete or overwrite a
    /// newer local intention.
    ///
    /// # Errors
    /// Rejects stale attempts and storage errors.
    pub fn confirm_flags(
        &mut self,
        attempt: &Attempt,
        observed: &[Metadata],
    ) -> Result<Confirmed, Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut confirmed = Confirmed::default();
        for change in &attempt.changes {
            let current = check_attempt(&tx, attempt, change)?;
            let Some(observed) = observed.iter().find(|entry| entry.uid == change.uid) else {
                settle(&tx, change, "conflict", Some("identity_changed"))?;
                continue;
            };
            let shown = match attempt.flag {
                FlagChange::Seen => observed.seen,
                FlagChange::Starred => observed.starred,
            };
            if shown != attempt.desired {
                confirmed.refused += 1;
                fail(&tx, change, current)?;
                continue;
            }
            let changed=tx.prepare_cached("UPDATE memberships SET seen=?4,starred=?5 WHERE account_id=?1 AND folder_id=(SELECT folder_id FROM pending_operations WHERE id=?6) AND uidvalidity=?2 AND uid=?3 AND message_id=(SELECT message_id FROM pending_operations WHERE id=?6) AND EXISTS(SELECT 1 FROM folders f WHERE f.id=memberships.folder_id AND f.account_id=?1 AND f.uidvalidity=?2)")?.execute(params![attempt.account,attempt.validity.get(),change.uid.get(),observed.seen,observed.starred,change.id])?;
            if changed != 1 {
                return Err(Error::StaleMailbox);
            }
            if observed.seen {
                tx.prepare_cached("UPDATE messages SET read_cleared=1 WHERE account_id=?1 AND id=(SELECT message_id FROM pending_operations WHERE id=?2)")?.execute(params![attempt.account,change.id])?;
            }
            if current == change.revision {
                tx.prepare_cached("DELETE FROM pending_operations WHERE id=?1")?
                    .execute([&change.id])?;
            } else {
                settle(&tx, change, "pending", None)?;
            }
            confirmed.done += 1;
        }
        tx.commit()?;
        Ok(confirmed)
    }

    /// Keep failed or outdated changes without retrying them. Flag
    /// STORE is idempotent, but a lost acknowledgment can already have applied it.
    ///
    /// # Errors
    /// Rejects stale callbacks and storage errors.
    pub fn fail_flags(&mut self, attempt: &Attempt, conflict: bool) -> Result<(), Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for change in &attempt.changes {
            let current = check_attempt(&tx, attempt, change)?;
            if conflict {
                settle(&tx, change, "conflict", Some("identity_changed"))?;
            } else {
                fail(&tx, change, current)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Requeue the marks that an earlier pass of this account could not set, or not record.
    /// Setting one twice changes nothing. This never touches SMTP/outbox state. Retired
    /// namespaces remain conflicts.
    ///
    /// # Errors
    /// Rejects invalid context or unavailable storage.
    pub fn retry_flags(&mut self, account: &str, context: &str) -> Result<(), Error> {
        validate_context(context)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        retire(&tx, account, context)?;
        tx.execute("UPDATE pending_operations SET state='pending',error=NULL,attempt_id=NULL,attempt_revision=NULL,attempt_desired=NULL WHERE account_id=?1 AND kind IS NOT NULL AND state IN ('failed','submitted')",[account])?;
        tx.commit()?;
        Ok(())
    }

    /// Only the exclusive application owner recovers interrupted flag attempts.
    /// Repeating the same UID flag assignment is idempotent; SMTP recovery keeps
    /// its separate delivery-unknown behavior.
    pub(crate) fn recover_flags(&self) -> Result<(), Error> {
        self.connection.execute("UPDATE pending_operations SET state='pending',attempt_id=NULL,attempt_revision=NULL,attempt_desired=NULL WHERE kind IS NOT NULL AND state='submitted'",[])?;
        Ok(())
    }
}

const fn kind(flag: FlagChange) -> &'static str {
    match flag {
        FlagChange::Seen => "seen",
        FlagChange::Starred => "starred",
    }
}
/// The rest of a query for the unread copies `s` in a place of one account.
fn unread_in(account: &str, folder: &str, wanted: &str) -> String {
    format!(
        "JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id AND f.uidvalidity=s.uidvalidity
         WHERE s.account_id={account} AND s.seen=0 AND ({folder} IS NULL OR f.id={folder}) AND {}",
        Scope::wanted(wanted)
    )
}

/// The next changes that belong together, and those among them whose message is not there any more.
fn next_changes(
    tx: &Transaction<'_>,
    account: &str,
    context: &str,
) -> Result<Option<(Attempt, Vec<String>)>, Error> {
    let first = tx.query_row(
        "SELECT p.folder_id,f.name,p.uidvalidity,p.kind,p.desired,p.attempted,p.rowid FROM pending_operations p JOIN folders f ON f.id=p.folder_id AND f.account_id=p.account_id WHERE p.account_id=?1 AND p.kind IS NOT NULL AND p.state='pending' ORDER BY p.attempted,p.rowid LIMIT 1",
        [account],
        |row| {
            let flag = match row.get::<_, String>(3)?.as_str() {
                "seen" => FlagChange::Seen,
                "starred" => FlagChange::Starred,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            let attempt = Attempt {
                changes: Vec::new(),
                token: uuid::Uuid::new_v4().to_string(),
                account: account.to_owned(),
                folder: row.get(1)?,
                validity: NonZeroU32::new(row.get(2)?).ok_or(rusqlite::Error::InvalidQuery)?,
                flag,
                desired: row.get(4)?,
            };
            Ok((attempt, row.get::<_, i64>(0)?, row.get::<_, bool>(5)?, row.get::<_, i64>(6)?))
        },
    ).optional()?;
    let Some((mut attempt, folder, tried, from)) = first else {
        return Ok(None);
    };
    let mut query = tx.prepare_cached("SELECT p.id,p.revision,p.uid,p.context=?8 AND EXISTS(SELECT 1 FROM accounts a WHERE a.id=?1 AND a.imap_context=?8) AND EXISTS(SELECT 1 FROM memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id WHERE s.account_id=p.account_id AND s.folder_id=p.folder_id AND s.uidvalidity=p.uidvalidity AND s.uid=p.uid AND s.message_id=p.message_id AND f.uidvalidity=s.uidvalidity) FROM pending_operations p WHERE p.account_id=?1 AND p.kind=?2 AND p.state='pending' AND p.attempted=?3 AND p.rowid>=?4 AND p.folder_id=?5 AND p.uidvalidity=?6 AND p.desired=?7 ORDER BY p.rowid LIMIT ?9")?;
    let limit = if tried { 1 } else { TOGETHER };
    let mut rows = query.query(params![
        account,
        kind(attempt.flag),
        tried,
        from,
        folder,
        attempt.validity.get(),
        attempt.desired,
        context,
        limit
    ])?;
    let mut stale = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        if row.get(3)? {
            attempt.changes.push(Change {
                id,
                revision: row.get(1)?,
                uid: NonZeroU32::new(row.get(2)?).ok_or(rusqlite::Error::InvalidQuery)?,
            });
        } else {
            stale.push(id);
        }
    }
    Ok(Some((attempt, stale)))
}
/// End an attempt at this change.
fn settle(
    tx: &Transaction<'_>,
    change: &Change,
    state: &str,
    error: Option<&str>,
) -> Result<(), Error> {
    tx.prepare_cached("UPDATE pending_operations SET state=?2,error=?3,attempt_id=NULL,attempt_revision=NULL,attempt_desired=NULL WHERE id=?1")?.execute(params![change.id,state,error])?;
    Ok(())
}
/// The server did not make this change. A newer one has not been tried yet.
fn fail(tx: &Transaction<'_>, change: &Change, current: i64) -> Result<(), Error> {
    let state = if current == change.revision {
        "failed"
    } else {
        "pending"
    };
    settle(tx, change, state, Some("not_confirmed"))
}
fn validate_context(context: &str) -> Result<(), Error> {
    if context.len() != 64 || !context.bytes().all(|value| value.is_ascii_hexdigit()) {
        return Err(Error::InvalidInput);
    }
    Ok(())
}
fn retire(tx: &Transaction<'_>, account: &str, context: &str) -> Result<(), Error> {
    tx.execute("UPDATE pending_operations SET state='conflict',attempt_id=NULL,attempt_revision=NULL,attempt_desired=NULL,error='identity_changed' WHERE account_id=?1 AND kind IS NOT NULL AND state IN ('pending','failed') AND (context!=?2 OR NOT EXISTS(SELECT 1 FROM accounts a WHERE a.id=?1 AND a.imap_context=?2) OR NOT EXISTS(SELECT 1 FROM memberships s JOIN folders f ON f.id=s.folder_id AND f.account_id=s.account_id WHERE s.account_id=pending_operations.account_id AND s.folder_id=pending_operations.folder_id AND s.uidvalidity=pending_operations.uidvalidity AND s.uid=pending_operations.uid AND s.message_id=pending_operations.message_id AND f.uidvalidity=s.uidvalidity))",params![account,context])?;
    Ok(())
}
fn check_attempt(tx: &Transaction<'_>, attempt: &Attempt, change: &Change) -> Result<i64, Error> {
    tx.prepare_cached("SELECT revision FROM pending_operations WHERE id=?1 AND account_id=?2 AND state='submitted' AND attempt_id=?3 AND attempt_revision=?4 AND attempt_desired=?5 AND uidvalidity=?6 AND uid=?7 AND kind=?8")?.query_row(params![change.id,attempt.account,attempt.token,change.revision,attempt.desired,attempt.validity.get(),change.uid.get(),kind(attempt.flag)],|row|row.get(0)).optional()?.ok_or(Error::OperationConflict)
}

fn bound(tx: &Transaction<'_>, account: &str, context: &str) -> Result<bool, Error> {
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1 AND imap_context=?2)",
        params![account, context],
        |row| row.get(0),
    )
    .map_err(Error::from)
}
