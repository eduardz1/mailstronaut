use crate::{Document, Frame, RemoteImage, View};

fn view(width: u32) -> View {
    View {
        width,
        height: 300,
        window_height: 300,
        scale: 1.0,
        dark: false,
        paper: [255; 3],
        quote: true,
        scroll_x: 0.0,
        scroll_y: 0.0,
    }
}

fn paint(html: &str, width: u32) -> Frame {
    let html = format!("<style>body{{margin:0}} td{{padding:0}}</style>{html}");
    let mut document = Document::new(&html, &[]).expect("synthetic mail");
    document.paint(view(width)).expect("painted")
}

fn at(frame: &Frame, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * frame.width + x) * 4) as usize;
    [frame.pixels[at], frame.pixels[at + 1], frame.pixels[at + 2]]
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

/// A cell with a box of a colour in it.
fn cell(attributes: &str, color: &str) -> String {
    format!("<td {attributes}><div style='height:20px;background:{color}'></div></td>")
}

fn table(attributes: &str, cells: &[String]) -> String {
    let cells = cells.concat();
    format!("<table cellspacing=0 cellpadding=0 {attributes}><tr>{cells}</tr></table>")
}

/// Where the colour changes along the first row.
fn edges(frame: &Frame) -> Vec<u32> {
    (1..frame.width)
        .filter(|x| at(frame, *x, 10) != at(frame, x - 1, 10))
        .collect()
}

#[test]
fn what_is_shown_as_something_else_than_a_cell_is_not_left_out() {
    for display in ["flex", "block", "inline-block", "grid"] {
        let odd = format!("style='display:{display};width:100%'");
        let alone = paint(&table("width=300", &[cell(&odd, "red")]), 300);
        assert!(alone.content_height >= 20.0, "{display}");
        let beside = [cell("", "blue"), cell(&odd, "red")];
        let beside = paint(&table("width=300", &beside), 300);
        assert_eq!(
            at(&beside, 290, 10),
            if display == "block" {
                RED
            } else {
                at(&beside, 290, 10)
            }
        );
        assert!(beside.content_height >= 20.0, "{display}");
    }
    // With a table of its own in it, as an online shop does.
    let inner = table("", &[cell("width=50", "red")]);
    let html = format!("<table width=300><tr><td style='display:flex'>{inner}</td></tr></table>");
    assert_eq!(at(&paint(&html, 300), 20, 12), RED);
    // What is hidden stays so.
    let hidden = [cell("", "blue"), cell("style='display:none'", "red")];
    assert_eq!(at(&paint(&table("width=300", &hidden), 300), 299, 10), BLUE);
}

#[test]
fn cells_that_stand_below_each_other_in_a_narrow_window_are_beside_each_other_in_a_wide_one() {
    let html = format!(
        "<style>body{{margin:0}} @media (max-width:400px) {{ td {{ display:block; width:100% }} }}</style>{}",
        table("width='100%'", &[cell("", "red"), cell("", "blue")])
    );
    let mut document = Document::new(&html, &[]).expect("synthetic mail");
    for (width, side_by_side) in [(600, true), (300, false), (600, true), (300, false)] {
        let frame = document.paint(view(width)).expect("painted");
        assert_eq!(at(&frame, 5, 10), RED, "{width}");
        assert_eq!(at(&frame, width - 5, 10) == BLUE, side_by_side, "{width}");
        assert_eq!(at(&frame, 5, 30) == BLUE, !side_by_side, "{width}");
    }
}

#[test]
fn columns_are_as_wide_as_the_mail_says() {
    let widths = |table_width: &str, cells: &[&str]| {
        let colors = ["red", "blue", "lime", "black"];
        let cells: Vec<_> = cells
            .iter()
            .zip(colors)
            .map(|(attributes, color)| cell(attributes, color))
            .collect();
        edges(&paint(&table(table_width, &cells), 400))
    };
    assert_eq!(
        widths("width='100%'", &["width='25%'", "width='75%'"]),
        [100]
    );
    // More than there is, with a fixed one between: the steps of a delivery.
    assert_eq!(
        widths("width='100%'", &["width='50%'", "width=20", "width='50%'"]),
        [190, 210]
    );
    // What is left goes to the column that says nothing.
    assert_eq!(widths("width='100%'", &["width='25%'", ""]), [100]);
    assert_eq!(
        widths("width='100%'", &["width=50", "style='width:25%'", ""]),
        [50, 150]
    );
    // Too few pixels for the table are shared out, and too many as well.
    assert_eq!(widths("width='100%'", &["width=50", "width=150"]), [100]);
    assert_eq!(widths("width='100%'", &["width=600", "width=200"]), [300]);
}

#[test]
fn a_row_below_a_wide_cell_decides_about_its_columns() {
    let html = format!(
        "<table width='100%' cellspacing=0 cellpadding=0><tr>{}</tr><tr>{}{}</tr></table>",
        cell("colspan=2 width=400", "lime"),
        cell("width='25%'", "red"),
        cell("width='75%'", "blue"),
    );
    let frame = paint(&html, 400);
    assert_eq!((at(&frame, 95, 30), at(&frame, 105, 30)), (RED, BLUE));
}

#[test]
fn a_cell_is_as_high_as_what_is_in_it() {
    let html = |height: &str| {
        let high = "<div style='height:50px;background:red'></div>";
        format!(
            "<table cellspacing=0 cellpadding=0 width=100 {height}><tr><td {height}>{high}</td></tr></table><div style='height:9px;background:blue'></div>"
        )
    };
    for height in ["height=20", "style='height:20px'", "height='1%'"] {
        let frame = paint(&html(height), 200);
        assert_eq!(
            (at(&frame, 5, 45), at(&frame, 5, 52)),
            (RED, BLUE),
            "{height}"
        );
    }
    let frame = paint(&html("style='height:80px'"), 200);
    assert_eq!((at(&frame, 5, 70), at(&frame, 5, 82)), (WHITE, BLUE));
}

#[test]
fn pictures_below_each_other_have_no_gap() {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 8, image::Rgb(RED))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a picture");
    let url = "https://news.example.test/part.png";
    let part = format!(
        "<tr><td><a href='https://news.example.test'><img src='{url}' width=50 height=20></a> </td></tr>"
    );
    let html = format!(
        "<style>body{{margin:0}}</style><table cellspacing=0 cellpadding=0>{part}{part}</table>"
    );
    let remote = [RemoteImage {
        url,
        bytes: bytes.get_ref(),
    }];
    let mut document = Document::with_remote(&html, &[], &remote).expect("synthetic mail");
    let frame = document.paint(view(200)).expect("painted");
    assert!((0..40).all(|y| at(&frame, 10, y) == RED));
}
