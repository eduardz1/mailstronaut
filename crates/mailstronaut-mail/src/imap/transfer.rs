//! Moves messages, and adds a copy of a sent one.

use core::num::NonZeroU32;

use tokio_util::sync::CancellationToken;

use super::{Connection, Error, limited, protocol_error, read::validate_mailbox, uid_search};

impl Connection {
    /// Create a folder and show it in other mail programs too. False means that the server
    /// refused, which leaves the connection usable.
    ///
    /// # Errors
    /// Returns a redacted protocol error and drops the connection.
    pub async fn create_folder(
        &mut self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, Error> {
        use async_imap::error::Error::{Bad, No};
        validate_mailbox(name)?;
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let created = limited(cancel, async {
            match session.create(name).await {
                Ok(()) => {}
                Err(No(_) | Bad(_)) => return Ok(false),
                Err(error) => return Err(protocol_error(error)),
            }
            // Only a convenience for programs that list subscribed folders alone.
            match session.subscribe(name).await {
                Ok(()) | Err(No(_) | Bad(_)) => Ok(true),
                Err(error) => Err(protocol_error(error)),
            }
        })
        .await?;
        self.session = Some(session);
        Ok(created)
    }

    /// Move one UID out of the selected mailbox. Without MOVE, this copies then
    /// removes that exact UID with UIDPLUS `UID EXPUNGE`. A server with neither is
    /// refused: a plain EXPUNGE would also remove other clients' deleted messages.
    ///
    /// # Errors
    /// Returns a redacted protocol or capability error, and drops the connection unless the
    /// server only refused.
    pub async fn move_message(
        &mut self,
        uid: NonZeroU32,
        destination: &str,
        cancel: &CancellationToken,
    ) -> Result<(), Error> {
        validate_mailbox(destination)?;
        let direct = self.supports("MOVE");
        if !direct && !self.supports("UIDPLUS") {
            return Err(Error::MoveUnavailable);
        }
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let set = uid.to_string();
        let moved = limited(cancel, async {
            if direct {
                session.uid_mv(&set, destination).await
            } else {
                session.uid_copy(&set, destination).await
            }
            .map_err(protocol_error)
        })
        .await;
        self.keep(session, moved)?;
        if direct {
            Ok(())
        } else {
            self.remove_message(uid, cancel).await
        }
    }

    /// Remove one UID, of which there is a copy elsewhere, from the selected mailbox.
    ///
    /// # Errors
    /// As [`Self::move_message`]. A server without UIDPLUS is refused.
    pub async fn remove_message(
        &mut self,
        uid: NonZeroU32,
        cancel: &CancellationToken,
    ) -> Result<(), Error> {
        if !self.supports("UIDPLUS") {
            return Err(Error::MoveUnavailable);
        }
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let removed = limited(cancel, async {
            for command in [
                format!("UID STORE {uid} +FLAGS.SILENT (\\Deleted)"),
                format!("UID EXPUNGE {uid}"),
            ] {
                let answer = session.run_command_and_check_ok(command).await;
                answer.map_err(protocol_error)?;
            }
            Ok(())
        })
        .await;
        self.keep(session, removed)
    }

    /// Whether the selected mailbox already holds this exact Message-ID.
    ///
    /// # Errors
    /// Rejects an identifier that cannot be quoted safely. Any other failure drops the connection.
    pub async fn has_message_id(
        &mut self,
        message_id: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, Error> {
        if !crate::compose::valid_id(message_id) || message_id.contains('"') {
            return Err(Error::Configuration);
        }
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        let query = format!("HEADER Message-ID \"<{message_id}>\"");
        let found = limited(cancel, uid_search(&mut session, &query)).await;
        let found = self.keep(session, found)?;
        Ok(!found.is_empty())
    }

    /// Store exactly these bytes as a read message in `mailbox`.
    ///
    /// # Errors
    /// Returns a redacted protocol error and drops the connection.
    pub async fn append(
        &mut self,
        mailbox: &str,
        original: &[u8],
        cancel: &CancellationToken,
    ) -> Result<(), Error> {
        validate_mailbox(mailbox)?;
        let mut session = self.session.take().ok_or(Error::Disconnected)?;
        limited(cancel, async {
            session
                .append(mailbox, Some("(\\Seen)"), None, original)
                .await
                .map_err(protocol_error)
        })
        .await?;
        self.session = Some(session);
        Ok(())
    }
}
