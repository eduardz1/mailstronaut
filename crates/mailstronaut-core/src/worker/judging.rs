//! Priority and deadlines, and the rules that sort mail.

use core::num::NonZeroU32;
use std::{collections::HashMap, sync::Arc};

use mailstronaut_config::Rule;

use crate::{mime::alike::Alike, store};
use tokio_util::sync::CancellationToken;

use super::{Error, Handle};

impl Handle {
    /// Current mail not yet analyzed by this policy, for whoever reads each account.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub async fn analysis_pending(
        &self,
        readers: Arc<HashMap<String, store::personal::Reader>>,
        policy: u32,
        since: store::analysis::Since,
        limit: u32,
    ) -> Result<Vec<store::analysis::AnalysisInput>, Error> {
        self.ask(move |store| store.analysis_pending(&readers, policy, since, limit))
            .await
    }

    /// The rest of the mail not yet analyzed by this policy, without what is known about it.
    /// # Errors
    /// Rejects invalid limits and reports storage failures.
    pub async fn older_pending(
        &self,
        accounts: Vec<String>,
        policy: u32,
        since: store::analysis::Since,
        limit: u32,
    ) -> Result<Vec<store::analysis::Older>, Error> {
        self.ask(move |store| store.older_pending(&accounts, policy, since, limit))
            .await
    }

    /// What analysis needs to know about these messages.
    /// # Errors
    /// Reports storage failures.
    pub async fn analysis_inputs(
        &self,
        readers: Arc<HashMap<String, store::personal::Reader>>,
        messages: Vec<i64>,
    ) -> Result<Vec<store::analysis::AnalysisInput>, Error> {
        self.ask(move |store| store.analysis_inputs(&readers, &messages))
            .await
    }

    /// Note that these messages want nothing.
    /// # Errors
    /// Reports storage failures.
    pub async fn pass_over(
        &self,
        messages: Vec<i64>,
        policy: u32,
        data: String,
    ) -> Result<(), Error> {
        self.commit(move |store| store.pass_over(&messages, policy, &data))
            .await
    }

    /// Store priority results, unless a dismissal is there, only while its configuration remains active.
    /// # Errors
    /// Reports storage failures.
    pub async fn store_analysis(
        &self,
        results: Vec<store::analysis::AnalysisResult>,
        active: CancellationToken,
    ) -> Result<(), Error> {
        self.commit(move |store| store.store_analysis(&results, || !active.is_cancelled()))
            .await
    }

    /// Those of these messages outside the inbox that the reader should hear about.
    /// # Errors
    /// Reports storage failures.
    pub async fn worth_announcing(
        &self,
        messages: Vec<i64>,
        since: i64,
        now: i64,
    ) -> Result<Vec<(String, store::analysis::NewMail)>, Error> {
        self.ask(move |store| store.worth_announcing(&messages, since, now))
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

    /// All that arrives in this inbox from now on is new mail.
    /// # Errors
    /// Reports storage failures.
    pub async fn sort_from(&self, folder: i64, next: NonZeroU32) -> Result<(), Error> {
        self.commit(move |store| store.sort_from(folder, next))
            .await
    }

    /// Sort the new mail of an account. Returns how many go to another folder.
    /// # Errors
    /// Reports storage failures.
    pub async fn sort(
        &self,
        account: String,
        sorter: Arc<store::sorting::Sorter>,
        context: String,
    ) -> Result<u32, Error> {
        self.commit(move |store| store.sort(&account, &sorter, &context))
            .await
    }

    /// Sort all that is in the inbox of an account, however old it is. Others can use the database
    /// in between. The server is told `grace` seconds after all is sorted, so that it can be taken
    /// back until then.
    /// # Errors
    /// Reports storage failures. What was sorted before one stays so.
    pub async fn sort_inbox(
        &self,
        account: String,
        sorter: Arc<store::sorting::Sorter>,
        context: String,
        grace: i64,
    ) -> Result<store::sorting::Sorted, Error> {
        // Nobody can take back a part of it while the rest is still sorted.
        const MEANWHILE: i64 = 600;
        let now = || chrono::Utc::now().timestamp();
        let (mut below, mut done) = (Some(i64::MAX), store::sorting::Sorted::default());
        let until = now() + MEANWHILE;
        while let Some(from) = below {
            let (account, sorter, context) = (account.clone(), sorter.clone(), context.clone());
            let step = move |store: &mut store::Store| {
                store.sort_below(&account, &sorter, &context, from, until)
            };
            let some;
            (below, some) = self.commit(step).await?;
            done.add(some);
        }
        let (moved, until) = (done.moved.clone(), now() + grace);
        self.commit(move |store| store.hold_moves(&account, &moved, until))
            .await?;
        Ok(done)
    }

    /// Take back what sorting moved. Returns whether it was early enough for all.
    /// # Errors
    /// Reports storage failures.
    pub async fn undo_sorting(&self, account: String, moved: Vec<i64>) -> Result<bool, Error> {
        self.commit(move |store| store.undo_sorting(&account, &moved))
            .await
    }

    /// What these rules fit in the inbox: the subjects for each, newest first.
    /// # Errors
    /// Reports storage failures.
    pub async fn fitting(
        &self,
        account: String,
        rules: Vec<Rule>,
    ) -> Result<Vec<Vec<String>>, Error> {
        let mut found = vec![Vec::new(); rules.len()];
        let rules = Arc::new(rules);
        let mut below = Some(i64::MAX);
        while let Some(from) = below {
            let (account, rules) = (account.clone(), rules.clone());
            let step = move |store: &mut store::Store| store.fitting_below(&account, &rules, from);
            let some;
            (below, some) = self.ask(step).await?;
            for (found, some) in found.iter_mut().zip(some) {
                found.extend(some);
            }
        }
        let newest_first = |mut found: Vec<store::sorting::Dated>| {
            found.sort_by_key(|(date, _)| core::cmp::Reverse(*date));
            found.into_iter().map(|(_, subject)| subject).collect()
        };
        Ok(found.into_iter().map(newest_first).collect())
    }

    /// What a message has in common with others, and which of these rules is the first that fits it.
    /// # Errors
    /// Rejects an unknown message and reports storage failures.
    pub async fn alike(
        &self,
        account: String,
        message: i64,
        rules: Vec<Rule>,
    ) -> Result<(Vec<Alike>, Option<usize>), Error> {
        self.ask(move |store| store.alike(&account, message, &rules))
            .await
    }

    /// What each of these rules has done.
    /// # Errors
    /// Reports storage failures.
    pub async fn rules_used(
        &self,
        account: String,
        rules: Vec<Rule>,
    ) -> Result<Vec<store::sorting::Used>, Error> {
        self.ask(move |store| store.rules_used(&account, &rules))
            .await
    }
}
