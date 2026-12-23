//! Reminders.

use crate::store::{self};

use super::{Error, Handle};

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
}
