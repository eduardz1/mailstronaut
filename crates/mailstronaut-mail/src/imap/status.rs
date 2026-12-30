//! Whether a folder changed, without opening it.

use async_imap::imap_proto::{MailboxDatum, Response, StatusAttribute};
use tokio_util::sync::CancellationToken;

use super::{Connection, Error, OPERATION_TIMEOUT, answers, limited, read::validate_mailbox};

/// What a folder looks like from outside. Two that are equal are of a folder without new, removed
/// or newly read mail.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Glance {
    uid_validity: Option<u32>,
    uid_next: Option<u32>,
    messages: Option<u32>,
    unread: Option<u32>,
    changes: Option<u64>,
}

impl Glance {
    /// Whether every change of a mark shows as well. Not every server counts changes.
    #[must_use]
    pub const fn shows_marks(self) -> bool {
        self.changes.is_some()
    }
}

impl Connection {
    /// Ask about a folder other than the selected one. Nothing in it changes.
    ///
    /// # Errors
    /// Returns a redacted error and drops the connection, unless the server only refused.
    pub async fn glance(
        &mut self,
        mailbox: &str,
        cancel: &CancellationToken,
    ) -> Result<Glance, Error> {
        validate_mailbox(mailbox)?;
        let changes = if self.supports("CONDSTORE") {
            " HIGHESTMODSEQ"
        } else {
            ""
        };
        let name = mailbox.replace('\\', "\\\\").replace('"', "\\\"");
        let command = format!("STATUS \"{name}\" (MESSAGES UIDNEXT UIDVALIDITY UNSEEN{changes})");
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let mut glance = Glance::default();
        let asked = answers::ask(&mut session, command, OPERATION_TIMEOUT, |answer| {
            let Response::MailboxData(MailboxDatum::Status { status, .. }) = answer else {
                return Ok(());
            };
            for value in status {
                match value {
                    StatusAttribute::Messages(count) => glance.messages = Some(*count),
                    StatusAttribute::UidNext(uid) => glance.uid_next = Some(*uid),
                    StatusAttribute::UidValidity(uid) => glance.uid_validity = Some(*uid),
                    StatusAttribute::Unseen(count) => glance.unread = Some(*count),
                    StatusAttribute::HighestModSeq(count) => glance.changes = Some(*count),
                    _ => {}
                }
            }
            Ok(())
        });
        let asked = limited(cancel, asked).await;
        self.keep(session, asked)?;
        if glance.uid_next.is_none() || glance.messages.is_none() {
            return Err(Error::Refused);
        }
        Ok(glance)
    }
}
