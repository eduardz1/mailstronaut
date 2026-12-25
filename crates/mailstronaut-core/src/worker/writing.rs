//! Drafts, and messages waiting to be sent.

use crate::store::{
    drafts::{Draft, DraftSummary, MAX_DRAFT_BYTES},
    outbox::{self, Submission},
};

use super::{Error, Handle};

impl Handle {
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
        if draft.content.references.len() > 256 {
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
        if size.is_none_or(|size| size > MAX_DRAFT_BYTES) {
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
    /// Rejects stale/closed/invalid drafts and failed writes.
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

    /// What became of the event of an invitation after this message.
    ///
    /// # Errors
    /// Reports storage failures.
    pub async fn later(
        &self,
        account: String,
        message: i64,
        invitation: crate::invitation::Invitation,
    ) -> Result<Option<crate::store::events::Later>, Error> {
        self.ask(move |store| store.later(&account, message, &invitation))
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
    /// Rejects stale attempts and failed writes.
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

    /// List outgoing state for enabled accounts.
    ///
    /// # Errors
    /// Returns a request/metadata/storage error.
    pub async fn outbox(&self, accounts: Vec<String>) -> Result<Vec<outbox::Summary>, Error> {
        self.ask(move |store| store.outbox(&accounts)).await
    }
}
