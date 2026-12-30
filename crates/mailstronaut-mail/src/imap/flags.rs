//! Marks messages as read or starred on the server.

use core::num::NonZeroU32;

use tokio_util::sync::CancellationToken;

use super::{Connection, Error, Metadata, limited, protocol_error};

/// Supported idempotent system flag assignments. No arbitrary command is accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlagChange {
    /// IMAP Seen: opening/fetching alone still never changes it.
    Seen,
    /// IMAP Flagged: a user-selected star.
    Starred,
}

impl Connection {
    /// Assign exactly one system flag to at most [`super::MAX_BATCH`] UIDs in the selected mailbox,
    /// and say what the server shows for each afterwards: a STORE that was answered with OK need
    /// not have changed anything, and an expunged UID is missing.
    /// The caller must first validate SELECT's UIDVALIDITY against the durable
    /// claim. No sequence identity escapes.
    /// Other flags/keywords are preserved using +/-FLAGS.SILENT, not replacement.
    ///
    /// # Errors
    /// Retires a failed/cancelled session, unless the server only refused.
    pub async fn set_flags(
        &mut self,
        uids: &[NonZeroU32],
        flag: FlagChange,
        desired: bool,
        cancel: &CancellationToken,
    ) -> Result<Vec<Metadata>, Error> {
        if self.session.is_none() {
            return Err(Error::Disconnected);
        }
        if uids.is_empty() || uids.len() > super::MAX_BATCH {
            return Err(Error::Configuration);
        }
        // The library represents both absent and explicitly empty PERMANENTFLAGS
        // with an empty vector. Require positive support, rather than confirming
        // a possible session-only change as a server assignment.
        let allowed = self
            .permanent_flags
            .is_some_and(|(seen, starred)| match flag {
                FlagChange::Seen => seen,
                FlagChange::Starred => starred,
            });
        if !allowed {
            return Err(Error::FlagUnavailable);
        }
        let query = match (flag, desired) {
            (FlagChange::Seen, true) => "+FLAGS.SILENT (\\Seen)",
            (FlagChange::Seen, false) => "-FLAGS.SILENT (\\Seen)",
            (FlagChange::Starred, true) => "+FLAGS.SILENT (\\Flagged)",
            (FlagChange::Starred, false) => "-FLAGS.SILENT (\\Flagged)",
        };
        let numbers: Vec<_> = uids.iter().map(ToString::to_string).collect();
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let command = format!("UID STORE {} {query}", numbers.join(","));
        let stored = limited(cancel, async {
            let answer = session.run_command_and_check_ok(command).await;
            answer.map_err(protocol_error)
        })
        .await;
        self.keep(session, stored)?;
        self.metadata(uids, cancel).await
    }
}
