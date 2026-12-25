use super::*;
use crate::{Document, Frame, RemoteImage, View};

fn paint(html: &str, remote: &[RemoteImage<'_>], dark: bool) -> Frame {
    let view = View {
        width: 200,
        height: 100,
        window_height: 100,
        scale: 1.0,
        dark,
        paper: if dark { [10; 3] } else { [255; 3] },
        quote: true,
        scroll_x: 0.0,
        scroll_y: 0.0,
    };
    let mut document = Document::with_remote(html, &[], remote).expect("synthetic mail");
    document.paint(view).expect("painted")
}

/// What is painted in the lower part, where no words are.
fn below(frame: &Frame) -> [u8; 3] {
    let at = ((80 * frame.width + 100) * 4) as usize;
    [frame.pixels[at], frame.pixels[at + 1], frame.pixels[at + 2]]
}

const ADDRESS: &str = "https://news.example.test/sky.png?a=1&amp;b=2";
const PLATE: [u8; 3] = [0x4b, 0x53, 0x62];

fn mail(attributes: &str, words: &str) -> String {
    format!(
        "<style>body{{margin:0}} .sky{{background-image:url({ADDRESS})}}</style>\
         <div {attributes}><div style='height:100px'>{words}</div></div>"
    )
}

#[test]
fn light_words_on_a_picture_that_is_left_out_stay_readable() {
    let white = "<h1 style='color:#fff'>Sale</h1>";
    for attributes in [
        &format!("style='background:url({ADDRESS}) center/cover'"),
        &format!("style=\"BACKGROUND-IMAGE: URL( '{ADDRESS}' )\""),
        &format!("background='{ADDRESS}'"),
        "class='sky'",
        "class='sky' style='color:red;/*'",
    ] {
        for dark in [false, true] {
            let frame = paint(&mail(attributes, white), &[], dark);
            assert_eq!(below(&frame), PLATE, "{attributes} {dark}");
        }
    }
}

#[test]
fn nothing_is_put_behind_words_that_can_be_read() {
    let picture = format!("background-image:url({ADDRESS})");
    let white = "<h1 style='color:#fff'>Sale</h1>";
    for (style, words, expected) in [
        (picture.clone(), "<h1>Dark words</h1>", [255; 3]),
        (picture.clone(), "", [255; 3]),
        (
            format!("{picture};background-color:#003"),
            white,
            [0, 0, 0x33],
        ),
        (
            picture,
            "<h1 style='color:#fff;background:#060'>On green</h1>",
            [255; 3],
        ),
        (String::new(), white, [255; 3]),
    ] {
        let frame = paint(&mail(&format!("style='{style}'"), words), &[], false);
        assert_eq!(below(&frame), expected, "{style} {words}");
    }
}

#[test]
fn pictures_behind_words_are_named_and_shown_when_they_are_loaded() {
    let white = "<h1 style='color:#fff'>Sale</h1>";
    let address = ADDRESS.replace("&amp;", "&");
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a picture");
    let picture = [RemoteImage {
        url: &address,
        bytes: bytes.get_ref(),
    }];
    for attributes in [
        format!("style='background:url({ADDRESS})'"),
        format!("background='{ADDRESS}'"),
    ] {
        let html = mail(&attributes, white);
        let frame = paint(&html, &[], false);
        assert_eq!(
            *frame.remote_images,
            *core::slice::from_ref(&address),
            "{attributes}"
        );
        let frame = paint(&html, &picture, false);
        assert_eq!(below(&frame), [255, 0, 0], "{attributes}");
        assert!(frame.remote_images.is_empty());
    }
    // One that only reports that the mail was opened is not named, and a file never.
    for attributes in [
        format!("style='width:1px;background:url({ADDRESS})'"),
        "style='background:url(file:///etc/image.png)'".into(),
    ] {
        let frame = paint(&mail(&attributes, white), &[], false);
        assert!(frame.remote_images.is_empty(), "{attributes}");
    }
}

#[test]
fn addresses_are_found_as_they_are_written() {
    let found = |style: &str| -> Vec<String> {
        let found = addresses(style).into_iter();
        found.map(|range| style[range].to_owned()).collect()
    };
    assert_eq!(
        found("a:url(x);b:URL( \"y)z\" ) , url('ü')"),
        ["x", "y)z", "ü"]
    );
    for broken in ["url(", "url( \"x", "url('", "url", ""] {
        assert!(found(broken).is_empty(), "{broken}");
    }
}
