//! A bounded channel to one dedicated blocking SQLite owner, not a daemon/RPC service.

use core::{error::Error as StdError, fmt};
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    thread,
};

use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::{
    mime::{self, Projection},
    store::{
        self, Store,
        mailbox::{Cursor, Folder, FolderRole, GmailId, Membership, Summary, UidSnapshot},
        moves::MoveAttempt,
        outbox::{self, Draft, DraftSummary, Submission},
    },
};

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
    /// The original is missing or failed integrity checks.
    MessageUnavailable,
    /// The original cannot be projected within the MIME budget.
    UnsupportedMessage,
    /// The database requires a different application/schema or migration repair.
    Schema,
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
            Self::UnsupportedMessage => "message exceeds supported MIME limits",
            Self::Schema => "mail database upgrade or recovery required",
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
            store::Error::MissingMessage | store::Error::CorruptBlob => Self::MessageUnavailable,
            store::Error::StaleMailbox => Self::StaleMailbox,
            store::Error::UnsupportedSchema | store::Error::Migration(_) => Self::Schema,
            store::Error::Mime(_) => Self::UnsupportedMessage,
            store::Error::Io(_) | store::Error::Sql(_) | store::Error::Metadata(_) => Self::Storage,
        }
    }
}

use crate::store::flags::{Attempt, Counts};
use mailstronaut_mail::imap::{FlagChange, Metadata};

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
    /// Resolve only a current notification action in enabled accounts.
    /// # Errors
    /// Rejects invalid scope and storage failures.
    pub async fn reminder_action(
        &self,
        accounts: Vec<String>,
        notification: String,
        generation: i64,
    ) -> Result<Option<store::reminders::Reminder>, Error> {
        self.ask(move |store| store.reminder_action(&accounts, &notification, generation))
            .await
    }

    /// List at most 100 reminder records for enabled accounts.
    /// # Errors
    /// Returns request/storage failures.
    pub async fn reminders(
        &self,
        accounts: Vec<String>,
    ) -> Result<Vec<store::reminders::Reminder>, Error> {
        self.ask(move |store| store.reminders(&accounts)).await
    }
    /// Resolve one exact original's reminder, including cancelled entries.
    /// # Errors
    /// Returns request/storage failures.
    pub async fn reminder_for(
        &self,
        account: String,
        message: i64,
    ) -> Result<Option<store::reminders::Reminder>, Error> {
        self.ask(move |store| store.reminder_for(&account, message))
            .await
    }
    /// Read the earliest pending instant independently of the visible page.
    /// # Errors
    /// Returns request/storage failures.
    pub async fn next_reminder(&self, accounts: Vec<String>) -> Result<Option<i64>, Error> {
        self.ask(move |store| store.next_reminder(&accounts)).await
    }
    /// Durably create/reschedule with exact generation comparison.
    /// # Errors
    /// Rejects stale edits, invalid times and unavailable targets.
    pub async fn schedule_reminder(
        &self,
        request: store::reminders::Schedule,
    ) -> Result<store::reminders::Reminder, Error> {
        self.commit(move |store| store.schedule_reminder(&request))
            .await
    }
    /// Cancel or explicitly retry the exact current reminder revision.
    /// # Errors
    /// Rejects stale/foreign edits and storage failures.
    pub async fn edit_reminder(
        &self,
        account: String,
        id: String,
        generation: i64,
        retry: bool,
    ) -> Result<(), Error> {
        self.commit(move |store| store.edit_reminder(&account, &id, generation, retry))
            .await
    }
    /// Commit a fenced due notification claim before desktop I/O.
    /// # Errors
    /// Returns request/storage failures.
    pub async fn claim_reminder(
        &self,
        accounts: Vec<String>,
        now: i64,
    ) -> Result<Option<store::reminders::Attempt>, Error> {
        self.claim(
            move |store| store.claim_reminder(&accounts, now),
            |store, attempt| {
                if let Some(attempt) = attempt {
                    let _released = store.release_reminder(&attempt);
                }
            },
        )
        .await
    }
    /// Commit the exact desktop attempt's outcome.
    /// # Errors
    /// Rejects stale callbacks and storage failures.
    pub async fn finish_reminder(
        &self,
        attempt: store::reminders::Attempt,
        accepted: bool,
        now: i64,
    ) -> Result<(), Error> {
        self.commit(move |store| store.finish_reminder(&attempt, accepted, now))
            .await
    }
    /// Read bounded crash-safe withdrawal work, including cancelled records.
    /// # Errors
    /// Returns request/storage failures.
    pub async fn reminder_withdrawals(
        &self,
        accounts: Vec<String>,
    ) -> Result<Vec<store::reminders::Reminder>, Error> {
        self.ask(move |store| store.reminder_withdrawals(&accounts))
            .await
    }
    /// Commit a completed withdrawal for exactly this generation.
    /// # Errors
    /// Rejects stale callbacks and storage failures.
    pub async fn withdrew_reminder(&self, record: store::reminders::Reminder) -> Result<(), Error> {
        self.commit(move |store| store.withdrew_reminder(&record))
            .await
    }

    /// Read stale account metadata for an isolated RFC projection, without bodies.
    /// # Errors
    /// Rejects metadata budgets, corrupt indexes or unavailable storage.
    pub async fn conversation_snapshot(
        &self,
        account: String,
    ) -> Result<Option<store::conversations::Snapshot>, Error> {
        self.ask(move |store| store.conversation_snapshot(&account))
            .await
    }
    /// Commit exact complete helper output only if its account revision still matches.
    /// # Errors
    /// Rejects stale/mixed/incomplete output and storage failures.
    pub async fn commit_conversations(
        &self,
        snapshot: store::conversations::Snapshot,
        groups: crate::threads::Groups,
    ) -> Result<(), Error> {
        self.commit(move |store| store.commit_conversations(&snapshot, &groups))
            .await
    }
    /// Resolve merged groups among at most 100 previous row identities.
    /// # Errors
    /// Rejects excessive batch sizes and unavailable storage.
    pub async fn merged_conversations(
        &self,
        accounts: Vec<String>,
        ids: Vec<i64>,
    ) -> Result<Vec<(i64, i64)>, Error> {
        self.ask(move |store| store.merged_conversations(&accounts, &ids))
            .await
    }
    /// Read at most 100 account-local conversation rows with unread/star aggregates.
    /// # Errors
    /// Rejects excessive account/page selections and storage failures.
    pub async fn conversation_inbox(
        &self,
        accounts: Vec<String>,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.conversation_page(
            accounts,
            store::browse::Scope::Inbox,
            String::new(),
            after,
            limit,
        )
        .await
    }
    /// Read a bounded local conversation page in an enabled account/folder scope.
    /// # Errors
    /// Rejects scope/query/page limits and storage failures.
    pub async fn conversation_page(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
        query: String,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.conversation_page(&accounts, &scope, &query, after, limit))
            .await
    }
    /// Read a conversation page of messages an index has matched, in the given order.
    /// # Errors
    /// Rejects scope and page limits and storage failures.
    pub async fn ranked_conversation_page(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
        hits: Vec<i64>,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| {
            store.ranked_conversation_page(&accounts, &scope, &hits, after, limit)
        })
        .await
    }
    /// Read originals matching explicit metadata restrictions and optional index hits.
    /// # Errors
    /// Rejects invalid filters, scopes, limits and storage failures.
    pub async fn filtered_conversation_page(
        &self,
        request: store::browse::FilteredPage,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.filtered_conversation_page(&request))
            .await
    }
    /// Project semantic results only while their indexed source hashes remain current.
    /// # Errors
    /// Reports invalid requests/storage failures without opening or setting Seen.
    pub async fn revisioned_conversation_page(
        &self,
        page: store::browse::FilteredPage,
        sources: std::collections::BTreeMap<i64, String>,
    ) -> Result<Vec<store::conversations::Summary>, Error> {
        self.ask(move |store| store.revisioned_conversation_page(&page, &sources))
            .await
    }
    /// Current canonical IDs in an enabled search scope, before bounded text collection.
    /// # Errors
    /// Rejects disabled/invalid scopes and storage failures.
    pub async fn search_scope(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
    ) -> Result<std::collections::BTreeSet<i64>, Error> {
        self.ask(move |store| store.search_scope(&accounts, &scope))
            .await
    }
    /// Read excerpts for the exact originals this search page opens.
    /// # Errors
    /// Rejects oversized pages/terms and reports storage failures.
    pub async fn body_excerpts(
        &self,
        originals: Vec<i64>,
        words: Vec<String>,
    ) -> Result<std::collections::BTreeMap<i64, String>, Error> {
        self.ask(move |store| store.body_excerpts(&originals, &words))
            .await
    }
    /// Find out which older mail has files, a few messages at a time. False when all is known.
    /// # Errors
    /// Reports storage failures.
    pub async fn look_for_files(&self, limit: u32) -> Result<bool, Error> {
        self.ask(move |store| store.look_for_files(limit)).await
    }
    /// Read the oldest changes waiting for the search index.
    /// # Errors
    /// Reports storage failures.
    pub async fn search_pending(&self, limit: u32) -> Result<store::search::SearchBatch, Error> {
        self.ask(move |store| store.search_pending(limit)).await
    }
    /// Forget changes the search index has committed.
    /// # Errors
    /// Reports storage failures.
    pub async fn search_indexed(&self, through: i64) -> Result<(), Error> {
        self.commit(move |store| store.search_indexed(through))
            .await
    }
    /// Queue every message again, for a search index that had to be recreated.
    /// # Errors
    /// Reports storage failures.
    pub async fn requeue_search(&self) -> Result<(), Error> {
        self.commit(Store::requeue_search).await
    }
    /// Read bounded changes for the independent semantic consumer.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub async fn semantic_pending(&self, limit: u32) -> Result<store::semantic::Batch, Error> {
        self.ask(move |store| store.semantic_pending(limit)).await
    }
    /// Acknowledge a durably persisted embedding batch without consuming lexical work.
    /// # Errors
    /// Reports storage failures.
    pub async fn semantic_indexed(&self, changes: Vec<i64>) -> Result<(), Error> {
        self.commit(move |store| store.semantic_indexed(&changes))
            .await
    }
    /// Requeue originals after a model/index policy change.
    /// # Errors
    /// Reports storage failures without touching drafts or reminders.
    pub async fn requeue_semantic(&self) -> Result<(), Error> {
        self.commit(Store::requeue_semantic).await
    }
    /// Canonical allowed original revisions, scoped before any vector result limit.
    /// # Errors
    /// Rejects invalid scope/filters and reports storage failures.
    pub async fn semantic_candidates(
        &self,
        accounts: Vec<String>,
        scope: store::browse::Scope,
        filter: store::browse::SearchFilter,
    ) -> Result<std::collections::BTreeMap<i64, String>, Error> {
        self.ask(move |store| store.semantic_candidates(&accounts, &scope, &filter))
            .await
    }
    /// Everyone the reader has written to, in lower case.
    /// # Errors
    /// Rejects too many accounts and reports storage failures.
    pub async fn correspondents(
        &self,
        accounts: Vec<String>,
    ) -> Result<std::collections::HashSet<String>, Error> {
        self.ask(move |store| store.correspondents(&accounts)).await
    }
    /// People to suggest as recipients, the likeliest first.
    /// # Errors
    /// Rejects too many accounts and reports storage failures.
    pub async fn people(
        &self,
        accounts: Vec<String>,
        now: i64,
    ) -> Result<Vec<crate::people::Person>, Error> {
        self.ask(move |store| store.people(&accounts, now)).await
    }
    /// Unread inbox mail not yet analyzed by this policy.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub async fn analysis_pending(
        &self,
        accounts: Vec<String>,
        policy: u32,
        since: i64,
        limit: u32,
    ) -> Result<Vec<store::analysis::AnalysisInput>, Error> {
        self.ask(move |store| store.analysis_pending(&accounts, policy, since, limit))
            .await
    }
    /// Store priority results. A dismissal survives any later result.
    /// # Errors
    /// Reports storage failures.
    pub async fn store_analysis(
        &self,
        results: Vec<store::analysis::AnalysisResult>,
    ) -> Result<(), Error> {
        self.store_analysis_while_active(results, CancellationToken::new())
            .await
    }
    /// Store a background analysis batch only while its configuration remains active.
    /// # Errors
    /// Reports storage failures.
    pub async fn store_analysis_while_active(
        &self,
        results: Vec<store::analysis::AnalysisResult>,
        active: CancellationToken,
    ) -> Result<(), Error> {
        self.commit(move |store| store.store_analysis_if(&results, || !active.is_cancelled()))
            .await
    }
    /// Persist an explicit deadline correction on the store owner.
    /// # Errors
    /// Rejects invalid civil times and missing or mismatched originals.
    pub async fn correct_deadline(
        &self,
        edit: store::analysis::CorrectDeadline,
    ) -> Result<store::analysis::DeadlineCorrection, Error> {
        self.commit(move |store| store.correct_deadline(&edit))
            .await
    }
    /// Read a deadline correction for an original.
    /// # Errors
    /// Reports storage or decoding failures.
    pub async fn deadline_correction(
        &self,
        account: String,
        message: i64,
    ) -> Result<Option<store::analysis::DeadlineCorrection>, Error> {
        self.ask(move |store| store.deadline_correction(&account, message))
            .await
    }
    /// The priority group right now, soonest to expire first.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub async fn priority_items(
        &self,
        accounts: Vec<String>,
        now: i64,
        limit: u32,
    ) -> Result<Vec<store::analysis::PriorityItem>, Error> {
        self.ask(move |store| store.priority_items(&accounts, now, limit))
            .await
    }
    /// The account's newest message, and unread inbox mail after a given one.
    /// # Errors
    /// Rejects an empty limit and reports storage failures.
    pub async fn new_inbox_mail(
        &self,
        account: String,
        after: Option<i64>,
        since: i64,
        limit: u32,
    ) -> Result<(i64, Vec<store::analysis::NewMail>), Error> {
        self.ask(move |store| store.new_inbox_mail(&account, after, since, limit))
            .await
    }
    /// The complete stored priority result for a message, if it has one.
    /// # Errors
    /// Reports storage failures.
    pub async fn analysis_data(&self, message: i64) -> Result<Option<String>, Error> {
        self.ask(move |store| store.analysis_data(message)).await
    }
    /// Take a message out of the priority group for good, without reading it.
    /// # Errors
    /// Reports storage failures.
    pub async fn dismiss_priority(&self, message: i64) -> Result<(), Error> {
        self.commit(move |store| store.dismiss_priority(message))
            .await
    }
    /// Cache the small copy of a message too large to keep, with what it leaves out.
    /// # Errors
    /// As [`Self::cache_message`].
    pub async fn cache_reduced(
        &self,
        account: String,
        membership: Membership,
        received_at: i64,
        gmail: Option<GmailId>,
        reduced: Vec<u8>,
        omitted: crate::outline::Omitted,
    ) -> Result<i64, Error> {
        if reduced.len() > mime::MAX_INPUT_BYTES {
            return Err(Error::InvalidRequest);
        }
        self.commit(move |store| {
            store.cache_reduced(&account, membership, received_at, gmail, &reduced, &omitted)
        })
        .await
    }
    /// What a stored message leaves on the server, if anything.
    /// # Errors
    /// Reports storage failures.
    pub async fn omitted(
        &self,
        account: String,
        message: i64,
    ) -> Result<Option<crate::outline::Omitted>, Error> {
        self.ask(move |store| store.omitted(&account, message))
            .await
    }
    /// Where the server has a message now.
    /// # Errors
    /// Reports storage failures.
    pub async fn location(
        &self,
        account: String,
        message: i64,
    ) -> Result<Option<(String, core::num::NonZeroU32, core::num::NonZeroU32)>, Error> {
        self.ask(move |store| store.location(&account, message))
            .await
    }
    /// List known folders for enabled accounts without contacting a mail server.
    /// # Errors
    /// Rejects excessive results and storage failures.
    pub async fn folders(&self, accounts: Vec<String>) -> Result<Vec<Folder>, Error> {
        self.ask(move |store| store.folders(&accounts)).await
    }
    /// Remove expired cached originals without contacting the mail server.
    ///
    /// # Errors
    /// Rejects retired requests, stale mailbox contexts and storage failures.
    pub async fn evict_cached_before(
        &self,
        account: String,
        context: String,
        cutoff: i64,
        cancel: CancellationToken,
    ) -> Result<store::retention::Evicted, Error> {
        self.ask(move |store| {
            if cancel.is_cancelled() {
                return Err(store::Error::OperationConflict);
            }
            store.evict_cached_before(&account, &context, cutoff)
        })
        .await
    }
    /// Unread messages per folder, by folder ID.
    /// # Errors
    /// Rejects excessive account lists and storage failures.
    pub async fn unread_counts(&self, accounts: Vec<String>) -> Result<Vec<(i64, u32)>, Error> {
        self.ask(move |store| store.unread_counts(&accounts)).await
    }
    /// Persist a bounded authenticated LIST result while retaining offline folders.
    /// # Errors
    /// Rejects invalid names and failed durable writes.
    pub async fn remember_folders(
        &self,
        account: String,
        names: Vec<String>,
        inbox: String,
    ) -> Result<(), Error> {
        self.commit(move |store| store.remember_folders(&account, &names, &inbox))
            .await
    }
    /// Queue moving a conversation out of a folder (or the inbox), hiding it locally. No
    /// sync pass may claim it before `not_before`, which is the Undo window.
    /// # Errors
    /// Rejects unknown destinations, nothing to move and stale context.
    pub async fn queue_move(
        &self,
        account: String,
        message: i64,
        source: store::moves::Source,
        destination: String,
        context: String,
        not_before: i64,
    ) -> Result<u32, Error> {
        self.commit(move |store| {
            store.queue_move_after(
                &account,
                message,
                source,
                &destination,
                &context,
                not_before,
            )
        })
        .await
    }
    /// Cancel a conversation's queued moves if none reached the server.
    /// # Errors
    /// Rejects moves already attempted and storage failures.
    pub async fn undo_move(&self, account: String, message: i64) -> Result<(), Error> {
        self.commit(move |store| store.undo_move(&account, message))
            .await
    }
    /// Claim the next queued move.
    /// # Errors
    /// Rejects concurrent claims and storage failures.
    pub async fn begin_move(
        &self,
        account: String,
        context: String,
    ) -> Result<Option<MoveAttempt>, Error> {
        self.claim(
            move |store| store.begin_move(&account, &context),
            |store, attempt| {
                if let Some(attempt) = attempt {
                    let _failed = store.finish_move(&attempt, false);
                }
            },
        )
        .await
    }
    /// Commit the exact attempt's result.
    /// # Errors
    /// Rejects stale attempts and storage failures.
    pub async fn finish_move(&self, attempt: MoveAttempt, moved: bool) -> Result<(), Error> {
        self.commit(move |store| store.finish_move(&attempt, moved))
            .await
    }
    /// Give up on a move this server can never do.
    /// # Errors
    /// Rejects stale attempts and storage failures.
    pub async fn abandon_move(&self, attempt: MoveAttempt) -> Result<(), Error> {
        self.commit(move |store| store.abandon_move(&attempt)).await
    }
    /// Read permanent move refusals and the mailbox contexts that reported them.
    ///
    /// # Errors
    /// Returns store or worker errors.
    pub async fn move_warnings(
        &self,
        accounts: Vec<String>,
    ) -> Result<Vec<(String, String)>, Error> {
        self.ask(move |store| store.move_warnings(&accounts)).await
    }
    /// Dismiss a permanent move refusal for this mailbox context.
    ///
    /// # Errors
    /// Returns store or worker errors.
    pub async fn dismiss_move_warning(
        &self,
        account: String,
        context: String,
    ) -> Result<(), Error> {
        self.commit(move |store| store.dismiss_move_warning(&account, &context))
            .await
    }
    /// Requeue this account's failed moves.
    /// # Errors
    /// Returns storage failures.
    pub async fn retry_moves(&self, account: String) -> Result<(), Error> {
        self.commit(move |store| store.retry_moves(&account)).await
    }
    /// Whether a message waits for an Archive folder, after its Undo window.
    /// # Errors
    /// Returns storage failures.
    pub async fn archive_wanted(&self, account: String, context: String) -> Result<bool, Error> {
        self.ask(move |store| store.archive_wanted(&account, &context))
            .await
    }
    /// Give waiting messages their Archive folder, or put them back without one.
    /// # Errors
    /// Returns storage failures.
    pub async fn settle_archive(
        &self,
        account: String,
        folder: Option<String>,
    ) -> Result<(), Error> {
        self.commit(move |store| store.settle_archive(&account, folder.as_deref()))
            .await
    }
    /// The next accepted message still owing a copy in the Sent folder.
    /// # Errors
    /// Rejects damaged originals and storage failures.
    pub async fn pending_sent_copy(
        &self,
        account: String,
    ) -> Result<Option<outbox::SentCopy>, Error> {
        self.ask(move |store| store.pending_sent_copy(&account))
            .await
    }
    /// Record a completed Sent copy, without touching SMTP delivery state.
    /// # Errors
    /// Rejects a record that owes no copy and storage failures.
    pub async fn finish_sent_copy(&self, account: String, id: String) -> Result<(), Error> {
        self.commit(move |store| store.finish_sent_copy(&account, &id))
            .await
    }
    /// Record which folders serve the standard mail roles.
    /// # Errors
    /// Rejects duplicate roles and failed durable writes.
    pub async fn assign_folder_roles(
        &self,
        account: String,
        roles: Vec<(String, FolderRole)>,
    ) -> Result<(), Error> {
        self.commit(move |store| store.assign_folder_roles(&account, &roles))
            .await
    }
    /// Read bounded cached conversation members, including Sent/Archive ancestry.
    /// # Errors
    /// Rejects unknown/cross-account messages and unavailable storage.
    pub async fn conversation_messages(
        &self,
        account: String,
        message: i64,
    ) -> Result<Vec<Summary>, Error> {
        self.ask(move |store| store.conversation_messages(&account, message))
            .await
    }

    /// Read a bounded keyset page of cached originals, without opening any body.
    /// # Errors
    /// Rejects invalid/foreign identities, excessive pages and storage failures.
    pub async fn conversation_member_page(
        &self,
        account: String,
        message: i64,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<Summary>, Error> {
        self.ask(move |store| store.conversation_member_page(&account, message, after, limit))
            .await
    }

    /// Bind cached namespaces after authenticating this configuration.
    /// # Errors
    /// Returns invalid-context, account or storage failures.
    pub async fn bind_mailbox_context(
        &self,
        account: String,
        context: String,
    ) -> Result<bool, Error> {
        self.commit(move |store| store.bind_mailbox_context(&account, &context))
            .await
    }
    /// Persist an offline read/star intention before acknowledging the UI.
    /// # Errors
    /// Rejects stale server provenance, missing messages and storage failures.
    pub async fn set_flag(
        &self,
        account: String,
        message: i64,
        flag: FlagChange,
        desired: bool,
        context: String,
    ) -> Result<(), Error> {
        self.commit(move |store| store.set_flag(&account, message, flag, desired, &context))
            .await
    }
    /// Undo a message's local flag intentions only before any network attempt.
    /// # Errors
    /// Rejects attempted/missing work and storage failures.
    pub async fn undo_flags(&self, account: String, message: i64) -> Result<(), Error> {
        self.commit(move |store| store.undo_flags(&account, message))
            .await
    }
    /// Commit and claim one exact UID flag assignment.
    /// # Errors
    /// Rejects concurrent claims, invalid context and storage failures.
    pub async fn begin_flag(
        &self,
        account: String,
        context: String,
    ) -> Result<Option<Attempt>, Error> {
        self.claim(
            move |store| store.begin_flag(&account, &context),
            |store, attempt| {
                if let Some(attempt) = attempt {
                    let _failed = store.fail_flag(&attempt, false);
                }
            },
        )
        .await
    }
    /// Persist a fresh server confirmation for the exact attempt token.
    /// # Errors
    /// Rejects stale/mismatched confirmations and storage failures.
    pub async fn confirm_flag(&self, attempt: Attempt, observed: Metadata) -> Result<(), Error> {
        self.commit(move |store| store.confirm_flag(&attempt, &observed))
            .await
    }
    /// Retain a failed/retired flag without implicitly retrying it.
    /// # Errors
    /// Rejects stale callbacks and storage failures.
    pub async fn fail_flag(&self, attempt: Attempt, conflict: bool) -> Result<(), Error> {
        self.commit(move |store| store.fail_flag(&attempt, conflict))
            .await
    }
    /// Explicitly retry failed idempotent flags, never SMTP submissions.
    /// # Errors
    /// Rejects invalid context and storage failures.
    pub async fn retry_flags(&self, account: String, context: String) -> Result<(), Error> {
        self.commit(move |store| store.retry_flags(&account, &context))
            .await
    }
    /// Read enabled accounts' pending/failed/retired flag counts.
    /// # Errors
    /// Rejects oversized selections and storage failures.
    pub async fn flag_counts(&self, accounts: Vec<String>) -> Result<Counts, Error> {
        self.ask(move |store| store.flag_counts(&accounts)).await
    }

    /// Recover a definite SMTP rejection as a new editable draft, cancelling its
    /// old immutable intent. Unknown/accepted mail is never implicitly reopened.
    ///
    /// # Errors
    /// Returns a phase/account/integrity or storage failure.
    pub async fn recover_draft(&self, account: String, id: String) -> Result<Draft, Error> {
        self.commit(move |store| store.recover_draft(&account, &id))
            .await
    }
    /// Persist one editor revision without blocking the UI.
    ///
    /// # Errors
    /// Rejects oversized input, stale/closed drafts and unavailable storage.
    pub async fn save_draft(&self, draft: Draft) -> Result<(), Error> {
        if draft.content.body.len() > mailstronaut_mail::compose::MAX_BODY_BYTES
            || draft.content.references.len() > 256
        {
            return Err(Error::InvalidRequest);
        }
        let size = [
            &draft.content.from,
            &draft.content.to,
            &draft.content.cc,
            &draft.content.bcc,
            &draft.content.subject,
        ]
        .into_iter()
        .chain(&draft.content.references)
        .try_fold(draft.content.body.len(), |total, value| {
            total.checked_add(value.len())
        });
        if size.is_none_or(|size| size > outbox::MAX_DRAFT_BYTES) {
            return Err(Error::InvalidRequest);
        }
        self.commit(move |store| store.save_draft(&draft)).await
    }
    /// Add owned files on the blocking storage owner.
    /// # Errors
    /// Rejects stale drafts, oversized files and storage failures.
    pub async fn add_attachments(
        &self,
        draft: Draft,
        files: Vec<mailstronaut_mail::compose::AttachmentData>,
    ) -> Result<Draft, Error> {
        mailstronaut_mail::compose::validate_attachments(&files)
            .map_err(|_| Error::InvalidRequest)?;
        self.commit(move |store| store.add_draft_attachments(&draft, files))
            .await
    }
    /// Remove one exact draft-local file.
    /// # Errors
    /// Rejects stale drafts, unknown identifiers and storage failures.
    pub async fn remove_attachment(&self, draft: Draft, id: String) -> Result<Draft, Error> {
        self.commit(move |store| store.remove_draft_attachment(&draft, &id))
            .await
    }
    /// Retain file snapshots when the user switches sending accounts.
    /// # Errors
    /// Rejects stale drafts, unknown accounts and storage failures.
    pub async fn copy_draft(
        &self,
        draft: Draft,
        account: String,
        from: String,
    ) -> Result<Draft, Error> {
        self.commit(move |store| store.copy_draft(&draft, &account, from))
            .await
    }
    /// Close an editable draft without sending it, retaining its tombstone.
    ///
    /// # Errors
    /// Rejects missing/closed/foreign drafts and storage failures.
    pub async fn discard_draft(&self, account: String, id: String) -> Result<(), Error> {
        self.commit(move |store| store.discard_draft(&account, &id))
            .await
    }
    /// Load an editable, account-scoped saved draft.
    ///
    /// # Errors
    /// Returns a missing, invalid or unavailable-storage error.
    pub async fn draft(&self, account: String, id: String) -> Result<Draft, Error> {
        self.ask(move |store| store.draft(&account, &id)).await
    }
    /// List at most 100 drafts belonging to enabled accounts.
    ///
    /// # Errors
    /// Returns a request/metadata/storage error.
    pub async fn drafts(&self, accounts: Vec<String>) -> Result<Vec<DraftSummary>, Error> {
        self.ask(move |store| store.drafts(&accounts)).await
    }
    /// Freeze exactly the displayed, committed editor revision.
    ///
    /// # Errors
    /// Rejects stale/closed/invalid drafts and failed durable writes.
    pub async fn queue_draft(
        &self,
        account: String,
        id: String,
        revision: u64,
        server_saves_sent: bool,
    ) -> Result<outbox::Summary, Error> {
        self.commit(move |store| store.queue_draft(&account, &id, revision, server_saves_sent))
            .await
    }
    /// The last answer sent, or on its way, for an event.
    ///
    /// # Errors
    /// Reports storage or decoding failures.
    pub async fn answered(
        &self,
        account: String,
        event: String,
    ) -> Result<Option<mailstronaut_mail::compose::Answer>, Error> {
        self.ask(move |store| store.answered(&account, &event))
            .await
    }
    /// Persist submission intent before returning the original to the network task.
    ///
    /// # Errors
    /// Rejects non-pending/wrong-account/damaged records.
    pub async fn begin_submission(&self, account: String, id: String) -> Result<Submission, Error> {
        self.claim(
            move |store| store.begin_submission(&account, &id),
            |store, submission| {
                // The network task never had the claim, so nothing was sent.
                let _cancelled = store.finish_submission(
                    &submission,
                    mailstronaut_mail::smtp::Outcome::CancelledBeforeSubmission,
                );
            },
        )
        .await
    }
    /// Persist only this claimed attempt's result; never retry Unknown implicitly.
    ///
    /// # Errors
    /// Rejects stale attempts and failed durable writes.
    pub async fn finish_submission(
        &self,
        submission: Submission,
        outcome: mailstronaut_mail::smtp::Outcome,
    ) -> Result<(), Error> {
        self.commit(move |store| store.finish_submission(&submission, outcome))
            .await
    }
    /// Explicit retry of the same frozen original, with separate Unknown consent.
    ///
    /// # Errors
    /// Rejects accepted, active or unconfirmed unknown records.
    pub async fn retry_submission(
        &self,
        account: String,
        id: String,
        confirm_unknown: bool,
    ) -> Result<(), Error> {
        self.commit(move |store| store.retry_submission(&account, &id, confirm_unknown))
            .await
    }
    /// Cancel a pending intent and recover its draft before network submission.
    ///
    /// # Errors
    /// Rejects in-flight, accepted or unknown records.
    pub async fn cancel_submission(&self, account: String, id: String) -> Result<(), Error> {
        self.commit(move |store| store.cancel_submission(&account, &id))
            .await
    }
    /// List bounded outgoing state for enabled accounts.
    ///
    /// # Errors
    /// Returns a request/metadata/storage error.
    pub async fn outbox(&self, accounts: Vec<String>) -> Result<Vec<outbox::Summary>, Error> {
        self.ask(move |store| store.outbox(&accounts)).await
    }
    /// Apply server flags without rereading a cached original.
    ///
    /// # Errors
    /// Returns a redacted identity, generation or worker failure.
    pub async fn observe_membership(
        &self,
        account: String,
        membership: Membership,
    ) -> Result<bool, Error> {
        self.ask(move |store| store.observe_membership(&account, membership))
            .await
    }
    /// Retire memberships absent from a complete, unfiltered UID search.
    ///
    /// # Errors
    /// Returns a redacted invalid/stale snapshot or storage failure.
    pub async fn reconcile_span(
        &self,
        account: String,
        snapshot: UidSnapshot,
    ) -> Result<(), Error> {
        self.ask(move |store| store.reconcile_span(&account, &snapshot))
            .await
    }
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

    /// Register an active account without deleting disabled accounts' data.
    ///
    /// # Errors
    /// Returns a redacted worker or storage error.
    pub async fn ensure_account(&self, account: String) -> Result<(), Error> {
        self.ask(move |store| store.ensure_account(&account)).await
    }
    /// Cache a discovered folder, preserving a previously selected generation.
    ///
    /// # Errors
    /// Returns a redacted worker, identity or storage error.
    pub async fn ensure_folder(
        &self,
        account: String,
        name: String,
        inbox: bool,
    ) -> Result<Folder, Error> {
        self.ask(move |store| store.ensure_folder(&account, &name, inbox))
            .await
    }
    /// Apply SELECT's UID namespace before body/flag work is accepted.
    ///
    /// # Errors
    /// Returns a redacted worker, identity or storage error.
    pub async fn select_folder(
        &self,
        account: String,
        folder: i64,
        validity: core::num::NonZeroU32,
    ) -> Result<(), Error> {
        self.ask(move |store| store.select_folder(&account, folder, validity))
            .await
    }
    /// The durable history pass of one folder, if one was started.
    ///
    /// # Errors
    /// Returns a redacted worker or storage error.
    pub async fn backfill_pass(
        &self,
        account: String,
        folder: i64,
    ) -> Result<Option<store::backfill::Pass>, Error> {
        self.ask(move |store| store.backfill_pass(&account, folder))
            .await
    }
    /// How much of each folder's history is cached, for the accounts asked about.
    ///
    /// # Errors
    /// Returns a redacted worker or storage error.
    pub async fn coverage(
        &self,
        accounts: Vec<String>,
    ) -> Result<Vec<store::backfill::FolderCoverage>, Error> {
        self.ask(move |store| store.coverage(&accounts)).await
    }

    /// Store a history pass once the window it describes has committed.
    ///
    /// # Errors
    /// Returns a redacted worker or storage error.
    pub async fn save_backfill(
        &self,
        account: String,
        folder: i64,
        pass: store::backfill::Pass,
    ) -> Result<(), Error> {
        self.ask(move |store| store.save_backfill(&account, folder, &pass))
            .await
    }
    /// Enqueue one bounded original. Backpressure suspends the caller without
    /// blocking the GUI or retaining an unbounded number of message bodies.
    ///
    /// # Errors
    /// Returns a redacted size, UID generation, identity or storage error.
    pub async fn cache_message(
        &self,
        account: String,
        membership: Membership,
        received_at: i64,
        gmail: Option<GmailId>,
        original: Vec<u8>,
    ) -> Result<i64, Error> {
        if original.len() > mime::MAX_INPUT_BYTES {
            return Err(Error::InvalidRequest);
        }
        self.ask(move |store| {
            store.cache_message(&account, membership, received_at, gmail, &original)
        })
        .await
    }
    /// Obtain an immutable, bounded page for currently enabled accounts.
    ///
    /// # Errors
    /// Returns a redacted request, storage or worker error.
    pub async fn inbox(
        &self,
        accounts: Vec<String>,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<Vec<Summary>, Error> {
        self.ask(move |store| store.inbox(&accounts, after, limit))
            .await
    }
    /// Read a verified original for exactly this account/message identity.
    ///
    /// # Errors
    /// Returns a redacted integrity, storage or worker error.
    pub async fn message(&self, account: String, id: i64) -> Result<Projection, Error> {
        self.ask(move |store| store.message(&account, id)).await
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
    fs::create_dir_all(root).map_err(|_| Error::Storage)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).map_err(|_| Error::Storage)?;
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
        .map_err(|_| Error::Storage)?,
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
mod tests {
    use super::*;

    /// Hand a request over, and leave without waiting for its answer.
    async fn abandon<T>(request: impl Future<Output = Result<T, Error>>) {
        let mut request = Box::pin(request);
        let first = std::future::poll_fn(|cx| std::task::Poll::Ready(request.as_mut().poll(cx)));
        assert!(
            first.await.is_pending(),
            "the request was accepted, not answered"
        );
    }

    #[tokio::test]
    async fn a_full_store_queue_defers_admission_without_committing_cancelled_requests() {
        let root = tempfile::tempdir().expect("fixture");
        let owner = Worker::open(root.path().to_owned()).await.expect("owner");
        let handle = owner.handle();
        assert_eq!(handle.0.max_capacity(), 16);
        let reserved = handle.0.reserve_many(16).await.expect("all queue slots");
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(25),
                handle.ensure_account("cancelled".into()),
            )
            .await
            .is_err()
        );
        drop(reserved);
        handle
            .ensure_account("admitted".into())
            .await
            .expect("room");
        owner.shutdown().await.expect("shutdown");
        let database = rusqlite::Connection::open(root.path().join("mail.sqlite3")).expect("store");
        let accounts: String = database
            .query_row("SELECT group_concat(id) FROM accounts", [], |row| {
                row.get(0)
            })
            .expect("only the admitted request committed");
        assert_eq!(accounts, "admitted");
    }

    #[tokio::test]
    async fn accepted_draft_and_smtp_result_commands_survive_dropped_ui_waiters() {
        let root = tempfile::tempdir().expect("fixture");
        let owner = Worker::open(root.path().to_owned()).await.expect("owner");
        let handle = owner.handle();
        handle.ensure_account("a".into()).await.expect("account");
        let mut draft = Draft::new("a".into(), "sender@example.test".into());
        draft.content.to = "to@example.test".into();
        draft.content.body = "Durable synthetic edit.".into();
        abandon(handle.save_draft(draft.clone())).await;
        assert_eq!(
            handle
                .draft("a".into(), draft.id.clone())
                .await
                .expect("FIFO barrier")
                .content
                .body,
            "Durable synthetic edit."
        );
        let queued = handle
            .queue_draft("a".into(), draft.id, draft.revision, false)
            .await
            .expect("freeze");
        let submission = handle
            .begin_submission("a".into(), queued.id.clone())
            .await
            .expect("claim");
        abandon(handle.finish_submission(submission, mailstronaut_mail::smtp::Outcome::Accepted))
            .await;
        assert_eq!(
            handle.outbox(vec!["a".into()]).await.expect("FIFO barrier")[0].phase,
            outbox::Phase::Accepted,
            "known DATA acknowledgment must not turn ambiguous because a view closed"
        );
        owner.shutdown().await.expect("shutdown");
    }
}
