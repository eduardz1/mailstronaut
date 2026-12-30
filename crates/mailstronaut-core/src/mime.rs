//! What is in a message, within limits. Its HTML is not safe to show before it is sanitized.

mod extract;
mod prose;
pub mod unsubscribe;

pub use prose::prose;

use core::ops::Range;

use mail_parser::{MessageParser, MessagePart, PartKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

pub use extract::visible;
use extract::{
    addresses, attachment, blank, bodies, files, header, identifiers, inspect, placed_image,
};

/// Content identity for a complete MIME source or an explicitly extracted attachment.
#[must_use]
pub fn content_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Maximum accepted original message size.
pub const MAX_INPUT_BYTES: usize = 32 * 1024 * 1024;
/// Maximum parsed parts, including nested messages.
pub const MAX_PARTS: usize = 256;
/// Maximum retained attachment descriptors.
pub const MAX_ATTACHMENTS: usize = 64;
/// Maximum decoded bytes retained for each body alternative.
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Maximum decoded bytes in one image shown inside an HTML body.
pub const MAX_INLINE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum retained bytes in an individual decoded header field.
pub const MAX_HEADER_BYTES: usize = 4096;
/// Maximum retained addresses or ancestry identifiers in one header list.
pub const MAX_HEADER_VALUES: usize = 256;

const MAX_NAME_BYTES: usize = 200;

/// Maximum length of an extracted preview.
pub const PREVIEW_BYTES: usize = 320;

/// Unsupported inline encryption marker, never a request to decrypt content.
const INLINE_PGP_HEADER: &str = "-----BEGIN PGP MESSAGE-----";

/// A decoded mailbox; group names are not retained.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Mailbox {
    /// Address, if parsed.
    pub address: Option<String>,
    /// Display name.
    pub name: Option<String>,
}

/// Decoded root-message headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Headers {
    /// Blind-copy recipients if present in the source.
    pub bcc: Vec<Mailbox>,
    /// Copy recipients.
    pub cc: Vec<Mailbox>,
    /// Parsed UTC timestamp in seconds.
    pub date: Option<i64>,
    /// Sender mailboxes.
    pub from: Vec<Mailbox>,
    /// Explicit reply routing, empty in messages cached before it was kept.
    #[serde(default)]
    pub reply_to: Vec<Mailbox>,
    /// Reply identifiers in order.
    pub in_reply_to: Vec<String>,
    /// Message identifier without angle brackets.
    pub message_id: Option<String>,
    /// Reference identifiers in order.
    pub references: Vec<String>,
    /// Decoded subject.
    pub subject: Option<String>,
    /// Primary recipients.
    pub to: Vec<Mailbox>,
}

/// A descriptor into the raw message, without its decoded content.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Attachment {
    /// Content identifier, scoped to this message.
    pub content_id: Option<String>,
    /// Transfer-decoded size.
    pub decoded_size: usize,
    /// The sender asked for a file, also where the text shows it as a picture.
    pub separate: bool,
    /// A picture of a kind that a page can show.
    pub picture: bool,
    /// Content type, if present.
    pub media_type: Option<String>,
    /// Filename, if present.
    pub name: Option<String>,
    /// Raw encoded body range in `Projection::original`.
    pub raw_body: Range<usize>,
}

impl Attachment {
    /// A safe name for a copy of this file: the sender's, else one that says what it is.
    #[must_use]
    pub fn file_name(&self) -> String {
        safe_file_name(self.name.as_deref(), self.media_type.as_deref())
    }
}

pub(crate) fn safe_file_name(name: Option<&str>, media_type: Option<&str>) -> String {
    let given = visible(name.unwrap_or_default()).replace(['/', '\\'], "_");
    let given = given.replacen('.', "_", usize::from(given.starts_with('.')));
    // Too long for a file system. The end tells what kind of file it is.
    let kind = given.rfind('.').map_or("", |dot| &given[dot..]);
    let kind = if kind.len() > 16 { "" } else { kind };
    let stem = &given[..given.len() - kind.len()];
    let stem = &stem[..stem.floor_char_boundary(MAX_NAME_BYTES - kind.len())];
    let given = format!("{stem}{kind}");
    if mailstronaut_mail::compose::valid_attachment_name(&given) {
        return given;
    }
    match media_type.unwrap_or_default().to_ascii_lowercase().as_str() {
        "message/rfc822" => "message.eml",
        "text/calendar" => "invitation.ics",
        "application/pdf" => "document.pdf",
        "image/jpeg" => "image.jpg",
        "image/png" => "image.png",
        "image/gif" => "image.gif",
        _ => "attachment",
    }
    .into()
}

/// Transfer-decoded bytes of a part the HTML shows inline; pixel validation belongs to the renderer.
/// No filename or sender-provided path is used to read this resource.
#[derive(Clone)]
pub struct InlineRaster {
    /// Exact, message-local MIME Content-ID.
    pub content_id: String,
    /// Compressed raster bytes after MIME transfer decoding.
    pub bytes: Vec<u8>,
}

/// Degradation and resource-limit indicators.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent parse conditions may occur together."
)]
pub struct Status {
    /// Header fields exceeded their retained size/count budget.
    #[serde(default)]
    pub headers_truncated: bool,
    /// Attachment descriptors exceeded their limit.
    pub attachments_truncated: bool,
    /// Oversized filename, media type or Content-ID omitted from a retained descriptor.
    #[serde(default)]
    pub attachment_metadata_truncated: bool,
    /// A body alternative exceeded its limit.
    pub body_truncated: bool,
    /// Malformed structure or decoded body.
    pub degraded: bool,
    /// An encrypted MIME part was detected; body extraction is disabled.
    pub encrypted_unsupported: bool,
    /// Parser part or depth limit was reached.
    pub parts_truncated: bool,
}

/// What was read from one message. Neither HTML nor attachment contents are trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Projection {
    /// Root-message attachments, in source order.
    pub attachments: Vec<Attachment>,
    /// Root headers.
    pub headers: Headers,
    /// HTML of the body, if the sender wrote any; unsanitized.
    pub html: Option<String>,
    /// Original bytes, bounded by `MAX_INPUT_BYTES`.
    pub original: Vec<u8>,
    /// Extracted preview, absent for encrypted mail.
    pub preview: Option<String>,
    /// SHA-256 of the original, also used as body revision.
    pub revision: [u8; 32],
    /// Parsing and truncation state.
    pub status: Status,
    /// Plain text of the body, if the sender wrote any.
    pub text: Option<String>,
    /// How to stop getting mail like this, if the message says so.
    pub unsubscribe: Option<unsubscribe::Unsubscribe>,
}

impl Projection {
    /// Whether the HTML body asks for this part.
    fn embeds(&self, cid: &str) -> bool {
        let html = self.html.as_deref().unwrap_or_default();
        !cid.is_empty()
            && html.match_indices(cid).any(|(at, _)| {
                let scheme = html.as_bytes()[..at].last_chunk::<4>();
                scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"cid:"))
            })
    }

    /// Decode the root-message parts which the HTML body refers to, using the MIME library.
    ///
    /// This is blocking work for the message/render worker. It reparses the
    /// original with the same parser limits and checks its revision.
    /// Image formats, dimensions and decoded pixel budgets are checked by the renderer.
    ///
    /// # Errors
    /// Rejects changed or truncated originals.
    pub fn inline_rasters(&self) -> Result<Vec<InlineRaster>, Error> {
        if self.status.encrypted_unsupported {
            return Ok(Vec::new());
        }
        if self.original.len() > MAX_INPUT_BYTES
            || self.status.parts_truncated
            || self.status.attachments_truncated
            || content_digest(&self.original) != self.revision
        {
            return Err(Error::InlineResources);
        }
        let message = MessageParser::new()
            .max_parts(MAX_PARTS)
            .max_depth(32)
            .max_encoded_nesting(0)
            .parse(&self.original)
            .ok_or(Error::Unparseable)?;
        let mut images = Vec::new();
        let mut total = 0_usize;
        for part in files(&message) {
            let cid = if let Some(cid) = part.content_id().filter(|cid| self.embeds(cid)) {
                cid.to_owned()
            } else if let Some(cid) = placed_image(part) {
                cid
            } else {
                continue;
            };
            // Images are recognised by content, since declared types are often wrong. One
            // unusable image is left out alone instead of costing the message the others.
            let affordable = part.decoded_len() <= MAX_INLINE_BYTES.min(MAX_INPUT_BYTES - total);
            if cid.len() > MAX_HEADER_BYTES || !affordable {
                continue;
            }
            let (bytes, problems) = part.decoded_checked();
            if !problems.is_empty() || bytes.is_empty() {
                continue;
            }
            total += bytes.len();
            images.push(InlineRaster {
                content_id: cid,
                bytes: bytes.into_owned(),
            });
        }
        Ok(images)
    }

    /// Attachments a person can save separately: everything except the images already
    /// visible in the HTML body, unless their sender meant them as files too.
    #[must_use]
    pub fn listed_attachments(&self) -> Vec<(usize, &Attachment)> {
        self.attachments
            .iter()
            .enumerate()
            .filter(|(_, part)| {
                !(part.picture
                    && !part.separate
                    && part
                        .content_id
                        .as_deref()
                        .is_some_and(|cid| self.embeds(cid)))
            })
            .collect()
    }

    /// Decode one attachment by its index in [`Self::attachments`].
    ///
    /// # Errors
    /// As [`Self::attachment_file`].
    pub fn attachment_bytes(&self, index: usize) -> Result<Vec<u8>, Error> {
        self.attachment_file(index).map(|(bytes, _)| bytes)
    }

    /// Decode one attachment, and tell whether it is whole. One wrong letter need not cost
    /// somebody the rest of a file. This is blocking work; the bytes are untrusted and are never
    /// opened here.
    ///
    /// # Errors
    /// Rejects a changed original, an unknown index, a part that no longer matches its
    /// descriptor and one of which nothing can be decoded.
    pub fn attachment_file(&self, index: usize) -> Result<(Vec<u8>, bool), Error> {
        let (bytes, problems) = self.attachment(index, |part| {
            let (bytes, problems) = part.decoded_checked();
            (bytes.into_owned(), !problems.is_empty())
        })?;
        if bytes.is_empty() && problems {
            return Err(Error::InlineResources);
        }
        Ok((bytes, !problems))
    }

    /// The words of an attachment that is text, in whatever character set it came.
    #[must_use]
    pub fn attachment_text(&self, index: usize) -> Option<String> {
        self.attachment(index, |part| {
            part.text().map_or_else(
                || String::from_utf8_lossy(&part.decoded()).into_owned(),
                std::borrow::Cow::into_owned,
            )
        })
        .ok()
    }

    fn attachment<T>(
        &self,
        index: usize,
        read: impl FnOnce(&MessagePart<'_>) -> T,
    ) -> Result<T, Error> {
        let descriptor = self.attachments.get(index).ok_or(Error::InlineResources)?;
        if self.original.len() > MAX_INPUT_BYTES || content_digest(&self.original) != self.revision
        {
            return Err(Error::InlineResources);
        }
        let message = MessageParser::new()
            .max_parts(MAX_PARTS)
            .max_depth(32)
            .max_encoded_nesting(0)
            .parse(&self.original)
            .ok_or(Error::Unparseable)?;
        let part = *files(&message).get(index).ok_or(Error::InlineResources)?;
        if usize::try_from(part.offset_body()).ok() != Some(descriptor.raw_body.start)
            || usize::try_from(part.offset_end()).ok() != Some(descriptor.raw_body.end)
        {
            return Err(Error::InlineResources);
        }
        Ok(read(&part))
    }

    /// The whole body as one HTML page, whichever alternatives the sender wrote. Parts of
    /// a message written in pieces, as some programs do around images, keep their order.
    ///
    /// This is blocking work for the message/render worker. The result is as untrusted as
    /// the message. `None` means there is nothing to show. A very long body ends early.
    #[must_use]
    pub fn page(&self) -> Option<String> {
        if self.status.encrypted_unsupported || self.original.len() > MAX_INPUT_BYTES {
            return None;
        }
        let message = MessageParser::new()
            .max_parts(MAX_PARTS)
            .max_depth(32)
            .max_encoded_nesting(0)
            .parse(&self.original)?;
        let assemble = |parts: &mut dyn Iterator<Item = MessagePart<'_>>| {
            let mut page = String::new();
            for part in parts {
                let content = self.shown(part)?;
                if page.len() + content.len() > MAX_BODY_BYTES {
                    let room = MAX_BODY_BYTES - page.len();
                    page.push_str(&content[..content.floor_char_boundary(room)]);
                    break;
                }
                page.push_str(&content);
            }
            Some(page).filter(|page| !blank(page))
        };
        // Some programs send an empty HTML alternative beside the real text.
        assemble(&mut message.html_body()).or_else(|| assemble(&mut message.text_body()))
    }

    /// One displayed part as HTML. Other media are only listed as attachments.
    fn shown(&self, part: MessagePart<'_>) -> Option<String> {
        match part.kind() {
            PartKind::Html => Some(part.text_prefix_bytes(MAX_BODY_BYTES)?.into_owned()),
            PartKind::Text => {
                let is = |name: &str, value: &str| {
                    part.content_type()
                        .and_then(|kind| kind.attribute(name))
                        .is_some_and(|found| found.eq_ignore_ascii_case(value))
                };
                let flow = mailstronaut_mail::page::Flow {
                    flowed: is("format", "flowed"),
                    delete_space: is("delsp", "yes"),
                };
                let text = part.text_prefix_bytes(MAX_BODY_BYTES)?;
                Some(mailstronaut_mail::page::html(&text, flow))
            }
            _ => {
                let elsewhere = part.content_id().is_some_and(|cid| self.embeds(cid));
                let image = placed_image(part).filter(|_| !elsewhere);
                Some(image.map_or_else(String::new, |name| {
                    format!(
                        "<p><img src=\"cid:{name}\" alt=\"Image\" style=\"max-width:100%;height:auto\"></p>"
                    )
                }))
            }
        }
    }

    /// Text-reader content. HTML is converted to inert Unicode text by
    /// the existing MIME library; no browser or remote resource is invoked.
    #[must_use]
    pub fn readable_text(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.text
            .as_deref()
            .map(std::borrow::Cow::Borrowed)
            .or_else(|| {
                self.html
                    .as_deref()
                    .map(|html| std::borrow::Cow::Owned(mail_parser::html_to_text(html)))
            })
    }
}

/// Input cannot be projected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Inline rasters are ambiguous, changed, malformed or beyond their budgets.
    InlineResources,
    /// Original exceeds the hard input limit.
    InputTooLarge,
    /// No message could be parsed.
    Unparseable,
}

/// Whether the headers at the start of an original say that a list or a program sent it.
#[must_use]
pub fn automated(raw: &[u8]) -> bool {
    let Some(message) = MessageParser::new().parse_headers(raw) else {
        return false;
    };
    let headers = message.headers();
    let value = |name| {
        headers.get(name).map(|header| {
            String::from_utf8_lossy(header.raw_value())
                .trim()
                .to_ascii_lowercase()
        })
    };
    ["List-Unsubscribe", "List-Id", "Feedback-ID"]
        .into_iter()
        .any(|name| headers.contains(name))
        || value("Precedence")
            .is_some_and(|value| ["bulk", "list", "junk"].contains(&value.as_str()))
        || value("Auto-Submitted").is_some_and(|value| value != "no")
}

/// The first words the sender wrote.
pub(crate) fn preview(text: &str) -> String {
    prose(&mailstronaut_mail::page::written(text), PREVIEW_BYTES)
}

/// Parse an RFC 5322 message without fetching resources or executing HTML.
///
/// # Errors
/// Returns an error if the input exceeds the hard limit or cannot be parsed.
pub fn project(raw: &[u8]) -> Result<Projection, Error> {
    if raw.len() > MAX_INPUT_BYTES {
        return Err(Error::InputTooLarge);
    }
    let message = MessageParser::new()
        .max_parts(MAX_PARTS)
        .max_depth(32)
        .max_encoded_nesting(0)
        .parse(raw)
        .ok_or(Error::Unparseable)?;
    let revision = content_digest(raw);
    let mut status = Status::default();
    let headers = Headers {
        message_id: header(message.message_id(), &mut status.headers_truncated, false),
        references: message
            .references()
            .map_or_else(Vec::new, |values| identifiers(values.iter(), &mut status)),
        in_reply_to: message
            .in_reply_to()
            .map_or_else(Vec::new, |values| identifiers(values.iter(), &mut status)),
        from: addresses(message.from(), &mut status),
        reply_to: addresses(message.reply_to(), &mut status),
        to: addresses(message.to(), &mut status),
        cc: addresses(message.cc(), &mut status),
        bcc: addresses(message.bcc(), &mut status),
        subject: header(message.subject(), &mut status.headers_truncated, true),
        date: message.date().map(|date| date.to_timestamp()),
    };
    inspect(message.root_part(), &mut status);
    let mut attachments = Vec::new();
    for part in files(&message) {
        if attachments.len() == MAX_ATTACHMENTS {
            status.attachments_truncated = true;
            break;
        }
        attachments.push(attachment(part, &mut status.attachment_metadata_truncated));
    }
    let (text, html, preview) = if status.encrypted_unsupported {
        (None, None, None)
    } else {
        let text = bodies(
            message.text_body(),
            |kind| matches!(kind, PartKind::Text),
            &mut status,
        );
        let html = bodies(
            message.html_body(),
            |kind| matches!(kind, PartKind::Html),
            &mut status,
        );
        let source = text
            .clone()
            .or_else(|| html.as_deref().map(mail_parser::html_to_text));
        let preview = source.as_deref().map(preview);
        (text, html, preview)
    };
    Ok(Projection {
        original: raw.to_vec(),
        revision,
        headers,
        text,
        html,
        preview,
        attachments,
        status,
        unsubscribe: unsubscribe::Unsubscribe::of(&message),
    })
}
