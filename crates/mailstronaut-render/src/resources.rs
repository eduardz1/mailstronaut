//! The pictures a message brings along.

use std::{collections::BTreeMap, io::Cursor, sync::Arc};

use blitz_dom::{
    BaseDocument,
    net::{Resource, ResourceLoadResponse},
    util::ImageType,
};
use image::{ImageFormat, ImageReader, Limits};

use crate::Error;

/// Maximum number of supplied inline images per message.
pub const MAX_INLINE_IMAGES: usize = 256;
/// Maximum encoded bytes in one image.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum pixels in one image before it is made smaller, enough for the cameras of phones.
const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
/// What is kept of one image, which is more than a page is wide. Once many are there, less.
const KEPT_PIXELS: u64 = 4 * 1024 * 1024;
const KEPT_OF_MANY: u64 = 1024 * 1024;
/// Maximum side of an image, which may be a very long strip.
const MAX_IMAGE_SIDE: u32 = 30_000;
/// Aggregate encoded bytes and retained RGBA pixels in a message's resource table.
/// Decoder scratch space and renderer/font memory are additional, bounded separately.
pub const MAX_RESOURCE_BYTES: usize = 128 * 1024 * 1024;

/// A transfer-decoded, message-local MIME image, supplied by the host.
///
/// IDs are opaque and case-sensitive. Only conservative ASCII IDs up to 255 bytes
/// are accepted; percent encoding, path separators and URL delimiters are rejected.
/// Never supply an attachment filename or a filesystem path in place of its CID.
pub struct InlineImage<'a> {
    /// The MIME Content-ID without angle brackets or a `cid:` prefix.
    pub content_id: &'a str,
    /// Transfer-decoded encoded image bytes, not a path or remotely fetched data.
    pub bytes: &'a [u8],
}

/// An image that the reader asked to load from the web, fetched by the host.
///
/// The renderer has no network access of its own. It names the images it left out in
/// [`crate::Frame::remote_images`], and shows what it is given for exactly those addresses.
pub struct RemoteImage<'a> {
    /// The address as the message has it.
    pub url: &'a str,
    /// Encoded image bytes, held to the same limits as an inline image.
    pub bytes: &'a [u8],
}

/// Stands in for the address of an image that was left out, until the document is built.
const LEFT_OUT: &str = "mailstronaut-blocked:";
/// The longest address kept, enough for the tracking parameters newsletters add.
const MAX_URL: usize = 4096;

struct Raster {
    url: String,
    width: u32,
    height: u32,
    pixels: Arc<Vec<u8>>,
}

#[derive(Default)]
pub struct Images(BTreeMap<String, Raster>);

impl Images {
    /// Decode every image that fits the budgets. One which does not is left out on its own,
    /// so a broken signature logo never costs a message its photographs.
    pub(crate) fn new(images: &[InlineImage<'_>], remote: &[RemoteImage<'_>]) -> Self {
        let generation = uuid::Uuid::new_v4();
        let mut output = Self::default();
        let mut total = 0;
        // A Content-ID has no colon, so it never takes the place of an address.
        let inline = images
            .iter()
            .filter(|image| valid_id(image.content_id))
            .map(|image| (image.content_id, image.bytes));
        let remote = remote
            .iter()
            .filter(|image| is_remote(image.url))
            .map(|image| (image.url, image.bytes));
        for (index, (name, bytes)) in inline.chain(remote).take(MAX_INLINE_IMAGES).enumerate() {
            let url = format!("mailstronaut-resource://message/{generation}/{index}");
            if !output.0.contains_key(name)
                && let Ok((raster, size)) = decode(bytes, url, MAX_RESOURCE_BYTES - total)
            {
                total += size;
                output.0.insert(name.to_owned(), raster);
            }
        }
        output
    }

    /// Where to find an image of the message, or a note that it was left out.
    pub(crate) fn resolve(&self, source: &str) -> Option<String> {
        if is_remote(source) {
            return Some(self.0.get(source.trim()).map_or_else(
                || format!("{LEFT_OUT}{}", source.trim()),
                |image| image.url.clone(),
            ));
        }
        let (scheme, id) = source.split_once(':')?;
        if !scheme.eq_ignore_ascii_case("cid") || !valid_id(id) {
            return None;
        }
        self.0.get(id).map(|image| image.url.clone())
    }

    pub(crate) fn contains_url(&self, url: &str) -> bool {
        self.0.values().any(|image| image.url == url)
    }

    pub(crate) fn install(&self, document: &mut BaseDocument) {
        for image in self.0.values() {
            // Fill Blitz's decoded-raster cache before parsing, so every image is found
            // there. Encoded bytes never reach its unrestricted decoder or a network handler.
            document.load_resource(ResourceLoadResponse {
                request_id: 0,
                node_id: None,
                request_url: image.url.clone(),
                resolved_url: Some(image.url.clone()),
                result: Ok(Resource::Image(
                    ImageType::Image,
                    image.width,
                    image.height,
                    image.pixels.clone(),
                )),
            });
        }
    }
}

/// The address of an image that was left out.
pub fn left_out(source: &str) -> Option<&str> {
    source.strip_prefix(LEFT_OUT)
}

fn is_remote(source: &str) -> bool {
    let source = source.trim();
    source.len() <= MAX_URL
        && source.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
        })
}

/// Decode one image, returning its cost against the message's remaining budget.
fn decode(bytes: &[u8], url: String, budget: usize) -> Result<(Raster, usize), Error> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(Error::ResourceLimit);
    }
    // Declared types are often wrong ("image/jpg"); only the signature decides.
    let format = image::guess_format(bytes).map_err(|_| Error::InvalidResource)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return Err(Error::InvalidResource);
    }
    // Inspect dimensions before decoding or allocating the output pixels.
    let mut header = ImageReader::with_format(Cursor::new(bytes), format);
    header.limits(image_limits());
    let (width, height) = header
        .into_dimensions()
        .map_err(|error| image_error(&error))?;
    let full = u64::from(width) * u64::from(height);
    if full == 0 || full > MAX_IMAGE_PIXELS {
        return Err(Error::ResourceLimit);
    }
    let kept = if budget > MAX_RESOURCE_BYTES / 2 {
        KEPT_PIXELS
    } else {
        KEPT_OF_MANY
    };
    let (width, height) = fitting(width, height, kept);
    let decoded = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| Error::ResourceLimit)?;
    let size = bytes
        .len()
        .checked_add(decoded)
        .filter(|size| *size <= budget)
        .ok_or(Error::ResourceLimit)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(image_limits());
    let image = reader.decode().map_err(|error| image_error(&error))?;
    let image = if (image.width(), image.height()) == (width, height) {
        image
    } else {
        image.thumbnail_exact(width, height)
    };
    let pixels = image.into_rgba8();
    if pixels.dimensions() != (width, height) || pixels.len() != decoded {
        return Err(Error::InvalidResource);
    }
    Ok((
        Raster {
            url,
            width,
            height,
            pixels: Arc::new(pixels.into_raw()),
        },
        size,
    ))
}

/// The size at which a picture has at most this many pixels, in the same shape.
fn fitting(width: u32, height: u32, most: u64) -> (u32, u32) {
    let pixels = u64::from(width) * u64::from(height);
    let side = |side: u32| {
        // The square root of the share that is kept, in whole numbers.
        let squared = u64::from(side) * u64::from(side) * most / pixels;
        u32::try_from(squared.isqrt()).unwrap_or(side).max(1)
    };
    if pixels <= most {
        (width, height)
    } else {
        (side(width), side(height))
    }
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    // image's allocation limit is best-effort, unlike its strict dimensions.
    // Apply it to header inspection too, not only the later pixel decode.
    limits.max_alloc = Some(MAX_IMAGE_PIXELS * 4);
    limits
}

const fn image_error(error: &image::ImageError) -> Error {
    if matches!(error, image::ImageError::Limits(_)) {
        Error::ResourceLimit
    } else {
        Error::InvalidResource
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"%/\\:<>\"'?#".contains(&b))
        && id != "."
        && id != ".."
}

#[cfg(test)]
mod tests;
