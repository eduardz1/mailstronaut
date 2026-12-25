use super::{Flow, html, lines, unquote, written};

#[test]
fn a_preview_leaves_out_the_quoted_message_unless_nothing_else_was_written() {
    let reply = "Done.\n\nNoor\n\nOn Monday, Ada wrote:\n> Could you?\n";
    assert_eq!(written(reply).trim_end(), "Done.\n\nNoor");
    for kept in [
        "Only words.",
        "On Monday, Ada wrote:\n> Could you?",
        "> Could you?\nYes.",
    ] {
        assert_eq!(written(kept), kept);
    }
}

const PLAIN: Flow = Flow {
    flowed: false,
    delete_space: false,
};

fn text(input: &str, flow: Flow) -> Vec<(usize, String)> {
    lines(input, flow)
        .into_iter()
        .map(|line| (line.depth, line.text.into_owned()))
        .collect()
}

#[test]
fn both_common_quote_styles_give_the_same_depth() {
    assert_eq!(unquote("> > twice", PLAIN), (2, "twice"));
    assert_eq!(unquote(">> twice", PLAIN), (2, "twice"));
    assert_eq!(unquote(">   indented", PLAIN), (1, "  indented"));
    assert_eq!(unquote("  a > b", PLAIN), (0, "  a > b"));
}

#[test]
fn flowed_paragraphs_join_but_fixed_lines_and_signatures_do_not() {
    let flow = Flow {
        flowed: true,
        delete_space: false,
    };
    assert_eq!(
        text("One \ntwo.\n From here.\n> quoted \n> words\n-- \nMe", flow),
        [
            (0, "One two.".into()),
            (0, "From here.".into()),
            (1, "quoted words".into()),
            (0, "-- ".into()),
            (0, "Me".into()),
        ]
    );
    assert_eq!(
        text("One \ntwo.", PLAIN),
        [(0, "One ".into()), (0, "two.".into())]
    );
    let delete = Flow {
        delete_space: true,
        ..flow
    };
    assert_eq!(text("Uni \ncode", delete), [(0, "Unicode".into())]);
}

#[test]
fn markup_in_text_stays_text_and_only_web_addresses_become_links() {
    let page = html(
        "\n<b>not bold</b> see https://example.org/?a=1&b=\"2.\n> earlier\n\n",
        PLAIN,
    );
    assert!(page.contains("&lt;b&gt;not bold&lt;/b&gt;"));
    assert!(
        page.contains("<a href=\"https://example.org/?a=1&amp;b=\">"),
        "{page}"
    );
    assert!(!page.contains("<b>"));
    assert_eq!(page.matches("<blockquote").count(), 1);
    assert_eq!(page.matches("</blockquote>").count(), 1);
    assert_eq!(html("\n \n", PLAIN), "");
}

#[test]
fn an_earlier_message_below_a_reply_is_set_apart_with_its_author() {
    let at = |text: &str| super::earlier(&lines(text, PLAIN));
    assert_eq!(
        at("Yes.\n\nOn Monday, A wrote:\n> Shall we?\n>\n> A"),
        Some(2)
    );
    assert_eq!(
        at("Yes.\n\nOn Monday at 10:00,\nA <a@example.test> wrote:\n\n> Shall we?"),
        Some(2)
    );
    assert_eq!(at("Yes.\n> Shall we?\n\n-- \nB"), Some(1));
    assert_eq!(at("> Shall we?\n\nYes.\n"), None);
    assert_eq!(at("> Shall we?\nYes.\n> When?\nNow."), None);
    assert_eq!(at("No quote:\nhere"), None);
    let page = html("Yes.\n\nA wrote:\n> One\n>> Two\n\n-- \nB", PLAIN);
    assert_eq!(page.matches("<div").count(), page.matches("</div>").count());
    assert!(
        page.contains("</div><div class=\"gmail_quote\"><div"),
        "{page}"
    );
}

#[test]
fn text_written_from_right_to_left_begins_at_the_right() {
    let page = html("12. שלום\n\nHello", PLAIN);
    assert!(page.starts_with("<div dir=\"rtl\">"), "{page}");
    assert_eq!(page.matches("<div").count(), page.matches("</div>").count());
    assert!(!html("Hello שלום", PLAIN).contains("rtl"));
}
