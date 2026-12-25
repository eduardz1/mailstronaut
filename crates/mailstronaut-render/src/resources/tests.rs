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
        let frame = render_with_images(HTML, &images, 100, 100, false).expect("local image raster");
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
    let wide = encoded(MAX_IMAGE_SIDE + 1, 1, ImageFormat::Png);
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
fn a_photograph_larger_than_any_page_is_made_smaller_and_a_long_strip_is_not() {
    let photo = encoded(5712, 4284, ImageFormat::Jpeg);
    let (kept, _) = decode(&photo, String::new(), MAX_RESOURCE_BYTES).expect("a phone's photo");
    assert_eq!((kept.width, kept.height), (2364, 1773));
    let (kept, _) = decode(&photo, String::new(), MAX_RESOURCE_BYTES / 2).expect("one of many");
    assert_eq!((kept.width, kept.height), (1182, 886));
    let strip = encoded(400, 9000, ImageFormat::Png);
    let (kept, _) = decode(&strip, String::new(), MAX_RESOURCE_BYTES).expect("a strip");
    assert_eq!((kept.width, kept.height), (400, 9000));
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
