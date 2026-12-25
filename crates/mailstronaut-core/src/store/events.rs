//! Which event a message is about, so that an invitation knows what a later message made of it.

use rusqlite::{Connection, OptionalExtension as _, params};

use super::{Error, Store};
use crate::{
    invitation::{Invitation, Purpose},
    mime::Projection,
};

/// What a later message says about the event of an invitation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Later {
    /// It does not take place.
    Cancelled,
    /// There is a newer version of it.
    Changed,
}

/// Note which event a message invites to or cancels.
pub(super) fn note(
    connection: &Connection,
    account: &str,
    message: i64,
    content: &Projection,
) -> rusqlite::Result<()> {
    let Some((_, event)) = Invitation::of(content) else {
        return Ok(());
    };
    if event.purpose == Purpose::Answered {
        return Ok(());
    }
    connection.execute(
        "INSERT OR REPLACE INTO events(message_id,account_id,event,sequence,cancelled)
         VALUES(?1,?2,?3,?4,?5)",
        params![
            message,
            account,
            event.event,
            event.sequence,
            event.purpose == Purpose::Cancelled
        ],
    )?;
    Ok(())
}

impl Store {
    /// What became of the event of an invitation after this message.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn later(
        &self,
        account: &str,
        message: i64,
        invitation: &Invitation,
    ) -> Result<Option<Later>, Error> {
        // The version decides, and the date only between messages about the same one.
        let mut newest = self.connection.prepare_cached(
            "SELECT e.message_id,e.sequence,e.cancelled,
                    m.received_at>=(SELECT received_at FROM messages WHERE account_id=?1 AND id=?3)
             FROM events e JOIN messages m ON m.id=e.message_id
             WHERE e.account_id=?1 AND e.event=?2
             ORDER BY e.sequence DESC,m.received_at DESC,m.id DESC LIMIT 1",
        )?;
        let mut newest = |event: &str| {
            let row = newest.query_row(params![account, event, message], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            });
            row.optional()
        };
        let own: Option<(i64, i64, bool, bool)> = newest(&invitation.event)?;
        if let Some((other, sequence, cancelled, _)) = own
            && other != message
        {
            if cancelled {
                return Ok(Some(Later::Cancelled));
            }
            if sequence > invitation.sequence {
                return Ok(Some(Later::Changed));
            }
        }
        // One day of a repeated event goes with all of them.
        let series = invitation.series();
        let all = if series == invitation.event {
            None
        } else {
            newest(&series)?
        };
        Ok(all
            .and_then(|(_, _, cancelled, after)| (cancelled && after).then_some(Later::Cancelled)))
    }
}
