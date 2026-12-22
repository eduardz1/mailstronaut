//! Plain text presented as HTML, so that one renderer shows every message alike.

use linkify::{LinkFinder, LinkKind};

/// Quotes nested deeper than this are drawn at this depth.
const MAX_QUOTE_DEPTH: usize = 12;
const QUOTE: &str = "<blockquote style=\"margin:8px 0;padding-left:12px;border-left:2px solid #c4c9d2;color:#5f6673\">";
const LINES: &str = "<div style=\"white-space:pre-wrap;overflow-wrap:anywhere\">";

/// How the sender's program broke its lines, from the part's Content-Type.
#[derive(Clone, Copy, Default)]
pub(super) struct Flow {
    /// RFC 3676: a line ending in a space continues on the next one.
    pub(super) flowed: bool,
    /// RFC 3676: that space is not part of the text.
    pub(super) delete_space: bool,
}

struct Line<'a> {
    depth: usize,
    text: std::borrow::Cow<'a, str>,
}

/// Remove the quote marks. `> > text` and `>> text` both mean depth two.
fn unquote(line: &str, flow: Flow) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    loop {
        // "> text" is a quote; a space before a mark counts only between two marks.
        let next = if depth > 0 && !flow.flowed {
            rest.strip_prefix(' ').unwrap_or(rest)
        } else {
            rest
        };
        let Some(inner) = next.strip_prefix('>') else {
            break;
        };
        depth += 1;
        rest = inner;
    }
    if depth > 0 || flow.flowed {
        rest = rest.strip_prefix(' ').unwrap_or(rest);
    }
    (depth, rest)
}

fn lines(text: &str, flow: Flow) -> Vec<Line<'_>> {
    let mut result: Vec<Line<'_>> = Vec::new();
    let mut continues = false;
    for line in text.lines() {
        let (depth, line) = unquote(line, flow);
        let soft = flow.flowed && line.ends_with(' ') && line != "-- ";
        let line = if soft && flow.delete_space {
            &line[..line.len() - 1]
        } else {
            line
        };
        match result.last_mut() {
            Some(previous) if continues && previous.depth == depth && line != "-- " => {
                previous.text.to_mut().push_str(line);
            }
            _ => result.push(Line {
                depth,
                text: line.into(),
            }),
        }
        continues = soft;
    }
    let blank = |line: &Line<'_>| line.depth == 0 && line.text.trim().is_empty();
    let start = result.iter().take_while(|line| blank(line)).count();
    let end = result.len()
        - result[start..]
            .iter()
            .rev()
            .take_while(|line| blank(line))
            .count();
    result.truncate(end);
    result.split_off(start)
}

fn escape(text: &str, output: &mut String) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(character),
        }
    }
}

/// The same words and line structure, with quotes indented and web addresses as links.
pub(super) fn html(text: &str, flow: Flow) -> String {
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]);
    let mut output = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0;
    let mut open = false;
    for line in lines(text, flow) {
        let wanted = line.depth.min(MAX_QUOTE_DEPTH);
        if wanted != depth && open {
            output.push_str("</div>");
            open = false;
        }
        while depth < wanted {
            output.push_str(QUOTE);
            depth += 1;
        }
        while depth > wanted {
            output.push_str("</blockquote>");
            depth -= 1;
        }
        if open {
            output.push('\n');
        } else {
            output.push_str(LINES);
            open = true;
        }
        for span in finder.spans(&line.text) {
            if span.kind().is_some() {
                output.push_str("<a href=\"");
                escape(span.as_str(), &mut output);
                output.push_str("\">");
                escape(span.as_str(), &mut output);
                output.push_str("</a>");
            } else {
                escape(span.as_str(), &mut output);
            }
        }
    }
    if open {
        output.push_str("</div>");
    }
    for _ in 0..depth {
        output.push_str("</blockquote>");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::{Flow, html, lines, unquote};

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
}
