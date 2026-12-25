//! Keeping up with the folders on the server.

use crate::{
    mime::{self},
    store::{
        self,
        folders::{Folder, FolderRole},
        mailbox::{GmailId, Membership, UidSnapshot},
    },
};
use tokio_util::sync::CancellationToken;

use super::{Error, Handle};

impl Handle {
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
    /// Rejects outdated requests, stale mailbox contexts and storage failures.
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

    /// Remove the files of mail and drafts that are gone.
    ///
    /// # Errors
    /// Reports storage failures.
    pub async fn tidy(&self) -> Result<(), Error> {
        self.ask(crate::store::Store::collect_orphan_blobs).await
    }

    /// Persist an authenticated LIST result, and say how many moves lead nowhere now.
    /// # Errors
    /// Rejects invalid names and failed writes.
    pub async fn remember_folders(
        &self,
        account: String,
        names: Vec<String>,
        inbox: String,
    ) -> Result<usize, Error> {
        self.commit(move |store| store.remember_folders(&account, &names, &inbox))
            .await
    }

    /// Record which folders serve the standard mail roles.
    /// # Errors
    /// Rejects duplicate roles and failed writes.
    pub async fn assign_folder_roles(
        &self,
        account: String,
        roles: Vec<(String, FolderRole)>,
    ) -> Result<(), Error> {
        self.commit(move |store| store.assign_folder_roles(&account, &roles))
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
    ) -> Result<usize, Error> {
        self.ask(move |store| store.reconcile_span(&account, &snapshot))
            .await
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

    /// The history pass of one folder, if one was started.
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

    /// Forget a folder's pass, so that it is walked again.
    /// # Errors
    /// Returns a redacted worker or storage error.
    pub async fn forget_backfill(&self, account: String, folder: i64) -> Result<(), Error> {
        self.ask(move |store| store.forget_backfill(&account, folder))
            .await
    }

    /// Enqueue one original. Backpressure suspends the caller without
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
}
