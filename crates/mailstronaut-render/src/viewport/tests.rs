use super::*;

fn view() -> View {
    View {
        width: 100,
        height: 80,
        window_height: 80,
        scale: 1.0,
        dark: false,
        paper: [255; 3],
        quote: true,
        scroll_x: 0.0,
        scroll_y: 0.0,
    }
}

fn center(frame: &Frame) -> &[u8] {
    let index = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
    &frame.pixels[index..index + 4]
}

#[test]
fn pointer_selection_uses_painted_layout_and_original_unicode_in_either_direction() {
    let html = "<style>body,p { margin: 0; } p { font: 14px monospace; line-height: 24px; }</style><div style='height:200px'></div><p>Café</p><p>世界</p>";
    let mut doc = Document::new(html, &[]).expect("bounded synthetic mail");
    let view = View {
        width: 200,
        height: 96,
        window_height: 96,
        scale: 2.0,
        scroll_y: 200.0,
        ..view()
    };
    let start = (0.1, 210.);
    let end = (99., 234.);
    let plain = doc.paint(view).expect("current layout");
    for (a, b) in [(start, end), (end, start)] {
        assert_eq!(doc.select_text(view, a, b).as_deref(), Some("Café 世界"));
        assert_ne!(doc.paint(view).expect("highlight").pixels, plain.pixels);
    }
    // The same document range survives scrolling to another raster.
    let top = View {
        scroll_y: 0.,
        ..view
    };
    assert_eq!(
        doc.select_text(top, start, end).as_deref(),
        Some("Café 世界")
    );
    doc.clear_selection();
    assert_eq!(
        doc.paint(view).expect("cleared highlight").pixels,
        plain.pixels
    );
    assert!(doc.select_text(view, start, (f64::NAN, 212.)).is_none());
}

#[test]
fn paints_a_bounded_viewport_of_a_long_retained_document_at_native_scale() {
    let html = include_str!("../fixtures/viewport.html");
    let mut document = Document::new(html, &[]).expect("retained document");
    let first = document.paint(view()).expect("top viewport");
    assert_eq!(center(&first), &[255, 0, 0, 255]);
    assert!(first.content_height >= 600.0);
    assert_eq!(
        first.pixels.len(),
        100 * 80 * 4,
        "never allocate full document height"
    );
    let second = document
        .paint(View {
            scroll_y: 300.0,
            ..view()
        })
        .expect("scroll");
    assert_eq!(center(&second), &[0, 0, 255, 255]);
    let scaled = document
        .paint(View {
            width: 200,
            height: 160,
            window_height: 160,
            scale: 2.0,
            scroll_y: 300.0,
            ..view()
        })
        .expect("HiDPI");
    assert_eq!(
        center(&scaled),
        &[0, 0, 255, 255],
        "CSS width stays 100 at scale two"
    );
    let wide = document
        .paint(View {
            width: 400,
            height: 160,
            window_height: 160,
            scale: 2.0,
            scroll_y: 300.0,
            ..view()
        })
        .expect("resize");
    assert_eq!(
        center(&wide),
        &[0, 255, 0, 255],
        "CSS media queries use logical width"
    );
    let dark = document
        .paint(View {
            dark: true,
            paper: [10; 3],
            scroll_y: f64::MAX,
            ..view()
        })
        .expect("clamped end");
    let adapted = center(&dark);
    assert!(
        adapted[0] > adapted[2] && adapted[0] < 80,
        "the dark rule's yellow is adapted: {adapted:?}"
    );
    assert_eq!(dark.pixels.len(), first.pixels.len());
}

#[test]
fn invalid_geometry_never_poison_or_expand_a_retained_document() {
    let mut document = Document::new("<div>Safe text</div>", &[]).expect("document");
    for invalid in [
        View {
            scale: f32::NAN,
            ..view()
        },
        View {
            scale: 0.0,
            ..view()
        },
        View {
            scroll_y: f64::INFINITY,
            ..view()
        },
        View {
            scroll_x: -1.0,
            ..view()
        },
        View {
            width: MAX_SIDE + 1,
            ..view()
        },
    ] {
        assert!(matches!(document.paint(invalid), Err(Error::Dimensions)));
    }
    assert!(document.paint(view()).is_ok());
    let mut oversized =
        Document::new("<div style='height:2000000px'>Long</div>", &[]).expect("bounded DOM");
    assert!(matches!(oversized.paint(view()), Err(Error::ContentLimit)));
}

#[test]
fn links_are_web_or_mail_canonical_bounded_and_redacted() {
    let mut html = String::from("<base href='https://unexpected.test/'>");
    for raw in [
        "https://EXAMPLE.test/report?PRIVATE-TOKEN",
        "https://example.test/report?PRIVATE-TOKEN",
        "https://école.test/inscription",
        "https://user:PRIVATE-TOKEN@example.test/",
        "https://user@example.test/",
        "//unexpected.test/relative",
        "/relative",
        "#fragment",
        "mailto:reader@example.test",
        "file:///private",
        "data:text/html,private",
        "javascript:alert(1)",
        "https://example.test/a&#10;b",
        "https://example.test/a b",
        "https://example.test/a\\b",
        "https://example.test/\u{202e}hidden",
    ] {
        use std::fmt::Write as _;
        write!(html, "<a href='{raw}'>Link</a>").expect("synthetic markup");
    }
    let mut document = Document::new(&html, &[]).expect("links document");
    let frame = document.paint(view()).expect("passive pixels");
    assert_eq!(frame.links.len(), 4);
    assert_eq!(
        frame.links[0].as_str(),
        "https://example.test/report?PRIVATE-TOKEN"
    );
    assert_eq!(
        frame.links[1].as_str(),
        "https://xn--cole-9oa.test/inscription"
    );
    assert_eq!(frame.links[2].as_str(), "mailto:reader@example.test");
    assert!(frame.links[2].is_mail() && !frame.links[1].is_mail());
    assert_eq!(frame.links[3].as_str(), "https://example.test/a%20b");
    assert!(!format!("{:?}", frame.links).contains("PRIVATE-TOKEN"));
    let mut many = format!(
        "<a href='https://example.test/{}'>Long</a>",
        "x".repeat(super::super::MAX_LINK_BYTES)
    );
    for index in 0..MAX_LINKS + 10 {
        use std::fmt::Write as _;
        write!(many, "<a href='https://example.test/{index}'>Link</a>").expect("bounded markup");
    }
    let mut document = Document::new(&many, &[]).expect("bounded input");
    let links = document.paint(view()).expect("bounded metadata").links;
    assert_eq!(links.len(), MAX_LINKS);
    assert_eq!(links[0].as_str(), "https://example.test/0");
    assert_eq!(links[MAX_LINKS - 1].as_str(), "https://example.test/127");
}

#[test]
fn link_hits_follow_the_actual_arranged_scroll_scale_and_source() {
    let html = "<style>body{margin:0;}a{display:block;width:100px;height:40px}</style><a href='https://example.test/top'><span>Top</span></a><div style='height:200px'></div><a href='https://example.test/end'><b>End</b></a>";
    let mut document = Document::new(html, &[]).expect("document");
    let frame = document.paint(view()).expect("top frame");
    assert_eq!(
        document.link_at(view(), 10.0, 10.0),
        Some(frame.links[0].clone())
    );
    assert!(document.link_at(view(), 10.0, 70.0).is_none());
    for (x, y) in [(f64::NAN, 10.0), (10.0, f64::INFINITY), (-1.0, 10.0)] {
        assert!(document.link_at(view(), x, y).is_none());
    }
    let end = View {
        scroll_y: f64::MAX,
        ..view()
    };
    document.paint(end).expect("clamped end");
    assert_eq!(
        document.link_at(end, 10.0, 250.0),
        Some(frame.links[1].clone())
    );
    assert_eq!(
        document.link_at(end, 10.0, 10.0),
        Some(frame.links[0].clone()),
        "positions belong to the document, not to the raster"
    );
    let scaled = View {
        width: 200,
        height: 160,
        window_height: 160,
        scale: 2.0,
        ..end
    };
    document.paint(scaled).expect("2x native scale");
    assert_eq!(
        document.link_at(scaled, 10.0, 250.0),
        Some(frame.links[1].clone())
    );
    let mut other = Document::new("<p>Another message, no links</p>", &[]).expect("new source");
    assert!(other.paint(scaled).expect("new frame").links.is_empty());
    assert!(other.link_at(scaled, 10.0, 250.0).is_none());
}

#[test]
fn the_picker_budget_does_not_disable_a_visible_link_later_in_the_document() {
    use std::fmt::Write as _;
    let mut html = "<style>body{margin:0;}</style>".to_owned();
    for index in 0..MAX_LINKS {
        write!(
            html,
            "<a style='display:none' href='https://example.test/{index}'>Hidden</a>"
        )
        .expect("synthetic markup");
    }
    html.push_str("<a style='display:block;width:100px;height:40px' href='https://example.test/unsubscribe'>Unsubscribe</a>");
    let mut document = Document::new(&html, &[]).expect("bounded document");
    let frame = document.paint(view()).expect("visible link");
    assert_eq!(frame.links.len(), MAX_LINKS);
    assert!(
        frame
            .links
            .iter()
            .all(|link| !link.as_str().contains("unsubscribe"))
    );
    assert_eq!(
        document
            .link_at(view(), 10.0, 10.0)
            .expect("current DOM link")
            .as_str(),
        "https://example.test/unsubscribe"
    );
}

#[test]
fn a_link_drawn_as_a_button_keeps_its_padding() {
    let html = "<style>body{margin:0;}</style><a href='https://example.test/' style='background:#ff0000;color:#ff0000;padding:20px 30px'>Go</a>";
    let frame = crate::render(html, 100, 60, false).expect("button");
    assert_eq!(frame.pixels[(4 * 100 + 4) * 4..][..4], [255, 0, 0, 255]);
}
