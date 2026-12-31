//! The commands that change the text.

use helix_core::{
    Range, Rope, RopeSlice, Selection, SmallVec, Tendril, Transaction, coords_at_pos,
    graphemes::prev_grapheme_boundary, increment, line_ending::line_end_char_index, match_brackets,
    movement, surround,
};
use helix_stdx::rope::RopeSliceExt as _;

use super::Command;
use crate::{STEP, outwards};

/// What a command makes of the text that needs nothing but the text.
pub(super) fn made(
    command: Command,
    rope: &Rope,
    selection: &Selection,
    times: usize,
) -> Option<Transaction> {
    Some(match command {
        Command::DeleteSelection
        | Command::DeleteSelectionNoyank
        | Command::ChangeSelection
        | Command::ChangeSelectionNoyank => {
            Transaction::delete_by_selection(rope, selection, |range| (range.from(), range.to()))
        }
        Command::SwitchCase => each(rope, selection, |text| {
            let swap = |letter: char| -> Tendril {
                if letter.is_lowercase() {
                    letter.to_uppercase().collect()
                } else {
                    letter.to_lowercase().collect()
                }
            };
            text.chars().map(swap).collect()
        }),
        Command::SwitchToLowercase => each(rope, selection, |text| {
            text.chars().flat_map(char::to_lowercase).collect()
        }),
        Command::SwitchToUppercase => each(rope, selection, |text| {
            text.chars().flat_map(char::to_uppercase).collect()
        }),
        Command::JoinSelections => joined(rope, selection, false),
        Command::JoinSelectionsSpace => joined(rope, selection, true),
        Command::Indent => {
            let step: Tendril = STEP.repeat(times).into();
            let starts = lines(rope, selection).filter_map(|line| {
                let start = rope.line_to_char(line);
                let empty = line_end_char_index(&rope.slice(..), line) == start;
                (!empty).then(|| (start, start, Some(step.clone())))
            });
            Transaction::change(rope, starts)
        }
        Command::Unindent => Transaction::change(
            rope,
            lines(rope, selection).filter_map(|line| {
                let start = rope.line_to_char(line);
                let text = std::borrow::Cow::from(rope.line(line));
                let out = text.len() - outwards(&text, times).len();
                (out > 0).then_some((start, start + out, None))
            }),
        ),
        Command::AlignSelections => aligned(rope, selection)?,
        Command::AddNewlineAbove | Command::AddNewlineBelow => {
            let more: Tendril = "\n".repeat(times).into();
            let below = usize::from(command == Command::AddNewlineBelow);
            Transaction::change(
                rope,
                selection.iter().map(|range| {
                    let (first, last) = range.line_range(rope.slice(..));
                    let line = if below == 1 { last + 1 } else { first };
                    let place = rope.line_to_char(line);
                    (place, place, Some(more.clone()))
                }),
            )
        }
        Command::RotateSelectionContentsForward | Command::RotateSelectionContentsBackward => {
            passed_on(
                rope,
                selection,
                times,
                command == Command::RotateSelectionContentsForward,
            )
        }
        Command::Increment => counted(rope, selection, i64::try_from(times).ok()?),
        Command::Decrement => counted(rope, selection, -i64::try_from(times).ok()?),
        _ => return None,
    })
}

fn each(rope: &Rope, selection: &Selection, make: impl Fn(RopeSlice) -> Tendril) -> Transaction {
    Transaction::change_by_selection(rope, selection, |range| {
        let text = make(range.slice(rope.slice(..)));
        (range.from(), range.to(), Some(text))
    })
}

/// The lines the selections are in, each of them once.
fn lines(rope: &Rope, selection: &Selection) -> impl Iterator<Item = usize> {
    let mut lines: Vec<usize> = selection
        .line_ranges(rope.slice(..))
        .flat_map(|(first, last)| first..=last)
        .collect();
    lines.dedup();
    lines.into_iter()
}

/// Every selected character replaced by this one.
pub(super) fn replaced(rope: &Rope, selection: &Selection, character: char) -> Transaction {
    Transaction::change_by_selection(rope, selection, |range| {
        let letters = range.slice(rope.slice(..)).graphemes().map(|_| character);
        let made: Tendril = letters.collect();
        (range.from(), range.to(), Some(made))
    })
}

/// Where what was copied goes.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Paste {
    Before,
    After,
    Over,
}

/// Paste one value for each selection, the last one for the selections that are left. Whole lines
/// go between lines.
pub(super) fn pasted(
    rope: &Rope,
    selection: &Selection,
    values: &[String],
    paste: Paste,
    times: usize,
) -> Option<Transaction> {
    let last = values.last()?;
    let whole = paste != Paste::Over && values.iter().any(|value| value.ends_with('\n'));
    let text = rope.slice(..);
    let (mut added, mut gone) = (0, 0);
    let mut ranges = SmallVec::with_capacity(selection.len());
    let mut values = values.iter().chain(std::iter::repeat(last));
    let changes = Transaction::change_by_selection(rope, selection, |range| {
        let mut value = values.next().unwrap_or(last).repeat(times);
        let mut skipped = 0;
        let (from, to) = match paste {
            Paste::Over => (range.from(), range.to()),
            Paste::Before if whole => {
                let start = text.line_to_char(text.char_to_line(range.from()));
                (start, start)
            }
            Paste::After if whole => {
                let below = range.line_range(text).1 + 1;
                if below == text.len_lines() {
                    // The last line does not end, so the new one begins with that.
                    if value.ends_with('\n') {
                        value.pop();
                    }
                    value.insert(0, '\n');
                    skipped = 1;
                }
                let end = text.line_to_char(below);
                (end, end)
            }
            Paste::Before => (range.from(), range.from()),
            Paste::After => (range.to(), range.to()),
        };
        let length = value.chars().count();
        let start = from + added - gone;
        ranges.push(Range::new(start + skipped, start + length).with_direction(range.direction()));
        added += length;
        gone += to - from;
        (from, to, Some(value.into()))
    });
    Some(changes.with_selection(Selection::new(ranges, selection.primary_index())))
}

/// A new line for each cursor, which is in it afterwards.
pub(super) fn opened(rope: &Rope, selection: &Selection, times: usize, below: bool) -> Transaction {
    let text = rope.slice(..);
    let mut offset = 0;
    let mut ranges = SmallVec::with_capacity(selection.len() * times);
    let changes = Transaction::change_by_selection(rope, selection, |range| {
        let line = if below {
            text.char_to_line(prev_grapheme_boundary(text, range.to()).max(range.from()))
        } else {
            text.char_to_line(range.from())
        };
        let indent: String = text
            .line(line)
            .chars()
            .take_while(|letter| *letter == ' ')
            .collect();
        let (place, one) = if below {
            (line_end_char_index(&text, line), format!("\n{indent}"))
        } else {
            (text.line_to_char(line), format!("{indent}\n"))
        };
        let length = one.chars().count();
        for step in 1..=times {
            let end = place + offset + step * length;
            ranges.push(Range::point(if below { end } else { end - 1 }));
        }
        offset += times * length;
        (place, place, Some(one.repeat(times).into()))
    });
    changes.with_selection(Selection::new(ranges, selection.primary_index() * times))
}

fn joined(rope: &Rope, selection: &Selection, select: bool) -> Transaction {
    let text = rope.slice(..);
    let blank = |letter| matches!(letter, ' ' | '\t');
    let last_line = text.char_to_line(text.len_chars().saturating_sub(1));
    let mut changes: Vec<(usize, usize, Option<Tendril>)> = Vec::new();
    for range in selection {
        let (first, last) = range.line_range(text);
        for line in first..last.max(first + 1).min(last_line) {
            let start = line_end_char_index(&text, line);
            let next = text.line_to_char(line + 1);
            let end = movement::skip_while(text, next, blank).unwrap_or(next);
            let empty = end == line_end_char_index(&text, line + 1);
            changes.push((start, end, (!empty).then(|| " ".into())));
        }
    }
    changes.sort_unstable_by_key(|(from, ..)| *from);
    changes.dedup();
    let mut gone = 0;
    let mut spaces = SmallVec::new();
    for (from, to, space) in &changes {
        if space.is_some() {
            spaces.push(Range::point(from - gone));
        }
        gone += to - from - usize::from(space.is_some());
    }
    let joined = Transaction::change(rope, changes.into_iter());
    if select && !spaces.is_empty() {
        joined.with_selection(Selection::new(spaces, 0))
    } else {
        joined
    }
}

/// Spaces before the selections, so that the first ones of all lines end in the same column, and
/// the second ones as well.
fn aligned(rope: &Rope, selection: &Selection) -> Option<Transaction> {
    let text = rope.slice(..);
    let mut places = Vec::with_capacity(selection.len());
    let mut widths: Vec<usize> = Vec::new();
    let (mut row, mut column, mut before) = (usize::MAX, 0, 0);
    for range in selection {
        let head = coords_at_pos(text, range.head);
        if head.row != coords_at_pos(text, range.anchor).row {
            return None;
        }
        if head.row != row {
            (row, column, before) = (head.row, 0, 0);
        }
        let width = head.col - before;
        if let Some(widest) = widths.get_mut(column) {
            *widest = width.max(*widest);
        } else {
            widths.push(width);
        }
        places.push((range.from(), column, width));
        (before, column) = (head.col, column + 1);
    }
    let spaces = places.into_iter().map(|(place, column, width)| {
        let more = " ".repeat(widths[column] - width);
        (place, place, Some(more.into()))
    });
    Some(Transaction::change(rope, spaces))
}

fn passed_on(rope: &Rope, selection: &Selection, times: usize, forward: bool) -> Transaction {
    let texts = selection.fragments(rope.slice(..));
    let mut texts: Vec<Tendril> = texts.map(|text| text.as_ref().into()).collect();
    let by = times % texts.len();
    if forward {
        texts.rotate_right(by);
    } else {
        texts.rotate_left(by);
    }
    let changes = selection.iter().zip(texts);
    Transaction::change(
        rope,
        changes.map(|(range, text)| (range.from(), range.to(), Some(text))),
    )
}

fn counted(rope: &Rope, selection: &Selection, by: i64) -> Transaction {
    let changes = selection.iter().filter_map(|range| {
        let number = range.fragment(rope.slice(..));
        let counted = increment::integer(&number, by);
        let counted = counted.or_else(|| increment::date_time(&number, by))?;
        Some((range.from(), range.to(), Some(counted.into())))
    });
    Transaction::change(rope, changes)
}

pub(super) fn surrounded(rope: &Rope, selection: &Selection, by: char) -> Transaction {
    let (open, close) = match_brackets::get_pair(by);
    let mut ranges = SmallVec::with_capacity(selection.len());
    let mut changes = Vec::with_capacity(selection.len() * 2);
    for (before, range) in selection.iter().enumerate() {
        changes.push((range.from(), range.from(), Some(Tendril::from_iter([open]))));
        changes.push((range.to(), range.to(), Some(Tendril::from_iter([close]))));
        let around = Range::new(range.from() + 2 * before, range.to() + 2 * before + 2);
        ranges.push(around.with_direction(range.direction()));
    }
    Transaction::change(rope, changes.into_iter())
        .with_selection(Selection::new(ranges, selection.primary_index()))
}

/// Where the pair around each cursor is: the closest one for `m`.
pub(super) fn pairs(
    rope: &Rope,
    selection: &Selection,
    pair: char,
    times: usize,
) -> Option<Vec<usize>> {
    let pair = Some(pair).filter(|pair| *pair != 'm');
    surround::get_surround_pos(None, rope.slice(..), selection, pair, times).ok()
}

/// Another pair in place of the ones found, or none.
pub(super) fn surrounded_again(rope: &Rope, places: &[usize], by: Option<char>) -> Transaction {
    let by = by.map(match_brackets::get_pair);
    let mut changes: Vec<_> = places
        .as_chunks()
        .0
        .iter()
        .flat_map(|[open, close]| {
            [
                (*open, by.map(|(open, _)| open)),
                (*close, by.map(|(_, close)| close)),
            ]
        })
        .collect();
    changes.sort_unstable();
    let changes = changes.into_iter();
    Transaction::change(
        rope,
        changes.map(|(place, by)| (place, place + 1, by.map(|by| Tendril::from_iter([by])))),
    )
}
