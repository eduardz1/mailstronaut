//! Drafts that answer or forward a message.

use core::{error::Error as StdError, fmt};
use std::collections::BTreeSet;

use mailstronaut_config::Account;
use mailstronaut_mail::{
    address::{self, Address},
    compose::{self, AttachmentData, Content},
};

use crate::{
    mime::{Mailbox, Projection},
    store::drafts::Draft,
};

/// Explicit user-selected composition action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Address the declared Reply-To, or the original author.
    Reply,
    /// Also retain visible recipients, excluding every configured own identity.
    ReplyAll,
    /// Start a new thread with a plain-text copy. [`forwarded_files`] brings its files.
    Forward,
}

/// Static template errors, never quoting original headers or message text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// A safe, complete quotation is unavailable.
    Incomplete,
    /// Routing or subject fields cannot be represented safely.
    Addresses,
    /// Prepared content exceeds the existing composer budgets.
    TooLarge,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Incomplete=>"This message is incomplete or encrypted; automatic quotation is unavailable.",
            Self::Addresses=>"Reply addresses or headers could not be prepared safely. Start a new message instead.",
            Self::TooLarge=>"The quoted message exceeds the composer size limit. Start a new message instead.",
        })
    }
}
impl StdError for Error {}

/// Prepare a new editable local draft for the original receiving account.
///
/// All configured own addresses/aliases are excluded from recipients while the
/// sender always belongs to the receiving account. Only an explicit later Send
/// can freeze/submit it. No Bcc is copied to replies.
///
/// # Errors
/// Rejects incomplete/encrypted input, invalid routing fields and oversized quotes.
pub fn prepare(
    account: &Account,
    own_accounts: &[Account],
    message: &Projection,
    kind: Kind,
) -> Result<Draft, Error> {
    if message.status.encrypted_unsupported
        || message.status.headers_truncated
        || message.status.parts_truncated
        || message.status.body_truncated
    {
        return Err(Error::Incomplete);
    }
    let own = std::iter::once(&account.address)
        .chain(&account.aliases)
        .map(|address| address::parse(address).ok_or(Error::Addresses))
        .collect::<Result<Vec<_>, _>>()?;
    let all_own = own_accounts
        .iter()
        .chain(std::iter::once(account))
        .flat_map(|account| std::iter::once(&account.address).chain(&account.aliases))
        .map(|identity| {
            address::parse(identity)
                .map(|identity| identity_key(&identity))
                .ok_or(Error::Addresses)
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let is_self = |address: &Address| all_own.contains(&identity_key(address));
    let from = parse(&message.headers.from);
    let sent_by_self = !from.is_empty() && from.iter().all(|(address, _)| is_self(address));
    let receiving_identity =
        |address: &Address| own.iter().any(|identity| same_identity(identity, address));
    let sent_by_receiving =
        !from.is_empty() && from.iter().all(|(address, _)| receiving_identity(address));
    let receiving = if sent_by_receiving {
        &message.headers.from
    } else {
        &message.headers.to
    };
    let receiving = receiving
        .iter()
        .chain(&message.headers.cc)
        .chain(&message.headers.bcc)
        .filter_map(|mailbox| address::parse(mailbox.address.as_deref()?))
        .find(receiving_identity);
    // Use the configured spelling, not a case variant from an untrusted header:
    // the identity selector and frozen-envelope guard use that identity.
    let sender = receiving
        .and_then(|received| {
            own.iter()
                .find(|identity| same_identity(identity, &received))
        })
        .unwrap_or(&own[0]);
    let mut content = Content {
        from: compose::sender(sender.as_ref(), &account.display_name)
            .map_err(|_| Error::Addresses)?,
        ..Content::default()
    };
    content.subject = subject(message.headers.subject.as_deref().unwrap_or_default(), kind)?;
    if kind != Kind::Forward {
        recipients(
            message,
            kind,
            (sent_by_self, sent_by_receiving),
            from,
            &is_self,
            &mut content,
        )?;
        ancestry(message, &mut content);
    }
    content.body = with_signature("", account.signature.as_deref());
    content.quote = quoted(message, kind)?;
    if content.body.len() + content.quote.len() > compose::MAX_BODY_BYTES {
        return Err(Error::TooLarge);
    }
    let mut draft = Draft::new(account.id.clone(), content.from.clone());
    draft.content = content;
    Ok(draft)
}

/// A message's files, for a forwarded copy.
#[derive(Debug, Default)]
pub struct ForwardedFiles {
    /// Separate attachments first, then the images shown in the message's text, which the
    /// plain-text copy cannot show.
    pub files: Vec<AttachmentData>,
    /// Files that are damaged, or did not fit in one message.
    pub left_out: usize,
}

/// Copy the files of a message being forwarded, as far as one message can hold them.
///
/// This is blocking work: every file is decoded.
#[must_use]
pub fn forwarded_files(message: &Projection) -> ForwardedFiles {
    let mut order: Vec<usize> = message
        .listed_attachments()
        .into_iter()
        .map(|(index, _)| index)
        .collect();
    let embedded: Vec<usize> = (0..message.attachments.len())
        .filter(|index| !order.contains(index))
        .collect();
    order.extend(embedded);
    let mut result = ForwardedFiles::default();
    let mut available = compose::MAX_ATTACHMENT_BYTES;
    for index in order {
        let part = &message.attachments[index];
        let bytes = (result.files.len() < compose::MAX_ATTACHMENTS
            && part.decoded_size <= available)
            .then(|| message.attachment_bytes(index).ok())
            .flatten()
            .filter(|bytes| bytes.len() <= available);
        if let Some(bytes) = bytes {
            available -= bytes.len();
            result.files.push(AttachmentData {
                name: part.file_name(),
                bytes,
            });
        } else {
            result.left_out += 1;
        }
    }
    result
}

fn identity_key(address: &Address) -> (String, String) {
    (
        address.user().to_ascii_lowercase(),
        address.domain().to_ascii_lowercase(),
    )
}
/// Whether two addresses, as people type them, are one mailbox.
pub(crate) fn same_address(left: &str, right: &str) -> bool {
    match (address::parse(left), address::parse(right.trim())) {
        (Some(left), Some(right)) => same_identity(&left, &right),
        _ => false,
    }
}
fn same_identity(left: &Address, right: &Address) -> bool {
    left.user().eq_ignore_ascii_case(right.user())
        && left.domain().eq_ignore_ascii_case(right.domain())
}
fn subject(subject: &str, kind: Kind) -> Result<String, Error> {
    let subject = one_line(subject);
    let (prefix, already) = match kind {
        Kind::Forward => (
            "Fwd: ",
            subject
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("fwd:")),
        ),
        _ => (
            "Re: ",
            subject
                .get(..3)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("re:")),
        ),
    };
    let subject = if already {
        subject
    } else {
        format!("{prefix}{subject}")
    };
    if subject.len() > 4096 {
        return Err(Error::TooLarge);
    }
    Ok(subject)
}
fn recipients(
    message: &Projection,
    kind: Kind,
    (sent_by_self, sent_by_receiving): (bool, bool),
    from: Recipients,
    is_self: &impl Fn(&Address) -> bool,
    content: &mut Content,
) -> Result<(), Error> {
    let asked = parse(&message.headers.reply_to);
    let targets = if !asked.is_empty() {
        asked
    } else if sent_by_self {
        parse(&message.headers.to)
    } else {
        from.clone()
    };
    let mut seen = BTreeSet::new();
    let mut to = Vec::new();
    let mut cc = Vec::new();
    add(targets, &mut to, &mut seen, is_self);
    if kind == Kind::ReplyAll {
        for (others, field) in [
            (&message.headers.to, &mut to),
            (&message.headers.cc, &mut cc),
        ] {
            add(parse(others), field, &mut seen, is_self);
            // Nobody can be written to there, which is for the reader to see and to mend.
            field.extend(others.iter().filter_map(|other| {
                let address = other.address.as_deref()?;
                (address::parse(address).is_none()).then(|| one_line(address))
            }));
        }
    }
    if to.is_empty() && cc.is_empty() {
        // Everyone is the reader: mail between their own accounts, or a note to themselves.
        let targets = if sent_by_receiving {
            parse(&message.headers.to)
        } else {
            from
        };
        // Who sent it may be unknown, and is then left to the reader.
        add(targets, &mut to, &mut seen, &|_: &Address| false);
    }
    if seen.len() > 256 {
        return Err(Error::TooLarge);
    }
    content.to = to.join(", ");
    content.cc = cc.join(", ");
    if content.to.len() > 4096 || content.cc.len() > 4096 {
        return Err(Error::TooLarge);
    }
    Ok(())
}

type Recipients = Vec<(Address, String)>;
/// Whom one can write to.
fn parse(mailboxes: &[Mailbox]) -> Recipients {
    mailboxes
        .iter()
        .filter_map(|mailbox| {
            let address = mailbox.address.as_deref()?;
            let name = one_line(mailbox.name.as_deref().unwrap_or_default());
            let display = compose::sender(address, &name).ok()?;
            Some((address::parse(address)?, display))
        })
        .collect()
}
/// Everybody as the message has them, which can be a name alone or no real address.
fn listed(mailboxes: &[Mailbox]) -> String {
    let shown = mailboxes.iter().map(|mailbox| {
        let name = one_line(mailbox.name.as_deref().unwrap_or_default());
        let address = one_line(mailbox.address.as_deref().unwrap_or_default());
        compose::sender(&address, &name).unwrap_or_else(|_| {
            match (name.is_empty(), address.is_empty()) {
                (false, false) => format!("{name} <{address}>"),
                _ => name + &address,
            }
        })
    });
    shown.collect::<Vec<_>>().join(", ")
}
/// What came in a header, without its breaks and tabs.
fn one_line(value: &str) -> String {
    value.replace(char::is_control, " ").trim().to_owned()
}
fn add(
    recipients: Recipients,
    target: &mut Vec<String>,
    seen: &mut BTreeSet<(String, String)>,
    is_self: &impl Fn(&Address) -> bool,
) {
    for (address, display) in recipients {
        // Domains are case-insensitive; other recipients' local parts retain
        // their spelling, including distinct case-sensitive local mailboxes.
        if !is_self(&address)
            && seen.insert((address.user().into(), address.domain().to_ascii_lowercase()))
        {
            target.push(display);
        }
    }
}
fn ancestry(message: &Projection, content: &mut Content) {
    let parent = message
        .headers
        .message_id
        .as_deref()
        .filter(|id| compose::valid_id(id));
    let ancestors =
        if message.headers.references.is_empty() && message.headers.in_reply_to.len() == 1 {
            &message.headers.in_reply_to
        } else {
            &message.headers.references
        };
    for id in ancestors {
        if compose::valid_id(id) && Some(id.as_str()) != parent && !content.references.contains(id)
        {
            content.references.push(id.clone());
        }
    }
    if let Some(parent) = parent {
        content.in_reply_to = Some(parent.into());
        content.references.push(parent.into());
    }
    // Only complete identifiers fit; oldest history is expendable, never slice
    // an identifier or remove the direct parent to make the header fit.
    while content.references.len() > 256
        || content.references.iter().map(String::len).sum::<usize>() > 4096
    {
        content.references.remove(0);
    }
}
/// Add a signature to a message being created: below where the user types, and above any
/// quote, so that a reply's signature stays with the reply.
#[must_use]
pub fn with_signature(body: &str, signature: Option<&str>) -> String {
    signature.map_or_else(
        || body.to_owned(),
        |signature| {
            let block = signature_block(signature);
            match body.trim_start_matches('\n') {
                "" => format!("\n\n{block}"),
                rest => format!("\n\n{block}\n\n{rest}"),
            }
        },
    )
}

/// What was written in a message being created, up to its signature or an unfolded quote.
#[must_use]
pub fn own_text(body: &str) -> &str {
    let signature = if body.starts_with("-- \n") {
        0
    } else {
        body.find("\n-- \n").unwrap_or(body.len())
    };
    let mut end = 0;
    // The last line with words, which can turn out to introduce the quote.
    let mut before = 0;
    for line in body[..signature].split_inclusive('\n') {
        if line.starts_with('>') {
            if body[..end].trim_end().ends_with(':') {
                end = before;
            }
            break;
        }
        if !line.trim().is_empty() {
            before = end;
        }
        end += line.len();
    }
    body[..end].trim_end()
}

/// Swap the signature when a message moves to another account. One the user has edited
/// is their text now and stays, and an account without a signature does not gain one
/// in the middle of what they wrote.
#[must_use]
pub fn replace_signature(body: &str, from: Option<&str>, to: Option<&str>) -> String {
    match (from.map(signature_block), to) {
        (None, _) => body.to_owned(),
        (Some(current), Some(to)) => body.replacen(&current, &signature_block(to), 1),
        (Some(current), None) => body.replacen(&format!("\n\n{current}"), "", 1),
    }
}

fn signature_block(signature: &str) -> String {
    format!("-- \n{signature}")
}

fn quoted(message: &Projection, kind: Kind) -> Result<String, Error> {
    let text = message.readable_text().ok_or(Error::Incomplete)?;
    let mut body = String::new();
    let date = message
        .headers
        .date
        .and_then(|timestamp| chrono::DateTime::from_timestamp(timestamp, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%a, %-d %b %Y at %H:%M")
                .to_string()
        });
    if kind == Kind::Forward {
        push(&mut body, "---------- Forwarded message ----------\n")?;
        for (label, value) in [
            (
                "Subject",
                one_line(message.headers.subject.as_deref().unwrap_or_default()),
            ),
            ("From", listed(&message.headers.from)),
            ("Date", date.unwrap_or_default()),
            ("To", listed(&message.headers.to)),
            ("Cc", listed(&message.headers.cc)),
        ] {
            if !value.is_empty() {
                push(&mut body, &format!("{label}: {value}\n"))?;
            }
        }
        push(&mut body, "\n")?;
        push(&mut body, &text)?;
    } else {
        let sender = listed(&message.headers.from);
        push(
            &mut body,
            &date.map_or_else(
                || format!("{sender} wrote:\n"),
                |date| format!("On {date}, {sender} wrote:\n"),
            ),
        )?;
        for line in text.lines() {
            push(&mut body, "> ")?;
            push(&mut body, line)?;
            push(&mut body, "\n")?;
        }
    }
    Ok(body)
}
fn push(body: &mut String, text: &str) -> Result<(), Error> {
    if text.len() > compose::MAX_BODY_BYTES.saturating_sub(body.len()) {
        return Err(Error::TooLarge);
    }
    body.push_str(text);
    Ok(())
}
