//! Formatting of a message being written.
//!
//! Marks belong to ranges of plain text, and list items are recognised by how their line
//! begins. The text stands on its own, so it is also what a recipient without HTML reads.

use core::ops::Range;

use linkify::{LinkFinder, LinkKind};
use serde::{Deserialize, Serialize};

use crate::page;

/// What the editor shows for `- `.
const BULLET: &str = "• ";
const INDENT: &str = "    ";
const MAX_LEVEL: usize = 8;

/// One way to emphasise text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Mark {
    /// Heavier letters.
    Bold = 1,
    /// Slanted letters.
    Italic = 2,
    /// A line below.
    Underline = 4,
    /// A line through.
    Strikethrough = 8,
}

/// Every mark with its HTML element, outermost first.
pub const MARKS: [(Mark, &str); 4] = [
    (Mark::Bold, "b"),
    (Mark::Italic, "i"),
    (Mark::Underline, "u"),
    (Mark::Strikethrough, "s"),
];

/// The marks of one piece of text.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Style(u8);

impl Style {
    /// Whether the text has this mark.
    #[must_use]
    pub const fn has(self, mark: Mark) -> bool {
        self.0 & mark as u8 != 0
    }

    /// The same style with one mark set or removed.
    #[must_use]
    pub const fn with(self, mark: Mark, on: bool) -> Self {
        if on {
            Self(self.0 | mark as u8)
        } else {
            Self(self.0 & !(mark as u8))
        }
    }

    /// Whether the text looks like any other.
    #[must_use]
    pub const fn is_plain(self) -> bool {
        self.0 == 0
    }
}

/// A piece of text, in UTF-8 bytes, with a style.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Span {
    start: usize,
    end: usize,
    style: Style,
}

/// The styled pieces of a text, in order and without overlaps.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Styles(Vec<Span>);

impl Styles {
    /// Whether nothing is styled.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each styled piece.
    pub fn iter(&self) -> impl Iterator<Item = (Range<usize>, Style)> {
        self.0.iter().map(|span| (span.start..span.end, span.style))
    }

    /// The style of the character that starts at this byte.
    #[must_use]
    pub fn at(&self, offset: usize) -> Style {
        self.0
            .iter()
            .find(|span| (span.start..span.end).contains(&offset))
            .map_or_else(Style::default, |span| span.style)
    }

    /// The style typed text takes on: that of the character before it.
    #[must_use]
    pub fn before(&self, offset: usize) -> Style {
        offset
            .checked_sub(1)
            .map_or_else(Style::default, |at| self.at(at))
    }

    /// Whether all of a range has a mark.
    #[must_use]
    pub fn all(&self, range: &Range<usize>, mark: Mark) -> bool {
        self.pieces(range).all(|(_, style)| style.has(mark))
    }

    /// Set or remove a mark on a range.
    pub fn mark(&mut self, range: &Range<usize>, mark: Mark, on: bool) {
        let changed: Vec<_> = self
            .pieces(range)
            .map(|(piece, style)| (piece, style.with(mark, on)))
            .collect();
        for (piece, style) in changed {
            self.replaced(&piece, piece.len(), style);
        }
    }

    /// Follow an edit which put `length` bytes of this style in place of a range.
    pub fn replaced(&mut self, range: &Range<usize>, length: usize, style: Style) {
        let mut spans = Vec::with_capacity(self.0.len() + 2);
        let mut push = |start: usize, end: usize, style: Style| {
            if start < end && !style.is_plain() {
                spans.push(Span { start, end, style });
            }
        };
        for span in &self.0 {
            push(span.start, span.end.min(range.start), span.style);
        }
        push(range.start, range.start + length, style);
        for span in &self.0 {
            push(
                span.start.max(range.end) - range.end + range.start + length,
                span.end.max(range.end) - range.end + range.start + length,
                span.style,
            );
        }
        spans.dedup_by(|next, last| {
            let gap = next.start - last.end;
            if gap > 0 || last.style != next.style {
                return false;
            }
            last.end = next.end;
            true
        });
        self.0 = spans;
    }

    /// A range cut where the style changes, unstyled pieces included.
    fn pieces(&self, range: &Range<usize>) -> impl Iterator<Item = (Range<usize>, Style)> {
        let mut at = range.start;
        let mut spans = self
            .0
            .iter()
            .skip_while(move |span| span.end <= range.start)
            .peekable();
        std::iter::from_fn(move || {
            if at >= range.end {
                return None;
            }
            let start = at;
            let style;
            (at, style) = match spans.peek() {
                Some(span) if span.start <= at => (span.end, span.style),
                Some(span) => (span.start, Style::default()),
                None => (range.end, Style::default()),
            };
            at = at.min(range.end);
            if spans.peek().is_some_and(|span| span.end <= at) {
                spans.next();
            }
            Some((start..at, style))
        })
    }
}

/// What was replaced to turn one text into another, and with how much. The cursor tells which
/// of two equal letters was typed.
#[must_use]
pub fn difference(old: &str, new: &str, cursor: usize) -> (Range<usize>, usize) {
    if let Some(length) = new.len().checked_sub(old.len())
        && let Some(at) = cursor.checked_sub(length)
        && let (Some(before), Some(after)) = (old.get(..at), old.get(at..))
        && new.starts_with(before)
        && new.get(cursor..) == Some(after)
    {
        return (at..at, length);
    }
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = old.as_bytes()[start..]
        .iter()
        .rev()
        .zip(new.as_bytes()[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - end) {
        end -= 1;
    }
    (start..old.len() - end, new.len() - end - start)
}

/// How an item of a list is marked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum List {
    /// With a dot.
    Bullets,
    /// With its number.
    Numbers,
}

#[derive(Clone, Copy)]
struct Item<'a> {
    level: usize,
    list: List,
    number: usize,
    /// How many bytes the indentation and the mark take.
    mark: usize,
    text: &'a str,
}

fn item(line: &str) -> Option<Item<'_>> {
    let inner = line.trim_start_matches(' ');
    let indent = line.len() - inner.len();
    let (list, number, mark) = if inner.starts_with(BULLET) {
        (List::Bullets, 1, BULLET.len())
    } else {
        let digits = inner.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=3).contains(&digits) || !inner[digits..].starts_with(". ") {
            return None;
        }
        (List::Numbers, inner[..digits].parse().ok()?, digits + 2)
    };
    Some(Item {
        level: (indent / INDENT.len()).min(MAX_LEVEL),
        list,
        number,
        mark: indent + mark,
        text: &inner[mark..],
    })
}

fn mark(level: usize, list: List, number: usize) -> String {
    let indent = INDENT.repeat(level);
    match list {
        List::Bullets => format!("{indent}{BULLET}"),
        List::Numbers => format!("{indent}{number}. "),
    }
}

/// Changes to the text, in order, each in terms of the text before all of them.
pub type Edits = Vec<(Range<usize>, String)>;

/// Where a position ends up after some edits.
#[must_use]
pub fn moved(offset: usize, edits: &Edits) -> usize {
    let mut result = offset;
    for (range, text) in edits {
        if range.end <= offset {
            result = result + text.len() - range.len();
        } else if range.start < offset {
            result = result + text.len() - (offset - range.start);
        }
    }
    result
}

/// Start of the line a position is in.
fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |at| at + 1)
}

fn line_at(text: &str, start: usize) -> &str {
    text[start..].split('\n').next().unwrap_or_default()
}

/// Give the items after an edited line the numbers that follow from it.
fn renumber(text: &str, mut start: usize, level: usize, mut next: usize, edits: &mut Edits) {
    while start < text.len() {
        let line = line_at(text, start);
        let Some(item) = item(line).filter(|item| item.level >= level) else {
            return;
        };
        if item.level == level {
            if item.list != List::Numbers {
                return;
            }
            if item.number != next {
                edits.push((start..start + item.mark, mark(level, item.list, next)));
            }
            next += 1;
        }
        start += line.len() + 1;
    }
}

/// Turn a line that was just begun with `- ` or `* ` into an item. The cursor is behind it.
#[must_use]
pub fn begun(text: &str, cursor: usize) -> Option<Edits> {
    let start = line_start(text, cursor);
    let before = &text[start..cursor];
    let inner = before.trim_start_matches(' ');
    (inner == "- " || inner == "* ")
        .then(|| vec![(cursor - inner.len()..cursor, BULLET.to_owned())])
}

/// What Enter does in a list: another item, or the end of the list after an empty one.
#[must_use]
pub fn enter(text: &str, cursor: usize) -> Option<Edits> {
    let start = line_start(text, cursor);
    let line = line_at(text, start);
    let item = item(line).filter(|item| cursor >= start + item.mark)?;
    if item.text.trim().is_empty() {
        let shallower = item.level.checked_sub(1).map(|level| {
            let number = numbered_before(text, start, level) + 1;
            mark(level, item.list, number)
        });
        return Some(vec![(
            start..start + line.len(),
            shallower.unwrap_or_default(),
        )]);
    }
    let next = item.number + 1;
    let mut edits = vec![(
        cursor..cursor,
        format!("\n{}", mark(item.level, item.list, next)),
    )];
    if item.list == List::Numbers {
        renumber(
            text,
            start + line.len() + 1,
            item.level,
            next + 1,
            &mut edits,
        );
    }
    Some(edits)
}

/// The number of the last item at a level above a line, or 0.
fn numbered_before(text: &str, start: usize, level: usize) -> usize {
    text[..start]
        .lines()
        .rev()
        .map_while(item)
        .take_while(|item| item.level >= level)
        .find(|item| item.level == level && item.list == List::Numbers)
        .map_or(0, |item| item.number)
}

/// What Backspace does right behind an item's mark: the mark goes, and the text stays.
#[must_use]
pub fn backspace(text: &str, cursor: usize) -> Option<Edits> {
    let start = line_start(text, cursor);
    let item = item(line_at(text, start)).filter(|item| cursor == start + item.mark)?;
    Some(vec![(start..start + item.mark, String::new())])
}

/// Move the items of a selection one level in or out. Nothing outside a list.
#[must_use]
pub fn shift(text: &str, selection: &Range<usize>, inwards: bool) -> Option<Edits> {
    let lines = lines(text, selection);
    let mut found = false;
    let mut edits = Edits::new();
    for (start, line) in lines {
        let Some(item) = item(line) else { continue };
        found = true;
        let level = if inwards {
            (item.level + 1).min(MAX_LEVEL)
        } else {
            item.level.saturating_sub(1)
        };
        if level != item.level {
            let number = if item.list == List::Numbers {
                numbered_before(text, start, level) + 1
            } else {
                1
            };
            edits.push((start..start + item.mark, mark(level, item.list, number)));
        }
    }
    found.then_some(edits)
}

/// Make the lines of a selection items of a list, or plain lines again if they all are.
#[must_use]
pub fn toggle(text: &str, selection: &Range<usize>, list: List) -> Edits {
    let lines: Vec<_> = lines(text, selection)
        .filter(|(_, line)| selection.is_empty() || !line.trim().is_empty())
        .collect();
    let remove = lines
        .iter()
        .all(|(_, line)| item(line).is_some_and(|item| item.list == list));
    lines
        .iter()
        .enumerate()
        .map(|(index, (start, line))| {
            let (level, length) = item(line).map_or((0, 0), |item| (item.level, item.mark));
            let text = if remove {
                String::new()
            } else {
                mark(level, list, index + 1)
            };
            (*start..start + length, text)
        })
        .collect()
}

/// The list every line of a selection belongs to.
#[must_use]
pub fn list_at(text: &str, selection: &Range<usize>) -> Option<List> {
    let mut lines = lines(text, selection).map(|(_, line)| item(line).map(|item| item.list));
    let first = lines.next()??;
    lines.all(|list| list == Some(first)).then_some(first)
}

fn lines<'a>(
    text: &'a str,
    selection: &Range<usize>,
) -> impl Iterator<Item = (usize, &'a str)> + use<'a> {
    let end = selection.end;
    let mut next = Some(line_start(text, selection.start));
    std::iter::from_fn(move || {
        let start = next?;
        let line = line_at(text, start);
        let after = start + line.len() + 1;
        next = (after <= end && after <= text.len()).then_some(after);
        Some((start, line))
    })
}

/// The text without HTML: bullets are written the way they were typed.
#[must_use]
pub fn plain(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match item(line) {
            Some(item) if item.list == List::Bullets => {
                output.push_str(&"  ".repeat(item.level));
                output.push_str("- ");
                output.push_str(item.text);
            }
            _ => output.push_str(line),
        }
    }
    output
}

/// The text with its formatting, or nothing when plain text says it all.
pub(crate) fn html(text: &str, styles: &Styles, quote: &str) -> Option<String> {
    if styles.is_empty() && text.lines().all(|line| item(line).is_none()) {
        return None;
    }
    let text = text.trim_end();
    let mut page = Page {
        text,
        styles,
        finder: LinkFinder::new(),
        open: Vec::new(),
        output: String::with_capacity(text.len() * 2),
    };
    page.finder.kinds(&[LinkKind::Url]);
    let mut start = 0;
    while start < text.len() {
        let line = line_at(text, start);
        if line.starts_with('>') {
            // A quote answered line by line.
            let quoted = text[start..]
                .split_inclusive('\n')
                .take_while(|line| line.starts_with('>'))
                .map(str::len)
                .sum::<usize>();
            page.close(0);
            page.output.push_str(&page::html(
                &text[start..start + quoted],
                page::Flow::default(),
            ));
            start += quoted;
            continue;
        }
        page.line(start, line);
        start += line.len() + 1;
    }
    page.close(0);
    if !quote.is_empty() {
        page.output.push_str("<br>");
        page.output
            .push_str(&page::html(quote, page::Flow::default()));
    }
    Some(page.output)
}

struct Page<'a> {
    text: &'a str,
    styles: &'a Styles,
    finder: LinkFinder,
    /// The lists around the current item, each with an item that is not closed yet.
    open: Vec<List>,
    output: String,
}

impl Page<'_> {
    fn line(&mut self, start: usize, line: &str) {
        let Some(item) = item(line) else {
            self.close(0);
            self.output.push_str("<div>");
            if line.trim().is_empty() {
                self.output.push_str("<br>");
            } else {
                self.words(start..start + line.len());
            }
            self.output.push_str("</div>");
            return;
        };
        self.close(item.level + 1);
        if self.open.len() == item.level + 1 {
            if self.open.last() == Some(&item.list) {
                self.output.push_str("</li>");
            } else {
                self.close(item.level);
            }
        }
        // A level that was skipped would leave a list without an item around it.
        if self.open.len() <= item.level {
            match (item.list, item.number) {
                (List::Bullets, _) => self.output.push_str("<ul>"),
                (List::Numbers, 1) => self.output.push_str("<ol>"),
                (List::Numbers, number) => {
                    self.output.push_str("<ol start=\"");
                    self.output.push_str(&number.to_string());
                    self.output.push_str("\">");
                }
            }
            self.open.push(item.list);
        }
        self.output.push_str("<li>");
        self.words(start + item.mark..start + line.len());
    }

    /// Close lists until this many are open.
    fn close(&mut self, level: usize) {
        while self.open.len() > level {
            self.output.push_str(match self.open.pop() {
                Some(List::Numbers) => "</li></ol>",
                _ => "</li></ul>",
            });
        }
    }

    fn words(&mut self, range: Range<usize>) {
        for part in self.finder.spans(&self.text[range.clone()]) {
            let link = part.kind().is_some();
            if link {
                self.output.push_str("<a href=\"");
                page::escape(part.as_str(), &mut self.output);
                self.output.push_str("\">");
            }
            let part = range.start + part.start()..range.start + part.end();
            for (piece, style) in self.styles.pieces(&part) {
                // Offsets of a damaged draft may point into a character.
                let Some(text) = self.text.get(piece) else {
                    continue;
                };
                let marks = MARKS.iter().filter(|(mark, _)| style.has(*mark));
                for (_, name) in marks.clone() {
                    self.output.push('<');
                    self.output.push_str(name);
                    self.output.push('>');
                }
                page::escape(&text.replace("  ", "\u{a0} "), &mut self.output);
                for (_, name) in marks.rev() {
                    self.output.push_str("</");
                    self.output.push_str(name);
                    self.output.push('>');
                }
            }
            if link {
                self.output.push_str("</a>");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply edits the way the editor does, with `|` as the cursor.
    fn edit(text: &str, change: impl Fn(&str, usize) -> Option<Edits>) -> Option<String> {
        let cursor = text.find('|').expect("cursor");
        let mut text = text.replace('|', "");
        let edits = change(&text, cursor)?;
        let cursor = moved(cursor, &edits);
        for (range, with) in edits.iter().rev() {
            text.replace_range(range.clone(), with);
        }
        text.insert(cursor, '|');
        Some(text)
    }

    #[test]
    fn a_line_begun_with_a_dash_becomes_a_list_which_enter_goes_on_with() {
        assert_eq!(edit("Bring:\n- |", begun).as_deref(), Some("Bring:\n• |"));
        assert_eq!(edit("a - |", begun), None);
        assert_eq!(
            edit("• one|\nafter", enter).as_deref(),
            Some("• one\n• |\nafter")
        );
        assert_eq!(edit("• o|ne", enter).as_deref(), Some("• o\n• |ne"));
        assert_eq!(edit("• one\n• |", enter).as_deref(), Some("• one\n|"));
        assert_eq!(edit("|• one", enter), None);
        assert_eq!(edit("plain|", enter), None);
        assert_eq!(edit("• |one", backspace).as_deref(), Some("|one"));
        assert_eq!(edit("• o|ne", backspace), None);
    }

    #[test]
    fn numbers_stay_in_order_around_a_new_item_and_across_levels() {
        assert_eq!(
            edit("1. a|\n    • x\n2. b\n3. c\nend", enter).as_deref(),
            Some("1. a\n2. |\n    • x\n3. b\n4. c\nend")
        );
        assert_eq!(
            edit("1. a\n2. b|", |text, at| shift(text, &(at..at), true)).as_deref(),
            Some("1. a\n    1. b|")
        );
        assert_eq!(
            edit("1. a\n    1. b|", |text, at| shift(text, &(at..at), false)).as_deref(),
            Some("1. a\n2. b|")
        );
        assert_eq!(
            edit("1. a\n    1. |", enter).as_deref(),
            Some("1. a\n2. |"),
            "an empty nested item goes one level up"
        );
        assert_eq!(
            edit("plain|", |text, at| shift(text, &(at..at), true)),
            None
        );
    }

    #[test]
    fn selected_lines_become_a_list_and_plain_lines_again() {
        let text = "one\n\ntwo";
        let apply = |text: &str, list| {
            let mut output = text.to_owned();
            for (range, with) in toggle(text, &(0..text.len()), list).iter().rev() {
                output.replace_range(range.clone(), with);
            }
            output
        };
        let bullets = apply(text, List::Bullets);
        assert_eq!(bullets, "• one\n\n• two");
        let numbers = apply(&bullets, List::Numbers);
        assert_eq!(numbers, "1. one\n\n2. two");
        assert_eq!(apply(&numbers, List::Numbers), text);
        assert_eq!(list_at("• a\n• b", &(0..7)), Some(List::Bullets));
        assert_eq!(list_at("• a\nb", &(0..6)), None);
    }

    #[test]
    fn marks_follow_the_text_they_were_put_on() {
        let mut styles = Styles::default();
        styles.mark(&(4..8), Mark::Bold, true);
        styles.mark(&(6..10), Mark::Italic, true);
        assert!(styles.all(&(4..8), Mark::Bold) && !styles.all(&(4..9), Mark::Bold));
        assert_eq!(styles.iter().count(), 3);
        // Typed inside bold text, and removed before it.
        styles.replaced(&(5..5), 2, styles.before(5));
        styles.replaced(&(0..3), 0, Style::default());
        assert!(styles.all(&(1..7), Mark::Bold));
        assert_eq!(styles.at(0), Style::default());
        styles.mark(&(0..20), Mark::Bold, false);
        styles.mark(&(0..20), Mark::Italic, false);
        assert!(styles.is_empty());
    }

    #[test]
    fn an_edit_is_found_without_cutting_characters() {
        assert_eq!(difference("abc", "abXc", 3), (2..2, 1));
        assert_eq!(difference("abc", "abXc", 0), (2..2, 1));
        assert_eq!(difference("ab", "abb", 2), (1..1, 1));
        assert_eq!(difference("é", "è", 2), (0..2, 2));
        assert_eq!(difference("aa", "a", 1), (1..2, 0));
    }

    #[test]
    fn formatting_becomes_plain_elements_and_text_is_never_markup() {
        let text = "Hi <all>,\n• see https://a.test/x?a=1&b=2\n    1. two\n• three\nBye";
        let mut styles = Styles::default();
        styles.mark(&(0..2), Mark::Bold, true);
        styles.mark(&(0..2), Mark::Underline, true);
        assert_eq!(
            html(text, &styles, "").as_deref(),
            Some(concat!(
                "<div><b><u>Hi</u></b> &lt;all&gt;,</div>",
                "<ul><li>see <a href=\"https://a.test/x?a=1&amp;b=2\">",
                "https://a.test/x?a=1&amp;b=2</a>",
                "<ol><li>two</li></ol></li><li>three</li></ul><div>Bye</div>"
            ))
        );
        assert_eq!(html("Only words.", &Styles::default(), ""), None);
        assert_eq!(plain("• a\n    • b\n1. c"), "- a\n  - b\n1. c");
    }
}
