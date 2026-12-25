//! What the server answers to a command, read to its end.
//!
//! The library passes over the word at the end. A refusal would look like an empty answer, and
//! what is not in an answer is taken for deleted.

use core::{
    num::{NonZeroU32, NonZeroU64},
    time::Duration,
};
use std::collections::BTreeSet;

use async_imap::{
    Session,
    imap_proto::{
        AttributeValue, BodyStructure, MailboxDatum, MessageSection, Response, SectionPath, Status,
    },
};

use super::{Error, Wire, protocol_error};

/// Send a command and hand over all that the server says before it is done. No answer may take
/// longer than `patience`.
///
/// # Errors
/// A refusal is `Refused`, and leaves the session as good as before.
pub(super) async fn ask(
    session: &mut Session<Wire>,
    command: String,
    patience: Duration,
    mut each: impl FnMut(&Response<'_>) -> Result<(), Error> + Send,
) -> Result<(), Error> {
    let asked = session.run_command(command).await.map_err(protocol_error)?;
    loop {
        let answer = tokio::time::timeout(patience, session.read_response())
            .await
            .map_err(|_| Error::TimedOut)?
            .map_err(|_| Error::Network)?
            .ok_or(Error::Disconnected)?;
        match answer.parsed() {
            Response::Done { tag, status, .. } if *tag == asked => {
                return match status {
                    Status::Ok => Ok(()),
                    Status::No => Err(Error::Refused),
                    _ => Err(Error::Protocol),
                };
            }
            other => each(other)?,
        }
    }
}

/// Search the selected mailbox.
pub(super) async fn search(
    session: &mut Session<Wire>,
    query: &str,
) -> Result<BTreeSet<NonZeroU32>, Error> {
    let mut found = BTreeSet::new();
    let command = format!("UID SEARCH {query}");
    ask(session, command, super::OPERATION_TIMEOUT, |answer| {
        if let Response::MailboxData(MailboxDatum::Search(uids)) = answer {
            found.extend(uids.iter().copied().filter_map(NonZeroU32::new));
        }
        Ok(())
    })
    .await?;
    Ok(found)
}

/// Fetch something of messages, which `command` names, with at most `most` answers.
pub(super) async fn fetch(
    session: &mut Session<Wire>,
    command: String,
    (most, patience): (usize, Duration),
    mut each: impl FnMut(Item<'_>) -> Result<(), Error> + Send,
) -> Result<(), Error> {
    let mut answers = 0;
    ask(session, command, patience, |answer| {
        let Response::Fetch(position, attributes) = answer else {
            return Ok(());
        };
        answers += 1;
        if answers > most {
            return Err(Error::ResponseLimit);
        }
        each(Item {
            position: *position,
            attributes,
        })
    })
    .await
}

/// What one answer to a FETCH says about a message.
pub(super) struct Item<'a> {
    pub position: u32,
    attributes: &'a [AttributeValue<'a>],
}

impl Item<'_> {
    fn find<T>(&self, wanted: impl FnMut(&AttributeValue<'_>) -> Option<T>) -> Option<T> {
        self.attributes.iter().find_map(wanted)
    }

    pub fn uid(&self) -> Option<NonZeroU32> {
        self.find(|value| match value {
            AttributeValue::Uid(uid) => NonZeroU32::new(*uid),
            _ => None,
        })
    }

    pub fn size(&self) -> Option<u32> {
        self.find(|value| match value {
            AttributeValue::Rfc822Size(size) => Some(*size),
            _ => None,
        })
    }

    pub fn gmail_id(&self) -> Option<NonZeroU64> {
        self.find(|value| match value {
            AttributeValue::GmailMsgId(id) => NonZeroU64::new(*id),
            _ => None,
        })
    }

    /// INTERNALDATE as UTC seconds.
    pub fn received_at(&self) -> Option<i64> {
        self.find(|value| match value {
            AttributeValue::InternalDate(date) => {
                chrono::DateTime::parse_from_str(date, "%d-%b-%Y %H:%M:%S %z").ok()
            }
            _ => None,
        })
        .map(|date| date.timestamp())
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.attributes.iter().any(|value| {
            matches!(value, AttributeValue::Flags(flags)
                if flags.iter().any(|flag| flag.eq_ignore_ascii_case(name)))
        })
    }

    pub fn structure(&self) -> Option<&BodyStructure<'_>> {
        self.attributes.iter().find_map(|value| match value {
            AttributeValue::BodyStructure(structure) => Some(structure),
            _ => None,
        })
    }

    /// A part of the message, or all of it.
    pub fn section(&self, path: Option<&SectionPath>) -> Option<&[u8]> {
        self.attributes.iter().find_map(|value| match value {
            AttributeValue::BodySection {
                section,
                data: Some(data),
                ..
            } if section.as_ref() == path => Some(data.as_ref()),
            _ => None,
        })
    }

    pub fn header(&self) -> Option<&[u8]> {
        self.section(Some(&SectionPath::Full(MessageSection::Header)))
    }
}
