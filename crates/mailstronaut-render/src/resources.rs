//! Immutable, document-local raster images. No URL is interpreted as a path.

use std::{collections::BTreeMap, io::Cursor, sync::Arc};

use blitz_dom::{
    BaseDocument,
    net::{Resource, ResourceLoadResponse},
    util::ImageType,
};
use image::{ImageFormat, ImageReader, Limits};

use crate::{Error, MAX_SIDE};

/// Maximum number of supplied inline images per message.
pub const MAX_INLINE_IMAGES: usize = 256;
/// Maximum encoded bytes in one image.
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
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
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::ResourceLimit);
    }
    let decoded = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| Error::ResourceLimit)?;
    let size = bytes
        .len()
        .checked_add(decoded)
        .filter(|size| *size <= budget)
        .ok_or(Error::ResourceLimit)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(image_limits());
    let pixels = reader
        .decode()
        .map_err(|error| image_error(&error))?
        .into_rgba8();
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

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    // image's allocation limit is best-effort, unlike its strict dimensions.
    // Apply it to header inspection too, not only the later pixel decode.
    limits.max_alloc = Some(MAX_RESOURCE_BYTES as u64);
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
            .all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
        && id != "."
        && id != ".."
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, render_with_images};

    fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let pixels = image::RgbImage::from_pixel(width, height, image::Rgb([255, 0, 0]));
        let mut bytes = Cursor::new(Vec::new());
        pixels
            .write_to(&mut bytes, format)
            .expect("synthetic encoding");
        bytes.into_inner()
    }

    fn inline<'a>(id: &'a str, bytes: &'a [u8]) -> InlineImage<'a> {
        InlineImage {
            content_id: id,
            bytes,
        }
    }

    fn pixel(frame: &Frame, x: usize, y: usize) -> &[u8] {
        let offset = (y * usize::try_from(frame.width).expect("small frame") + x) * 4;
        &frame.pixels[offset..offset + 4]
    }

    const HTML: &str = "<style>body{margin:0;background:#fff}img{display:block;width:32px;height:32px}</style><img src='cid:logo@example.test'>";

    #[test]
    fn png_and_jpeg_paint_from_local_decoded_resources() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
        ] {
            let bytes = encoded(8, 8, format);
            let images = [InlineImage {
                content_id: "logo@example.test",
                bytes: &bytes,
            }];
            let frame =
                render_with_images(HTML, &images, 100, 100, false).expect("local image raster");
            let p = pixel(&frame, 16, 16);
            assert!(
                p[0] > 240 && p[1] < 10 && p[2] < 10 && p[3] == 255,
                "actual inline pixels: {p:?}"
            );
            assert_eq!(
                frame.blocked_resources, 0,
                "supplied image needs no transport"
            );
        }
        let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 128]));
        let mut encoded = Cursor::new(Vec::new());
        pixels
            .write_to(&mut encoded, ImageFormat::Png)
            .expect("alpha fixture");
        let frame = render_with_images(
            HTML,
            &[inline("logo@example.test", encoded.get_ref())],
            100,
            100,
            false,
        )
        .expect("transparent PNG");
        assert_eq!(
            pixel(&frame, 16, 16),
            &[255, 127, 127, 255],
            "straight RGBA composes correctly on white"
        );
    }

    #[test]
    fn missing_ids_encoding_and_foreign_urls_do_not_reuse_an_old_image() {
        let bytes = encoded(8, 8, ImageFormat::Png);
        let images = [inline("logo@example.test", &bytes)];
        let a = render_with_images(HTML, &images, 100, 100, false).expect("A image");
        assert_eq!(pixel(&a, 16, 16), &[255, 0, 0, 255]);
        let retired = Images::new(&images, &[])
            .resolve("cid:logo@example.test")
            .expect("known CID");
        for source in [
            "cid:missing",
            "cid:logo%40example.test",
            "cid:../logo@example.test",
            retired.as_str(),
            "file:///private/logo.png",
            "data:image/svg+xml,<svg/>",
            "https://example.invalid/tracker",
        ] {
            let html = format!(
                "<style>body{{margin:0;background:#fff}}img{{display:block;width:32px;height:32px}}</style><img src='{source}'><div style='position:absolute;left:60px;top:0;width:20px;height:20px;background:#0000ff'></div>"
            );
            let b = render_with_images(&html, &images, 100, 100, false).expect("isolated B");
            assert_eq!(pixel(&b, 70, 10), &[0, 0, 255, 255], "distinct B marker");
            assert_eq!(
                pixel(&b, 16, 16),
                &[255, 255, 255, 255],
                "unknown/foreign source stays absent"
            );
        }
        let b = render_with_images(HTML, &[], 100, 100, false).expect("B has no image table");
        assert_eq!(
            pixel(&b, 16, 16),
            &[255, 255, 255, 255],
            "A's CID cannot survive into B"
        );
        let a_again = render_with_images(HTML, &images, 100, 100, false).expect("fresh A");
        assert_eq!(pixel(&a_again, 16, 16), &[255, 0, 0, 255]);
    }

    fn attempt(bytes: &[u8]) -> Result<usize, Error> {
        decode(bytes, String::new(), MAX_RESOURCE_BYTES).map(|(_, size)| size)
    }

    #[test]
    fn invalid_images_are_left_out_without_private_diagnostics_or_losing_the_others() {
        let bytes = encoded(8, 8, ImageFormat::Png);
        for id in [
            "",
            ".",
            "..",
            "../logo",
            "logo/path",
            "logo\\path",
            "logo%40host",
            "logo?query",
            "logo#fragment",
            "<logo>",
            "with space",
            "世界",
        ] {
            assert!(Images::new(&[inline(id, &bytes)], &[]).0.is_empty(), "{id}");
        }
        for data in [b"<svg/>".as_slice(), b"PRIVATE_BODY", &bytes[..20]] {
            let error = attempt(data).expect_err("invalid image");
            assert_eq!(error, Error::InvalidResource);
            assert!(!format!("{error:?} {error}").contains("PRIVATE_"));
        }
        let mixed = Images::new(
            &[
                inline("broken", b"PRIVATE_BODY"),
                inline("logo", &bytes),
                inline("logo", b"later duplicate"),
            ],
            &[],
        );
        assert!(mixed.resolve("cid:broken").is_none());
        assert!(mixed.resolve("cid:logo").is_some());
        let (a, b) = (
            Images::new(&[inline("logo", &bytes)], &[]),
            Images::new(&[inline("logo", &bytes)], &[]),
        );
        assert_ne!(
            a.resolve("cid:logo"),
            b.resolve("cid:logo"),
            "fresh namespaces"
        );
        assert_eq!(a.resolve("CID:logo"), a.resolve("cid:logo"));
        assert_eq!(a.resolve("cid:Logo"), None, "opaque ID case is preserved");
    }

    #[test]
    fn encoded_decoded_dimension_and_count_budgets_are_enforced() {
        let large = vec![0; MAX_IMAGE_BYTES + 1];
        assert_eq!(attempt(&large), Err(Error::ResourceLimit));
        let wide = encoded(MAX_SIDE + 1, 1, ImageFormat::Png);
        assert_eq!(attempt(&wide), Err(Error::ResourceLimit));
        let tile = encoded(1024, 1024, ImageFormat::Png);
        assert!(tile.len() < 1024 * 1024, "small encoding of large pixels");
        let cost = attempt(&tile).expect("within budget");
        assert!(cost >= 1024 * 1024 * 4, "decoded pixels count");
        let ids: Vec<_> = (0..64).map(|index| format!("tile{index}")).collect();
        let group: Vec<_> = ids.iter().map(|id| inline(id, &tile)).collect();
        let kept = Images::new(&group, &[]).0.len();
        assert_eq!(kept, MAX_RESOURCE_BYTES / cost, "one budget per message");
        let small = encoded(1, 1, ImageFormat::Png);
        let ids: Vec<_> = (0..MAX_INLINE_IMAGES + 5)
            .map(|index| format!("dot{index}"))
            .collect();
        let many: Vec<_> = ids.iter().map(|id| inline(id, &small)).collect();
        assert_eq!(Images::new(&many, &[]).0.len(), MAX_INLINE_IMAGES);
    }

    #[test]
    fn web_images_are_named_and_only_the_supplied_ones_are_shown() {
        let html = "<style>body{margin:0;background:#fff}img{display:block;width:32px;height:32px}</style>\
            <img src='https://news.example.test/a.png?b=1&amp;c=2'>\
            <img src='http://news.example.test/b.png'>\
            <img src='https://news.example.test/a.png?b=1&amp;c=2'>\
            <img src='https://news.example.test/open.gif' width='1' height='1'>\
            <img src='https://news.example.test/hidden.gif' style='DISPLAY:none; display: none'>\
            <img src='file:///etc/image.png'><img src='mailstronaut-blocked:https://forged.example.test/'>";
        let frame = render_with_images(html, &[], 100, 100, false).expect("nothing loaded");
        let named = [
            "https://news.example.test/a.png?b=1&c=2".to_owned(),
            "http://news.example.test/b.png".to_owned(),
        ];
        assert_eq!(*frame.remote_images, named);
        assert_eq!(pixel(&frame, 16, 16), &[255, 255, 255, 255]);

        let bytes = encoded(8, 8, ImageFormat::Png);
        let remote = |url| RemoteImage { url, bytes: &bytes };
        let mut document = crate::Document::with_remote(
            html,
            &[],
            &[remote(&named[0]), remote("file:///etc/image.png")],
        )
        .expect("one image loaded");
        let frame = document
            .paint(crate::View {
                width: 100,
                height: 200,
                window_height: 200,
                scale: 1.0,
                dark: false,
                paper: [255; 3],
                quote: true,
                scroll_x: 0.0,
                scroll_y: 0.0,
            })
            .expect("painted");
        assert_eq!(pixel(&frame, 16, 16), &[255, 0, 0, 255], "supplied");
        assert_eq!(pixel(&frame, 16, 48), &[255; 4], "not supplied");
        assert_eq!(pixel(&frame, 16, 80), &[255, 0, 0, 255], "supplied, again");
        assert_eq!(*frame.remote_images, named[1..], "still left out");
    }
}
