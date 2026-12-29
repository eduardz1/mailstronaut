//! Draws the HTML of a message. It opens no files and fetches nothing.

mod backdrops;
mod fonts;
mod links;
mod night;
mod passages;
#[cfg(test)]
mod privacy;
mod quotes;
mod resources;
mod tables;
mod viewport;
pub use links::{Link, MAX_LINK_BYTES, MAX_LINKS};
pub use passages::{Passage, Piece};
pub use resources::{
    InlineImage, MAX_IMAGE_BYTES, MAX_INLINE_IMAGES, MAX_RESOURCE_BYTES, RemoteImage,
};
pub use viewport::{Document, View};

use core::{error::Error as StdError, fmt};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use blitz_traits::net::{NetHandler, NetProvider, Request};
use unicode_normalization::char::is_combining_mark;

/// Maximum decoded HTML accepted by the reader.
pub const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;
/// Maximum document nodes; large newsletters use a few thousand.
pub const MAX_NODES: usize = 40_000;
/// Maximum element nesting. Layout recurses, so callers need a matching stack.
pub const MAX_DEPTH: usize = 400;
/// Stack for a thread which lays out documents nested up to [`MAX_DEPTH`].
pub const LAYOUT_STACK: usize = 64 * 1024 * 1024;
/// Maximum width or height of a viewport raster.
pub const MAX_SIDE: u32 = 4096;
/// Marks above and below one letter; Tibetan and Hebrew need a few.
const MAX_MARKS: usize = 8;
/// Maximum raster pixels; enough to fill a high-density 4K display.
pub const MAX_PIXELS: u64 = 16_777_216;

/// Redacted boundary errors; mail bodies and URLs never enter diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// HTML or sanitized DOM exceeds the reader budget.
    ContentLimit,
    /// Invalid, excessive or overflowing viewport dimensions.
    Dimensions,
    /// A supplied image exceeds encoded, decoded, count or dimension budgets.
    ResourceLimit,
    /// Invalid/ambiguous CID, unsupported image, invalid encoding or MIME mismatch.
    InvalidResource,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ContentLimit => "email exceeds HTML reader limits",
            Self::Dimensions => "invalid HTML viewport dimensions",
            Self::ResourceLimit => "email exceeds inline image limits",
            Self::InvalidResource => "invalid or unsupported inline image",
        })
    }
}
impl StdError for Error {}

/// An owned RGBA raster; independent of the DOM and the GUI toolkit.
pub struct Frame {
    /// Physical pixel width.
    pub width: u32,
    /// Physical pixel height.
    pub height: u32,
    /// RGBA bytes in row-major order.
    pub pixels: Vec<u8>,
    /// CSS document position of the raster's left edge, after clamping to the content.
    pub origin_x: f64,
    /// CSS document position of the raster's top edge, after clamping to the content.
    pub origin_y: f64,
    /// CSS content width, bounded independently from the viewport raster.
    pub content_width: f64,
    /// CSS content height; the host may use this for its scrollbar.
    pub content_height: f64,
    /// Denied resource attempts, without retaining untrusted URLs.
    pub blocked_resources: usize,
    /// Images on the web that the message shows and that were left out, each address once.
    /// One of a pixel or two is there to report that the mail was opened, and is not listed.
    pub remote_images: Arc<[String]>,
    /// Web links of the message. None is opened unless somebody clicks it.
    pub links: Arc<[Link]>,
    /// Whether earlier mail is quoted below a reply. [`View::quote`] says if it is laid out.
    pub has_quote: bool,
}
impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("blocked_resources", &self.blocked_resources)
            .finish_non_exhaustive()
    }
}

struct DenyResources {
    blocked: AtomicUsize,
    images: Arc<resources::Images>,
}
impl NetProvider for DenyResources {
    fn fetch(&self, _document: usize, request: Request, _handler: Box<dyn NetHandler>) {
        if !self.images.contains_url(request.url.as_str()) {
            self.blocked.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn is_noop(&self) -> bool {
        true
    }
}

fn sanitize(input: &str, images: Arc<resources::Images>) -> Result<String, Error> {
    if input.len() > MAX_HTML_BYTES {
        return Err(Error::ContentLimit);
    }
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .add_tags(&[
            "style", "font", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "col",
            "colgroup",
        ])
        .rm_clean_content_tags(&["style"])
        .add_clean_content_tags(&[
            "script", "iframe", "object", "embed", "textarea", "select", "template", "video",
            "audio", "canvas", "svg", "math", "title",
        ])
        .add_generic_attributes(&[
            "style",
            "class",
            "id",
            "dir",
            "align",
            "valign",
            "width",
            "height",
            "bgcolor",
            "background",
            "border",
            "cellpadding",
            "cellspacing",
        ])
        .add_tag_attributes("font", &["color", "face", "size"])
        .add_tag_attributes("blockquote", &["type"])
        .add_tag_attributes("td", &["colspan", "rowspan"])
        .add_tag_attributes("th", &["colspan", "rowspan"])
        .add_url_schemes(&["cid", "mailstronaut-resource", "mailstronaut-blocked"])
        .attribute_filter(move |element, attribute, value| {
            if element == "img" && attribute == "src" {
                images.resolve(value).map(Into::into)
            } else if element == "img" && attribute == "srcset" {
                None
            } else {
                Some(value.into())
            }
        });
    let mut output = String::new();
    // The sanitizer works on fragments, which have no body element. Senders put the page
    // colour there, so its attributes pass through the same rules on a stand-in element.
    if let Some(attributes) = body_attributes(input) {
        let element = cleaner
            .clean(&format!("<div {attributes}></div>"))
            .to_string();
        if let Some(attributes) = element
            .strip_prefix("<div")
            .and_then(|element| element.strip_suffix("></div>"))
        {
            output = format!("<body{attributes}>");
        }
    }
    output.push_str(&few_marks(cleaner.clean(input).to_string()));
    if output.len() > MAX_HTML_BYTES * 2 {
        return Err(Error::ContentLimit);
    }
    Ok(output)
}

/// Without the marks that are piled up on one letter beyond what any language needs. The time to
/// shape a letter grows with the square of their number.
fn few_marks(mut text: String) -> String {
    let mut run = 0;
    text.retain(|letter| {
        run = if is_combining_mark(letter) {
            run + 1
        } else {
            0
        };
        run <= MAX_MARKS
    });
    text
}

/// The source text of the first body tag's attributes, without its closing bracket.
fn body_attributes(input: &str) -> Option<&str> {
    let start = input.as_bytes().windows(6).position(|window| {
        window[..5].eq_ignore_ascii_case(b"<body")
            && (window[5].is_ascii_whitespace() || window[5] == b'>')
    })?;
    let rest = input.get(start + 5..)?;
    let mut quote = None;
    let end = rest.bytes().position(|byte| match (quote, byte) {
        (None, b'"' | b'\'') => {
            quote = Some(byte);
            false
        }
        (Some(open), _) if open == byte => {
            quote = None;
            false
        }
        (None, b'>') => true,
        _ => false,
    })?;
    rest.get(..end)
}

/// Rasterize passive HTML using Blitz and the existing Vello CPU backend.
///
/// Run on a blocking rendering task; this function owns all document/font objects.
/// External resources, navigation and shell capabilities are not supplied.
///
/// # Errors
/// Rejects oversized HTML and invalid/oversized viewport allocations.
pub fn render(html: &str, width: u32, height: u32, dark: bool) -> Result<Frame, Error> {
    render_with_images(html, &[], width, height, dark)
}

/// Rasterize passive HTML with a fresh immutable table of message-local images.
///
/// Only exact known `cid:` image sources are rewritten to this document's private
/// namespace. Other image sources are removed; all CSS/resource fetching remains
/// denied. PNG/JPEG are decoded with the image library before supplying RGBA to
/// Blitz. A table is never shared between calls or retained after rendering.
///
/// # Errors
/// Rejects invalid/ambiguous resources, resource budgets, HTML and frame limits.
pub fn render_with_images(
    html: &str,
    images: &[InlineImage<'_>],
    width: u32,
    height: u32,
    dark: bool,
) -> Result<Frame, Error> {
    let view = View {
        width,
        height,
        window_height: height,
        scale: 1.0,
        dark,
        paper: if dark { [10, 10, 10] } else { [255; 3] },
        quote: true,
        scroll_x: 0.0,
        scroll_y: 0.0,
    };
    view.validate()?;
    Document::new(html, images)?.paint(view)
}

#[cfg(test)]
mod tests;
