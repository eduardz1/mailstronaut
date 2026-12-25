//! Mail being written.

pub mod attachments;

use mailstronaut_mail::compose::Content;
use rusqlite::{OptionalExtension as _, TransactionBehavior, params};

use super::{Error, Store, now};

/// Maximum encoded draft JSON, separate from the original MIME byte budget.
/// Well above what can be sent, so that a text pasted by mistake costs nothing else.
pub const MAX_DRAFT_BYTES: usize = 8 * 1024 * 1024;

/// Versioned local editing state. Content's Debug is redacted.
#[derive(Clone, Debug)]
pub struct Draft {
    /// UUID allocated once for this editing session.
    pub id: String,
    /// Stable owning account.
    pub account: String,
    /// Monotonically increasing edit revision, used to reject stale autosave.
    pub revision: u64,
    /// Editable content; incomplete recipients are allowed until queueing.
    pub content: Content,
    /// Private profile snapshots, loaded and changed through attachment operations.
    pub attachments: Vec<attachments::StoredAttachment>,
}

impl Draft {
    /// Start a new local draft without contacting the account or generating MIME.
    #[must_use]
    pub fn new(account: String, from: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            account,
            revision: 1,
            attachments: Vec::new(),
            content: Content {
                from,
                ..Content::default()
            },
        }
    }
}

/// Immutable sidebar/list state, without body text.
#[derive(Clone, Debug)]
pub struct DraftSummary {
    /// Editing session identity.
    pub id: String,
    /// Owning account.
    pub account: String,
    /// Decoded subject shown in the draft list.
    pub subject: String,
    /// Recipients as typed so far.
    pub to: String,
    /// Last committed editor revision.
    pub revision: u64,
    /// The message this answers, without angle brackets.
    pub in_reply_to: Option<String>,
}

impl Store {
    /// Recover a definitely rejected message as a new editable draft. The old
    /// sending intent becomes Cancelled and cannot later retry the old content.
    ///
    /// # Errors
    /// Rejects accepted, active or ambiguous deliveries and damaged stored data.
    pub fn recover_draft(&mut self, account: &str, id: &str) -> Result<Draft, Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let record:Option<(Vec<u8>,String)>=tx.query_row("SELECT d.content,d.id FROM outbox o JOIN drafts d ON d.id=o.draft_id WHERE o.id=?1 AND o.account_id=?2 AND o.phase='failed' AND o.uncertain=0",params![id,account],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
        let (content, source) = record.ok_or(Error::OperationConflict)?;
        if content.len() > MAX_DRAFT_BYTES {
            return Err(Error::InvalidInput);
        }
        let content: Content = serde_json::from_slice(&content)?;
        let draft = Draft {
            id: uuid::Uuid::new_v4().to_string(),
            account: account.into(),
            revision: 1,
            attachments: attachments::read_refs(&tx, &source)?,
            content,
        };
        tx.execute(
            "INSERT INTO drafts(id,account_id,revision,content,updated_at) VALUES(?1,?2,1,?3,?4)",
            params![
                draft.id,
                account,
                serde_json::to_vec(&draft.content)?,
                now()
            ],
        )?;
        attachments::copy_refs(&tx, &source, &draft.id)?;
        tx.execute(
            "UPDATE outbox SET phase='cancelled',updated_at=?3 WHERE id=?1 AND account_id=?2",
            params![id, account, now()],
        )?;
        tx.commit()?;
        Ok(draft)
    }

    /// Save even incomplete editable fields, rejecting stale/closed identities.
    ///
    /// # Errors
    /// Rejects unknown accounts, oversize JSON, revision regression and I/O errors.
    pub fn save_draft(&mut self, draft: &Draft) -> Result<(), Error> {
        validate_uuid(&draft.id)?;
        let revision = i64::try_from(draft.revision).map_err(|_| Error::InvalidInput)?;
        if revision == 0 {
            return Err(Error::InvalidInput);
        }
        let content = serde_json::to_vec(&draft.content)?;
        if content.len() > MAX_DRAFT_BYTES {
            return Err(Error::InvalidInput);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old: Option<(Option<String>, i64, bool, Vec<u8>)> = tx
            .query_row(
                "SELECT account_id,revision,closed,content FROM drafts WHERE id=?1",
                [&draft.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if attachments::read_refs(&tx, &draft.id)? != draft.attachments {
            return Err(Error::OperationConflict);
        }
        if old
            .as_ref()
            .is_some_and(|(account, old_revision, closed, old_content)| {
                account.as_deref() != Some(&draft.account)
                    || *closed
                    || *old_revision > revision
                    || (*old_revision == revision && *old_content != content)
            })
        {
            return Err(Error::OperationConflict);
        }
        tx.execute("INSERT INTO drafts(id,account_id,revision,content,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,content=excluded.content,updated_at=excluded.updated_at",params![draft.id,draft.account,revision,content,now()])?;
        tx.commit()?;
        Ok(())
    }

    /// Load an editable draft for exactly one account. Closed drafts remain
    /// retained as tombstones so a late autosave cannot recreate sent content.
    ///
    /// # Errors
    /// Rejects missing/closed/oversized or invalid stored records.
    pub fn draft(&self, account: &str, id: &str) -> Result<Draft, Error> {
        let row: Option<(i64, Vec<u8>)> = self
            .connection
            .query_row(
                "SELECT revision,content FROM drafts WHERE id=?1 AND account_id=?2 AND closed=0",
                params![id, account],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (revision, content) = row.ok_or(Error::MissingMessage)?;
        if content.len() > MAX_DRAFT_BYTES {
            return Err(Error::InvalidInput);
        }
        Ok(Draft {
            id: id.into(),
            account: account.into(),
            revision: u64::try_from(revision).map_err(|_| Error::InvalidInput)?,
            content: serde_json::from_slice(&content)?,
            attachments: attachments::read_refs(&self.connection, id)?,
        })
    }

    /// Stop offering an editable draft and release its attachment references. The
    /// closed tombstone remains, so a late autosave cannot recreate discarded text.
    ///
    /// # Errors
    /// Rejects missing, closed or other accounts' drafts and storage failures.
    pub fn discard_draft(&mut self, account: &str, id: &str) -> Result<(), Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE drafts SET closed=1,updated_at=?3 WHERE id=?1 AND account_id=?2 AND closed=0",
            params![id, account, now()],
        )?;
        if changed != 1 {
            return Err(Error::OperationConflict);
        }
        tx.execute("DELETE FROM draft_attachments WHERE draft_id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// At most 100 editable drafts for enabled accounts.
    ///
    /// # Errors
    /// Returns a request/metadata/storage failure without deleting old drafts.
    pub fn drafts(&self, accounts: &[String]) -> Result<Vec<DraftSummary>, Error> {
        if accounts.len() > 256 {
            return Err(Error::InvalidInput);
        }
        let mut statement=self.connection.prepare_cached("SELECT id,account_id,revision,content FROM drafts WHERE closed=0 AND account_id IN (SELECT value FROM json_each(?1)) ORDER BY updated_at DESC,id LIMIT 100")?;
        let rows = statement.query_map([serde_json::to_string(accounts)?], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (id, account, revision, bytes) = row?;
            if bytes.len() > MAX_DRAFT_BYTES {
                return Err(Error::InvalidInput);
            }
            let content: Content = serde_json::from_slice(&bytes)?;
            Ok(DraftSummary {
                id,
                account,
                revision: u64::try_from(revision).map_err(|_| Error::InvalidInput)?,
                subject: content.subject,
                to: content.to,
                in_reply_to: content.in_reply_to,
            })
        })
        .collect()
    }
}

fn validate_uuid(value: &str) -> Result<(), Error> {
    if uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value) {
        Ok(())
    } else {
        Err(Error::InvalidInput)
    }
}
