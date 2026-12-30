//! Moves and marks waiting for the server.

use crate::store::{
    self,
    browse::Scope,
    flags::{Attempt, Confirmed},
    moves::MoveAttempt,
};
use mailstronaut_mail::imap::{FlagChange, Metadata};

use super::{Error, Handle};

impl Handle {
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

    /// Give up on a move, and say if this server can never do any.
    /// # Errors
    /// Rejects stale attempts and storage failures.
    pub async fn abandon_move(&self, attempt: MoveAttempt, never: bool) -> Result<(), Error> {
        self.commit(move |store| store.abandon_move(&attempt, never))
            .await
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

    /// Store a read or star change, also while offline.
    /// # Errors
    /// Rejects stale server identities, missing messages and storage failures.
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

    /// Mark everything unread in a place as read, also while offline.
    /// # Errors
    /// Rejects stale server identities, foreign places and storage failures.
    pub async fn mark_all_read(
        &self,
        account: String,
        scope: Scope,
        context: String,
    ) -> Result<usize, Error> {
        self.commit(move |store| store.mark_all_read(&account, &scope, &context))
            .await
    }

    /// Commit and claim changes that one command can make.
    /// # Errors
    /// Rejects concurrent claims, invalid context and storage failures.
    pub async fn begin_flags(
        &self,
        account: String,
        context: String,
    ) -> Result<Option<Attempt>, Error> {
        self.claim(
            move |store| store.begin_flags(&account, &context),
            |store, attempt| {
                if let Some(attempt) = attempt {
                    let _failed = store.fail_flags(&attempt, false);
                }
            },
        )
        .await
    }

    /// Persist what the server shows after the exact attempt.
    /// # Errors
    /// Rejects stale attempts and storage failures.
    pub async fn confirm_flags(
        &self,
        attempt: Attempt,
        observed: Vec<Metadata>,
    ) -> Result<Confirmed, Error> {
        self.commit(move |store| store.confirm_flags(&attempt, &observed))
            .await
    }

    /// Keep failed or outdated flag changes without retrying them.
    /// # Errors
    /// Rejects stale callbacks and storage failures.
    pub async fn fail_flags(&self, attempt: Attempt, conflict: bool) -> Result<(), Error> {
        self.commit(move |store| store.fail_flags(&attempt, conflict))
            .await
    }

    /// Explicitly retry failed idempotent flags, never SMTP submissions.
    /// # Errors
    /// Rejects invalid context and storage failures.
    pub async fn retry_flags(&self, account: String, context: String) -> Result<(), Error> {
        self.commit(move |store| store.retry_flags(&account, &context))
            .await
    }
}
