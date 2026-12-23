//! Lists, recognised by how their lines begin, and what Enter, Tab and Backspace do in them.

use core::ops::Range;

use super::BULLET;

const INDENT: &str = "    ";

const MAX_LEVEL: usize = 8;

/// How an item of a list is marked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum List {
    /// With a dot.
    Bullets,
    /// With its number.
    Numbers,
}

#[derive(Clone, Copy)]
pub(super) struct Item<'a> {
    pub(super) level: usize,
    pub(super) list: List,
    pub(super) number: usize,
    /// How many bytes the indentation and the mark take.
    pub(super) mark: usize,
    pub(super) text: &'a str,
}

pub(super) fn item(line: &str) -> Option<Item<'_>> {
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

pub(super) fn line_at(text: &str, start: usize) -> &str {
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
