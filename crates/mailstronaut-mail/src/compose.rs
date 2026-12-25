//! Turns a draft into the message that is sent.

use core::{error::Error as StdError, fmt};

use lettre::{
    Message,
    address::Envelope,
    message::{
        Attachment, Body, Mailbox, Mailboxes, MultiPart, SinglePart,
        header::{Cc, ContentTransferEncoding, ContentType, To},
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    address,
    rich::{self, Styles},
};

/// Maximum decoded editor body in the initial composer.
pub const MAX_BODY_BYTES: usize = 256 * 1024;
/// Maximum complete frozen MIME original, matching local message storage.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
/// Maximum decoded attachment bytes in one draft (leaves room for MIME encoding).
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// Maximum attachments in one editable or frozen message.
pub const MAX_ATTACHMENTS: usize = 16;

/// Owned file contents; diagnostics omit filenames and bytes.
#[derive(Clone)]
pub struct AttachmentData {
    /// Basename displayed to the recipient, never used as a storage path.
    pub name: String,
    /// A private snapshot of the selected file.
    pub bytes: Vec<u8>,
}
impl fmt::Debug for AttachmentData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AttachmentData(<private file>)")
    }
}

/// Check a displayed attachment basename, without interpreting it as a path.
#[must_use]
pub fn valid_attachment_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
}

/// Validate the complete decoded attachment budget before MIME allocation.
/// # Errors
/// Rejects unsafe names, excessive count or total bytes.
pub fn validate_attachments(files: &[AttachmentData]) -> Result<(), Error> {
    if files.len() > MAX_ATTACHMENTS
        || files.iter().any(|file| !valid_attachment_name(&file.name))
        || files
            .iter()
            .try_fold(0usize, |n, f| n.checked_add(f.bytes.len()))
            .is_none_or(|n| n > MAX_ATTACHMENT_BYTES)
    {
        return Err(Error::TooLarge);
    }
    Ok(())
}

/// Editable local content. Debug intentionally omits all headers and body text.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    /// Single explicit sender address/identity, parsed with lettre.
    pub from: String,
    /// Comma-separated RFC mailboxes, including quoted display names.
    pub to: String,
    /// Visible copy recipients.
    pub cc: String,
    /// Envelope-only blind recipients; never present in frozen visible headers.
    pub bcc: String,
    /// Plain decoded subject, without control characters.
    pub subject: String,
    /// Plain UTF-8 body, encoded by lettre.
    pub body: String,
    /// Emphasis within the body. Lists are part of its text.
    #[serde(default)]
    pub styles: Styles,
    /// The earlier message sent below the body. The editor keeps it folded until asked.
    #[serde(default)]
    pub quote: String,
    /// Parent identifier without angle brackets, if replying.
    pub in_reply_to: Option<String>,
    /// Ancestors without angle brackets, in original order.
    pub references: Vec<String>,
    /// What the message answers to an invitation, for the calendar of whoever asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

/// Whether somebody comes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    /// Yes.
    Accepted,
    /// Perhaps.
    Tentative,
    /// No.
    Declined,
}

/// The part of an answer to an invitation that programs read.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The answer as calendar data.
    pub calendar: String,
    /// The event it is about.
    pub event: String,
    /// The version of the event it is about.
    pub sequence: i64,
    /// What it says.
    pub choice: Choice,
}
impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Answer(<private mail>)")
    }
}
impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Content(<private mail>)")
    }
}

/// Immutable message and its separate SMTP envelope. Persist this once; retries
/// must reuse its ID and bytes rather than rebuilding Content.
#[derive(Clone)]
pub struct Frozen {
    id: String,
    envelope: Envelope,
    original: Vec<u8>,
}
impl fmt::Debug for Frozen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Frozen(<private mail>)")
    }
}

/// Redacted composition failures; invalid input is never embedded in diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Invalid/oversized header, address, identifier or body.
    Invalid,
    /// The complete message is too large.
    TooLarge,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid or oversized message fields",
            Self::TooLarge => "message exceeds the supported submission size",
        })
    }
}
impl StdError for Error {}

/// Format an explicitly configured address/display name using the MIME library.
///
/// # Errors
/// Rejects invalid addresses or control characters in a display name.
pub fn sender(address: &str, name: &str) -> Result<String, Error> {
    if address.len() > 4096 || name.len() > 4096 || name.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    Ok(Mailbox::new(
        (!name.is_empty()).then(|| name.into()),
        address::parse(address).ok_or(Error::Invalid)?,
    )
    .to_string())
}

/// The bare address of a sender written with a name.
///
/// # Errors
/// Rejects anything but one mailbox.
pub fn address(sender: &str) -> Result<String, Error> {
    Ok(mailbox(sender)?.email.to_string())
}

impl Content {
    /// Everything the message says: what was written, then the earlier message.
    #[must_use]
    pub fn text(&self) -> String {
        let body = rich::plain(&self.body);
        let written = body.trim_end();
        match (written.is_empty(), self.quote.is_empty()) {
            (_, true) => body,
            (true, false) => self.quote.clone(),
            (false, false) => format!("{written}\n\n{}", self.quote),
        }
    }

    /// Validate editable fields without generating a Message-ID or contacting a server.
    ///
    /// # Errors
    /// Rejects malformed/oversized fields and missing recipients.
    pub fn validate(&self) -> Result<(), Error> {
        for header in [&self.from, &self.to, &self.cc, &self.bcc, &self.subject] {
            if header.len() > 4096 || header.chars().any(char::is_control) {
                return Err(Error::Invalid);
            }
        }
        if self.body.len() + self.quote.len() > MAX_BODY_BYTES || self.references.len() > 256 {
            return Err(Error::TooLarge);
        }
        mailbox(&self.from)?;
        let count = recipients(&self.to)?.len()
            + recipients(&self.cc)?.len()
            + recipients(&self.bcc)?.len();
        if count == 0 || count > 256 {
            return Err(Error::Invalid);
        }
        if self
            .in_reply_to
            .iter()
            .chain(&self.references)
            .any(|id| !valid_id(id))
            || self.references.iter().map(String::len).sum::<usize>() > 4096
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    /// Freeze a typed, UTF-8 plain message once, with a UUID-based Message-ID.
    ///
    /// # Errors
    /// Rejects invalid content or a message exceeding the original byte budget.
    pub fn freeze(&self) -> Result<Frozen, Error> {
        self.freeze_with_attachments(&[])
    }

    /// Freeze owned attachments using lettre's standard multipart MIME builder.
    /// # Errors
    /// Rejects invalid content, attachment metadata or encoded message size.
    pub fn freeze_with_attachments(&self, files: &[AttachmentData]) -> Result<Frozen, Error> {
        self.validate()?;
        validate_attachments(files)?;
        let from = mailbox(&self.from)?;
        // Mail filters distrust an identifier whose domain has nothing to do with the sender's.
        let domain = Some(from.email.domain()).filter(|domain| domain.is_ascii());
        let id = format!("{}@{}", uuid::Uuid::new_v4(), domain.unwrap_or("localhost"));
        let (to, cc, bcc) = (
            recipients(&self.to)?,
            recipients(&self.cc)?,
            recipients(&self.bcc)?,
        );
        let everybody = to.iter().chain(&cc).chain(&bcc);
        let everybody = everybody.map(|mailbox| mailbox.email.clone()).collect();
        // Blind recipients are only here, never in the headers.
        let envelope = Envelope::new(Some(from.email.clone()), everybody);
        let mut builder = Message::builder()
            .envelope(envelope.map_err(|_| Error::Invalid)?)
            .from(from)
            // Lettre drops one of two spaces between encoded words, and with it the other.
            .subject(
                self.subject
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            )
            .message_id(Some(format!("<{id}>")));
        // All at once: to add one more, the library would read the header again, and drop a long address.
        if !to.is_empty() {
            builder = builder.mailbox(To::from(Mailboxes::from(to)));
        }
        if !cc.is_empty() {
            builder = builder.mailbox(Cc::from(Mailboxes::from(cc)));
        }
        if let Some(parent) = &self.in_reply_to {
            builder = builder.in_reply_to(format!("<{parent}>"));
        }
        if !self.references.is_empty() {
            builder = builder.references(
                self.references
                    .iter()
                    .map(|id| format!("<{id}>"))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        let html = rich::html(&self.body, &self.styles, &self.quote);
        let formatted = (html.is_some() || self.answer.is_some()).then(|| {
            let mut parts = MultiPart::alternative().singlepart(SinglePart::plain(self.text()));
            if let Some(html) = html {
                parts = parts.singlepart(SinglePart::html(html));
            }
            match &self.answer {
                Some(answer) => parts.singlepart(
                    SinglePart::builder()
                        .header(answer_type())
                        .body(answer.calendar.clone()),
                ),
                None => parts,
            }
        });
        let message = if files.is_empty() {
            match formatted {
                Some(formatted) => builder.multipart(formatted),
                None => builder.header(ContentType::TEXT_PLAIN).body(self.text()),
            }
        } else {
            let mut multipart = formatted.map_or_else(
                || MultiPart::mixed().singlepart(SinglePart::plain(self.text())),
                |formatted| MultiPart::mixed().multipart(formatted),
            );
            for file in files {
                // Base64 keeps every byte. A text file sent as text would have its line endings
                // changed on the way, or be refused by a server.
                let body =
                    Body::new_with_encoding(file.bytes.clone(), ContentTransferEncoding::Base64)
                        .map_err(|_| Error::Invalid)?;
                multipart = multipart
                    .singlepart(Attachment::new(file.name.clone()).body(body, content_type(file)?));
            }
            builder.multipart(multipart)
        }
        .map_err(|_| Error::Invalid)?;
        let mut original = message.formatted();
        // SMTP must terminate the final data line with CRLF. Freeze that byte
        // sequence now so submission and a later Sent copy remain identical.
        if !original.ends_with(b"\r\n") {
            original.extend_from_slice(b"\r\n");
        }
        if original.len() > MAX_MESSAGE_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(Frozen {
            id,
            envelope: message.envelope().clone(),
            original,
        })
    }
}

impl Frozen {
    /// Compare an enabled sender identity using the library's address type.
    #[must_use]
    pub fn sender_is(&self, address: &str) -> bool {
        address::parse(address).is_some_and(|address| self.envelope.from() == Some(&address))
    }
    /// Original ID, without angle brackets, retained across retries/reconciliation.
    #[must_use]
    pub fn message_id(&self) -> &str {
        &self.id
    }
    /// Separate envelope, including blind recipients.
    #[must_use]
    pub const fn envelope(&self) -> &Envelope {
        &self.envelope
    }
    /// Exactly the immutable bytes submitted to SMTP and later copied to Sent.
    #[must_use]
    pub fn original(&self) -> &[u8] {
        &self.original
    }

    /// Reconstruct a previously frozen private outbox record, without rebuilding
    /// MIME or allocating a new ID. The store separately verifies the blob hash.
    ///
    /// # Errors
    /// Rejects invalid envelope/ID or oversized/empty stored bytes.
    pub fn restore(
        id: String,
        sender: &str,
        recipients: Vec<String>,
        original: Vec<u8>,
    ) -> Result<Self, Error> {
        if !valid_id(&id)
            || recipients.is_empty()
            || recipients.len() > 256
            || original.is_empty()
            || !original.ends_with(b"\r\n")
            || original.len() > MAX_MESSAGE_BYTES
        {
            return Err(Error::Invalid);
        }
        let sender = address::parse(sender).ok_or(Error::Invalid)?;
        let recipients = recipients
            .into_iter()
            .map(|value| address::parse(&value).ok_or(Error::Invalid))
            .collect::<Result<Vec<_>, _>>()?;
        let envelope = Envelope::new(Some(sender), recipients).map_err(|_| Error::Invalid)?;
        Ok(Self {
            id,
            envelope,
            original,
        })
    }
}

/// The type by which calendars recognise an answer.
fn answer_type() -> ContentType {
    ContentType::parse("text/calendar; method=REPLY; charset=utf-8")
        .unwrap_or(ContentType::TEXT_PLAIN)
}

/// The type a recipient's program uses to choose an icon and a preview, from the file's name.
fn content_type(file: &AttachmentData) -> Result<ContentType, Error> {
    let guessed = mime_guess::from_path(&file.name)
        .first_raw()
        // MIME forbids encoding a message inside a message, so those travel as plain files.
        .filter(|kind| !kind.starts_with("message/") && !kind.starts_with("multipart/"))
        .unwrap_or("application/octet-stream");
    let kind = if guessed.starts_with("text/") && core::str::from_utf8(&file.bytes).is_ok() {
        format!("{guessed}; charset=utf-8")
    } else {
        guessed.to_owned()
    };
    ContentType::parse(&kind).map_err(|_| Error::Invalid)
}
fn recipients(value: &str) -> Result<Vec<Mailbox>, Error> {
    // A comma after the last recipient only invites another one.
    let value = value.trim_end_matches(|c: char| c == ',' || c.is_whitespace());
    if value.trim().is_empty() {
        return Ok(Vec::new());
    }
    address::list(value).ok_or(Error::Invalid)
}
fn mailbox(value: &str) -> Result<Mailbox, Error> {
    let mut mailboxes = address::list(value).ok_or(Error::Invalid)?.into_iter();
    match (mailboxes.next(), mailboxes.next()) {
        (Some(mailbox), None) => Ok(mailbox),
        _ => Err(Error::Invalid),
    }
}
/// Whether an ancestry token fits the header policy, without angle brackets.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 998
        && id.is_ascii()
        && !id.chars().any(|character| {
            character.is_ascii_whitespace()
                || character.is_ascii_control()
                || matches!(character, '<' | '>')
        })
}
