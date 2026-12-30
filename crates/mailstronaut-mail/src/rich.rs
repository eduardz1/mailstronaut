//! Formatting of a message being written.
//!
//! Marks belong to ranges of plain text, and list items are recognised by how their line
//! begins. The text stands on its own, so it is also what a recipient without HTML reads.

mod lists;

use core::ops::Range;

use linkify::{LinkFinder, LinkKind};
use serde::{Deserialize, Serialize};

use crate::page;
pub use lists::{Edits, List, backspace, begun, enter, list_at, moved, shift, toggle};
use lists::{item, line_at};

/// What the editor shows for `- `.
const BULLET: &str = "• ";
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

    /// The style of what is written over a range: that of its start, or of the text it follows.
    #[must_use]
    pub fn typed(&self, range: &Range<usize>) -> Style {
        if range.is_empty() {
            self.before(range.start)
        } else {
            self.at(range.start)
        }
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

/// What was replaced to turn one text into another, and with how much, first to last.
///
/// The cursors, in the order of the text, tell which of two equal letters was typed, and that what
/// is between them stayed.
#[must_use]
pub fn differences(old: &str, new: &str, cursors: &[usize]) -> Vec<(Range<usize>, usize)> {
    if let Some(same) = same_everywhere(old, new, cursors) {
        return same;
    }
    if cursors.len() < 2 || old.matches('\n').count() != new.matches('\n').count() {
        return vec![difference(old, new)];
    }
    let mut start = 0;
    let lines = old.split('\n').zip(new.split('\n'));
    let lines = lines.filter_map(|(old, new)| {
        let line = start;
        start += old.len() + 1;
        let (range, length) = difference(old, new);
        (old != new).then(|| (line + range.start..line + range.end, length))
    });
    lines.collect()
}

/// As much written at each cursor, or as much deleted there.
fn same_everywhere(old: &str, new: &str, cursors: &[usize]) -> Option<Vec<(Range<usize>, usize)>> {
    let count = cursors.len();
    let (more, less) = (
        new.len().saturating_sub(old.len()),
        old.len().saturating_sub(new.len()),
    );
    if count == 0 || !(more + less).is_multiple_of(count) {
        return None;
    }
    let (more, less) = (more / count, less / count);
    let (mut from, mut to) = (0, 0);
    let mut found = Vec::with_capacity(count);
    for cursor in cursors {
        let end = cursor.checked_sub(more)?;
        let between = new.get(to..end)?;
        let start = from + between.len();
        (old.get(from..start)? == between).then_some(())?;
        (from, to) = (start + less, *cursor);
        found.push((start..from, more));
    }
    (old.get(from..)? == new.get(to..)?).then_some(found)
}

fn difference(old: &str, new: &str) -> (Range<usize>, usize) {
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
    /// With it, the number a program gives the next item by itself.
    open: Vec<(List, usize)>,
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
            if self.open.last().is_some_and(|(list, _)| *list == item.list) {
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
            self.open.push((item.list, item.number));
        }
        // An answer to somebody's third question keeps its number.
        match self.open.last_mut() {
            Some((List::Numbers, next)) => {
                if *next == item.number {
                    self.output.push_str("<li>");
                } else {
                    self.output.push_str("<li value=\"");
                    self.output.push_str(&item.number.to_string());
                    self.output.push_str("\">");
                }
                *next = item.number.saturating_add(1);
            }
            _ => self.output.push_str("<li>"),
        }
        self.words(start + item.mark..start + line.len());
    }

    /// Close lists until this many are open.
    fn close(&mut self, level: usize) {
        while self.open.len() > level {
            self.output.push_str(match self.open.pop() {
                Some((List::Numbers, _)) => "</li></ol>",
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
mod tests;
