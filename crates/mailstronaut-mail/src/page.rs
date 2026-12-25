//! Plain text presented as HTML, so that one renderer shows every message alike.

use linkify::{LinkFinder, LinkKind};

/// Quotes nested deeper than this are drawn at this depth.
const MAX_QUOTE_DEPTH: usize = 12;
const QUOTE: &str = "<blockquote style=\"margin:8px 0;padding-left:12px;border-left:2px solid #c4c9d2;color:#5f6673\">";
const LINES: &str = "<div style=\"white-space:pre-wrap;overflow-wrap:anywhere\">";

/// How the sender's program broke its lines, from the part's Content-Type.
#[derive(Clone, Copy, Debug, Default)]
pub struct Flow {
    /// RFC 3676: a line ending in a space continues on the next one.
    pub flowed: bool,
    /// RFC 3676: that space is not part of the text.
    pub delete_space: bool,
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

pub(crate) fn escape(text: &str, output: &mut String) {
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

/// Whether text is written from right to left, as its first letter tells.
fn from_right(text: &str) -> bool {
    let first = text.chars().find(|letter| letter.is_alphabetic());
    first.is_some_and(|letter| {
        matches!(letter, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}')
    })
}

/// The same words and line structure, with quotes indented and web addresses as links.
#[must_use]
pub fn html(text: &str, flow: Flow) -> String {
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]);
    let mut output = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0;
    let mut open = false;
    let rightward = from_right(text);
    if rightward {
        output.push_str("<div dir=\"rtl\">");
    }
    let lines = lines(text, flow);
    let earlier = earlier(&lines);
    for (index, line) in lines.into_iter().enumerate() {
        if Some(index) == earlier {
            if open {
                output.push_str("</div>");
                open = false;
            }
            output.push_str("<div class=\"gmail_quote\">");
        }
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
    if earlier.is_some() {
        output.push_str("</div>");
    }
    if rightward {
        output.push_str("</div>");
    }
    output
}

/// Where the earlier message below a reply begins, with the line that names its author. A
/// quote with anything but a signature after it was answered line by line, and is not one.
fn earlier(lines: &[Line<'_>]) -> Option<usize> {
    let quoted = |line: &Line<'_>| line.depth > 0;
    let blank = |line: &Line<'_>| line.text.trim().is_empty();
    let signature = lines
        .iter()
        .rposition(|line| line.depth == 0 && line.text == "-- ");
    let last = lines.iter().rposition(quoted)?;
    if lines[last + 1..signature.map_or(lines.len(), |at| at.max(last + 1))]
        .iter()
        .any(|line| !blank(line))
    {
        return None;
    }
    let first = lines[..last]
        .iter()
        .rposition(|line| !quoted(line) && !blank(line))
        .map_or(0, |before| before + 1);
    let start = first + lines[first..].iter().position(quoted)?;
    // Long attributions are wrapped onto a second line.
    let mut named = start;
    for (index, line) in lines[..start].iter().enumerate().rev() {
        if blank(line) {
            if named < start {
                break;
            }
        } else if (named == start && line.text.trim_end().ends_with(':'))
            || (named < start && start - named < 4 && !line.text.ends_with('.'))
        {
            named = index;
        } else {
            break;
        }
    }
    Some(named)
}

/// What the sender wrote, without the earlier message quoted below it.
#[must_use]
pub fn written(text: &str) -> std::borrow::Cow<'_, str> {
    let lines = lines(text, Flow::default());
    let own = earlier(&lines).map_or(&[][..], |at| &lines[..at]);
    if own.iter().all(|line| line.text.trim().is_empty()) {
        return text.into();
    }
    let own: Vec<_> = own.iter().map(|line| line.text.as_ref()).collect();
    own.join("\n").into()
}

#[cfg(test)]
mod tests;
