use super::*;

#[test]
fn sanitization_removes_active_content_and_retains_table_styles() {
    let html=sanitize("<title>PRIVATE_TITLE</title><script>PRIVATE_SCRIPT</script><iframe src='file:///private'></iframe><form><input value='PRIVATE_INPUT'></form><table style='color: red'><tr><td colspan='2' onclick='PRIVATE_EVENT'>Safe body</td></tr></table>", Arc::default()).expect("bounded sanitizer");
    assert!(!html.contains("PRIVATE_"));
    assert!(html.contains("<table style=\"color: red\""));
    assert!(html.contains("colspan=\"2\""));
    assert!(html.contains("Safe body"));
}
#[test]
fn body_colours_survive_with_the_same_rules_as_every_other_element() {
    for (html, kept) in [
        (
            "<html><BODY bgcolor='#123456' onload='PRIVATE()'>Hi",
            "<body bgcolor=\"#123456\">",
        ),
        (
            "<body style=\"background:#fff;font-family:'a>b'\">Hi",
            "<body style=\"background:#fff;font-family:'a&gt;b'\">",
        ),
        ("<body>Hi", "<body>"),
        ("<p>Hi", "<p>"),
        ("<body style='unterminated>Hi", ""),
    ] {
        let clean = sanitize(html, Arc::default()).expect("bounded sanitizer");
        assert!(clean.starts_with(kept), "{clean}");
        assert!(!clean.contains("PRIVATE"));
    }
    let frame = render("<body style='background:#00ff00'>", 20, 20, false).expect("page colour");
    assert_eq!(frame.pixels[..4], [0, 255, 0, 255]);
}

#[test]
fn rejects_invalid_sizes_and_oversized_input_before_rendering() {
    for (width, height) in [(0, 1), (1, 0), (4097, 1), (1, 4097)] {
        assert!(matches!(
            render("", width, height, false),
            Err(Error::Dimensions)
        ));
    }
    assert!(matches!(
        render(&"a".repeat(MAX_HTML_BYTES + 1), 10, 10, false),
        Err(Error::ContentLimit)
    ));
}
#[test]
fn paints_real_table_cells_and_denies_external_resources() {
    let html = "<style>@import url('http://127.0.0.1:9/style'); @font-face {font-family: private;src:url(file:///private-font)}td {width:80px;height:60px}body{margin:0}</style><table cellspacing='0' cellpadding='0'><tr><td style='background:#ff0000'>Hello</td><td style='background:#00ff00'>世界</td></tr></table><img src='http://127.0.0.1:9/tracker'><img src='file:///private-image'>";
    let frame = render(html, 240, 180, false).expect("Blitz raster");
    assert_eq!(frame.pixels.len(), 240 * 180 * 4);
    assert!(
        frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 240 && p[1] < 10 && p[2] < 10 && p[3] > 240)
    );
    assert!(
        frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[1] > 240 && p[0] < 10 && p[2] < 10 && p[3] > 240)
    );
    assert!(
        frame.blocked_resources >= 1,
        "CSS request reaches the denied provider; image URLs are stripped"
    );
}
#[test]
fn borderless_collapsed_layout_tables_do_not_paint_default_black_borders() {
    let html = "<style>body{margin:0;background:white}table{border-collapse:collapse}td{width:50px;height:40px}</style><table border='0' cellpadding='0' cellspacing='0'><tr><td></td><td></td></tr><tr><td></td><td></td></tr></table>";
    let frame = render(html, 140, 120, false).expect("layout table");
    let black = frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] < 20 && p[1] < 20 && p[2] < 20 && p[3] > 240)
        .count();
    assert_eq!(
        black, 0,
        "an empty borderless layout table must not acquire painted borders"
    );
}

#[test]
fn authored_collapsed_table_borders_survive_email_defaults() {
    for (declaration, inline) in [
        ("<style>td{border:2px solid #ff0000}</style>", ""),
        ("", "border:2px solid #ff0000"),
    ] {
        let html = format!(
            "{declaration}<style>body{{margin:0;background:white}}table{{border-collapse:collapse}}td{{width:40px;height:30px}}</style><table><tr><td style='{inline}'></td><td></td></tr></table>"
        );
        let frame = render(&html, 120, 80, false).expect("authored table");
        assert!(
            frame
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[0] > 240 && pixel[1] < 20 && pixel[2] < 20 && pixel[3] > 240),
            "explicit author borders remain visible"
        );
    }
}

#[test]
fn rejects_excessive_dom_nodes_and_nesting() {
    assert!(matches!(
        render(&"<br>".repeat(MAX_NODES), 100, 100, false),
        Err(Error::ContentLimit)
    ));
    let deep = format!(
        "{}text{}",
        "<div>".repeat(MAX_DEPTH + 2),
        "</div>".repeat(MAX_DEPTH + 2)
    );
    assert!(matches!(
        render(&deep, 100, 100, false),
        Err(Error::ContentLimit)
    ));
}

#[test]
fn viewport_scheme_drives_native_css_media_queries() {
    let html = "<style>body{margin:0;}div{width:80px;height:80px;background:#ff0000;}@media(prefers-color-scheme:dark){div{background:#0000ff}}</style><div></div>";
    let light = render(html, 100, 100, false).expect("light layout");
    let dark = render(html, 100, 100, true).expect("dark layout");
    let offset = (40 * 100 + 40) * 4;
    assert_eq!(&light.pixels[offset..offset + 4], &[255, 0, 0, 255]);
    assert_eq!(&dark.pixels[offset..offset + 4], &[0, 0, 255, 255]);
}

#[test]
fn remote_image_and_css_attempts_never_connect_to_listener() {
    use std::{
        io::ErrorKind,
        net::{TcpListener, TcpStream},
    };
    let listener = TcpListener::bind("127.0.0.1:0").expect("synthetic listener");
    listener
        .set_nonblocking(true)
        .expect("nonblocking observer");
    let address = listener.local_addr().expect("listener address");
    // Positive control: the independent listener actually observes connections.
    let control = TcpStream::connect(address).expect("observer positive control");
    let (_accepted, _) = listener.accept().expect("positive control observed");
    drop(control);
    let html = format!(
        "<style>@import url('http://{address}/style');div{{background-image:url('http://{address}/css');width:20px;height:20px}}</style><div></div><img src='http://{address}/image'>"
    );
    let frame = render(&html, 100, 100, false).expect("passive raster");
    assert!(
        frame.blocked_resources >= 1,
        "CSS fixture reaches denied provider; image URL is stripped"
    );
    assert_eq!(
        listener.accept().expect_err("no HTML connection").kind(),
        ErrorKind::WouldBlock
    );
}

/// Where the ink of the first line lies: the leftmost and the rightmost column.
fn ink(html: &str) -> (usize, usize) {
    let frame = render(html, 400, 60, false).expect("page");
    let dark = |at: usize| frame.pixels[at * 4] < 128;
    let columns: Vec<_> = (0..400 * 60)
        .filter(|at| dark(*at))
        .map(|at| at % 400)
        .collect();
    (
        *columns.iter().min().expect("ink"),
        *columns.iter().max().expect("ink"),
    )
}

#[test]
fn writing_from_right_to_left_begins_at_the_right() {
    let (left, _) = ink("<p>Hello</p>");
    assert!(left < 40, "{left}");
    for html in ["<p dir='rtl'>Hello</p>", "<body dir='rtl'><p>Hello</p>"] {
        let (left, right) = ink(html);
        assert!(left > 200 && right > 360, "{html}: {left} to {right}");
    }
}

/// Each of these once took minutes, or all memory.
#[test]
fn pages_made_to_take_long_are_drawn_soon() {
    let began = std::time::Instant::now();
    let marks = format!("<p>e{}</p>", "\u{301}".repeat(500_000));
    let dots = |style: &str| {
        format!("<div style='border:.01px {style};width:990000px;height:990000px'>x</div>")
    };
    for html in [
        marks,
        dots("dotted red"),
        dots("dashed red;border-radius:9px;position:absolute"),
        dots("none;outline:.01px dotted red"),
        dots("dotted red;/*"),
        "<p style='position:absolute;border:1px dotted;width:4900px;height:4900px'>".repeat(5_000),
    ] {
        render(&html, 400, 300, false).expect("page");
    }
    let drawn = "<style>p::before{content:'x';display:block;border:1px dotted;width:990000px;height:990000px}</style><p>x";
    assert!(
        render(drawn, 400, 300, false).is_err(),
        "told as plain text"
    );
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
}
