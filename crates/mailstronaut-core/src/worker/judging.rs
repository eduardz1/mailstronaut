//! Priority and deadlines.

use crate::store::{self};
use tokio_util::sync::CancellationToken;

use super::{Error, Handle};

impl Handle {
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
}
