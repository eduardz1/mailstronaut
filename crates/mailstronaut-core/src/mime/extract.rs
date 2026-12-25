//! Reads headers, text and files out of a parsed message, each within its limit.

use mail_parser::{AddressList, Message, MessagePart, PartFlags, PartKind};

use super::{
    Attachment, INLINE_PGP_HEADER, MAX_BODY_BYTES, MAX_HEADER_BYTES, MAX_HEADER_VALUES,
    MAX_INLINE_BYTES, Mailbox, Status,
};

/// Flatten parsed address groups.
pub(super) fn addresses(list: Option<AddressList<'_>>, status: &mut Status) -> Vec<Mailbox> {
    let mut result = Vec::new();
    for mailbox in list.into_iter().flat_map(|items| items.mailboxes()) {
        if result.len() == MAX_HEADER_VALUES {
            status.headers_truncated = true;
            break;
        }
        result.push(Mailbox {
            name: header(mailbox.name(), &mut status.headers_truncated, true)
                .map(|name| visible(&name))
                .filter(|name| !name.is_empty()),
            // Never invent a different routing address by truncating it.
            address: header(mailbox.address(), &mut status.headers_truncated, false),
        });
    }
    result
}

/// Words as one line, without characters that nobody sees. With those that turn the direction of
/// writing around, a name could make another one of the address or the ending beside it.
#[must_use]
pub fn visible(text: &str) -> String {
    let shown = text.replace(
        |letter: char| {
            matches!(letter,
                '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{feff}')
                || letter.is_control() && !letter.is_whitespace()
        },
        "",
    );
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Bound retained headers without altering a routing/identity field's meaning.
pub(super) fn header(value: Option<&str>, truncated: &mut bool, display: bool) -> Option<String> {
    let value = value?;
    if value.len() <= MAX_HEADER_BYTES {
        return Some(value.to_owned());
    }
    *truncated = true;
    if !display {
        return None;
    }
    Some(value[..value.floor_char_boundary(MAX_HEADER_BYTES)].to_owned())
}

pub(super) fn identifiers<'a>(
    values: impl Iterator<Item = &'a str>,
    status: &mut Status,
) -> Vec<String> {
    let mut result = Vec::new();
    for value in values {
        if result.len() == MAX_HEADER_VALUES {
            status.headers_truncated = true;
            break;
        }
        if let Some(value) = header(Some(value), &mut status.headers_truncated, false) {
            result.push(value);
        }
    }
    result
}

/// Accept only a conservative, unambiguous Content-ID lookup key.
fn valid_cid(cid: &str) -> bool {
    !cid.is_empty()
        && cid.len() <= MAX_HEADER_BYTES
        && cid
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>'))
}

/// Keep descriptors addressable by original part index even when their metadata is omitted.
pub(super) fn attachment(part: MessagePart<'_>, truncated: &mut bool) -> Attachment {
    let name = header(part.attachment_name(), truncated, false);
    let content_id = header(part.content_id(), truncated, false).filter(|cid| valid_cid(cid));
    let media_type = part.content_type().and_then(|kind| {
        let top = kind.ctype();
        let subtype = kind.subtype().unwrap_or("");
        if top.len() + subtype.len() + 1 > MAX_HEADER_BYTES {
            *truncated = true;
            return None;
        }
        Some(format!("{top}/{subtype}"))
    });
    Attachment {
        name,
        content_id,
        media_type,
        raw_body: usize::try_from(part.offset_body()).unwrap_or_default()
            ..usize::try_from(part.offset_end()).unwrap_or_default(),
        decoded_size: part.decoded_len(),
        separate: part
            .content_disposition()
            .is_some_and(|kind| kind.ctype().eq_ignore_ascii_case("attachment")),
        picture: part.decoded_len() <= MAX_INLINE_BYTES && picture(&part.decoded()),
    }
}

/// Whether a file begins as PNG, JPEG, GIF and WebP do.
fn picture(bytes: &[u8]) -> bool {
    [&b"\x89PNG"[..], b"\xff\xd8\xff", b"GIF8"]
        .iter()
        .any(|start| bytes.starts_with(start))
        || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}

/// Record parser flags and encrypted containers recursively.
pub(super) fn inspect(part: MessagePart<'_>, status: &mut Status) {
    status.degraded |= part.has_problems();
    status.parts_truncated |= part.flags().contains(PartFlags::LIMIT_REACHED);
    status.encrypted_unsupported |= part.is_content_type("multipart", "encrypted")
        || part.is_content_type("application", "pkcs7-mime")
        || part.is_content_type("application", "x-pkcs7-mime")
        || part.is_content_type("application", "pgp-encrypted");
    // Mail about encryption can have the marker too, but does not begin with it. PartKind
    // includes text/plain implied by a missing Content-Type.
    if matches!(part.kind(), PartKind::Text)
        && part
            .text_prefix_bytes(MAX_HEADER_BYTES)
            .is_some_and(|text| text.trim_start().starts_with(INLINE_PGP_HEADER))
    {
        status.encrypted_unsupported = true;
    }
    for child in part.children() {
        inspect(child, status);
    }
    if let Some(nested) = part.nested() {
        // An encrypted message that somebody forwards as a file does not encrypt their own words.
        let encrypted = status.encrypted_unsupported;
        inspect(nested.root_part(), status);
        status.encrypted_unsupported = encrypted;
    }
}

/// Decode one text alternative.
fn body(part: MessagePart<'_>, status: &mut Status) -> Option<String> {
    // Limit work before decoding. Charset conversion can expand the result.
    if part.raw_body().len() > MAX_BODY_BYTES {
        status.body_truncated = true;
        return part.text_prefix_bytes(MAX_BODY_BYTES).map(Into::into);
    }
    let (text, problems) = part.text_checked()?;
    status.degraded |= !problems.is_empty();
    let end = text.floor_char_boundary(text.len().min(MAX_BODY_BYTES));
    status.body_truncated |= end < text.len();
    Some(text[..end].to_owned())
}

/// Every file of the root message, in source order. The MIME library counts a picture placed
/// between paragraphs, as phones send them, as part of the text and not as an attachment.
pub(super) fn files<'a>(message: &'a Message<'_>) -> Vec<MessagePart<'a>> {
    let media = message
        .html_body()
        .chain(message.text_body())
        .filter(|part| !matches!(part.kind(), PartKind::Text | PartKind::Html));
    let mut files: Vec<_> = message.attachments().chain(media).collect();
    files.sort_by_key(MessagePart::offset_body);
    files.dedup_by_key(|part| part.offset_body());
    files
}

/// The name under which a picture placed in the text is shown, if this is one.
pub(super) fn placed_image(part: MessagePart<'_>) -> Option<String> {
    let image = part
        .content_type()
        .is_some_and(|kind| kind.ctype().eq_ignore_ascii_case("image"));
    (image && !part.is_attachment()).then(|| format!("placed-{}", part.offset_body()))
}

/// Whether a page would show neither words nor a picture.
pub(super) fn blank(html: &str) -> bool {
    !html.to_ascii_lowercase().contains("<img") && mail_parser::html_to_text(html).trim().is_empty()
}

/// The text of every body part of one kind, in order.
pub(super) fn bodies<'a>(
    parts: impl Iterator<Item = MessagePart<'a>>,
    accept: impl Fn(PartKind<'a>) -> bool,
    status: &mut Status,
) -> Option<String> {
    let mut result: Option<String> = None;
    for part in parts.filter(|part| accept(part.kind())) {
        let Some(text) = body(part, status) else {
            continue;
        };
        match &mut result {
            None => result = Some(text),
            Some(all) if all.len() + text.len() < MAX_BODY_BYTES => {
                all.push('\n');
                all.push_str(&text);
            }
            Some(_) => status.body_truncated = true,
        }
    }
    result
}
