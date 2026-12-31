//! The commands that only move the cursors, or select something else.

use helix_core::{
    Position, Range, Rope, RopeSlice, Selection, SmallVec, coords_at_pos,
    graphemes::{
        next_grapheme_boundary, nth_next_grapheme_boundary, nth_prev_grapheme_boundary,
        prev_grapheme_boundary,
    },
    line_ending::line_end_char_index,
    match_brackets, movement,
    movement::{Direction, Movement},
    pos_at_coords, search, selection,
    textobject::{self, TextObject},
};
use helix_stdx::rope::{Regex, RopeSliceExt as _};

use super::Command;
use crate::Question;

/// Where each cursor goes to, for a command that moves every one of them alike.
pub(super) fn moved(
    command: Command,
    text: RopeSlice,
    range: Range,
    count: Option<usize>,
    extend: bool,
) -> Option<Range> {
    let times = count.unwrap_or(1);
    let how = if extend {
        Movement::Extend
    } else {
        Movement::Move
    };
    let line = range.cursor_line(text);
    let place = match command {
        Command::MoveCharLeft => nth_prev_grapheme_boundary(text, range.cursor(text), times),
        Command::MoveCharRight => nth_next_grapheme_boundary(text, range.cursor(text), times),
        Command::MoveLineDown | Command::MoveLineUp => {
            let at = coords_at_pos(text, range.cursor(text));
            let row = if command == Command::MoveLineDown {
                (at.row + times).min(text.len_lines() - 1)
            } else {
                at.row.saturating_sub(times)
            };
            pos_at_coords(text, Position::new(row, at.col), true)
        }
        Command::GotoFileStart if count.is_none() => 0,
        Command::GotoFileStart | Command::GotoLine if count.is_some() => {
            text.line_to_char((times - 1).min(last_line(text)))
        }
        Command::GotoLastLine | Command::GotoLine => text.line_to_char(last_line(text)),
        Command::GotoColumn => {
            let start = text.line_to_char(line);
            nth_next_grapheme_boundary(text, start, times - 1).min(line_end_char_index(&text, line))
        }
        Command::GotoLineStart => text.line_to_char(line),
        Command::GotoLineEnd => {
            let end = line_end_char_index(&text, line);
            nth_prev_grapheme_boundary(text, end, 1).max(text.line_to_char(line))
        }
        Command::GotoFirstNonwhitespace => {
            let first = text.line(line).first_non_whitespace_char()?;
            text.line_to_char(line) + first
        }
        Command::MatchBrackets => {
            match_brackets::find_matching_bracket_plaintext(text, range.cursor(text))?
        }
        Command::GotoNextParagraph => {
            return Some(movement::move_next_paragraph(text, range, times, how));
        }
        Command::GotoPrevParagraph => {
            return Some(movement::move_prev_paragraph(text, range, times, how));
        }
        _ => {
            let word = by_word(command)?(text, range, times);
            return Some(if extend {
                range.put_cursor(text, word.cursor(text), true)
            } else {
                word
            });
        }
    };
    Some(range.put_cursor(text, place, extend))
}

fn by_word(command: Command) -> Option<fn(RopeSlice, Range, usize) -> Range> {
    Some(match command {
        Command::MoveNextWordStart => movement::move_next_word_start,
        Command::MovePrevWordStart => movement::move_prev_word_start,
        Command::MoveNextWordEnd => movement::move_next_word_end,
        Command::MoveNextLongWordStart => movement::move_next_long_word_start,
        Command::MovePrevLongWordStart => movement::move_prev_long_word_start,
        Command::MoveNextLongWordEnd => movement::move_next_long_word_end,
        _ => return None,
    })
}

/// The last line with something in it: a text that ends with a new line has none after that.
fn last_line(text: RopeSlice) -> usize {
    let last = text.len_lines() - 1;
    if text.line(last).len_chars() == 0 {
        last.saturating_sub(1)
    } else {
        last
    }
}

/// How to look for a character in the line and beyond.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Find {
    pub(super) forward: bool,
    /// Whether the character itself is selected as well.
    pub(super) with: bool,
}

impl Find {
    pub(super) fn select(
        self,
        text: RopeSlice,
        range: Range,
        character: char,
        times: usize,
        extend: bool,
    ) -> Range {
        let cursor = range.cursor(text);
        let after = next_grapheme_boundary(text, cursor);
        let (from, direction) = match (self.with, self.forward) {
            (true, true) => (after, Direction::Forward),
            (true, false) => (cursor, Direction::Backward),
            (false, true) => (next_grapheme_boundary(text, after), Direction::Forward),
            (false, false) => (prev_grapheme_boundary(text, cursor), Direction::Backward),
        };
        let found = search::find_nth_char(times, text, character, from, direction);
        found.map_or(range, |place| {
            let place = match (self.with, self.forward) {
                (true, _) => place,
                (false, true) => prev_grapheme_boundary(text, place),
                (false, false) => next_grapheme_boundary(text, place),
            };
            let from = if extend { range } else { Range::point(cursor) };
            from.put_cursor(text, place, true)
        })
    }
}

/// The text object that a character stands for.
pub(super) fn object(
    text: RopeSlice,
    range: Range,
    what: TextObject,
    character: char,
    times: usize,
) -> Range {
    match character {
        'w' => textobject::textobject_word(text, range, what, times, false),
        'W' => textobject::textobject_word(text, range, what, times, true),
        'p' => textobject::textobject_paragraph(text, range, what, times),
        'm' => textobject::textobject_pair_surround_closest(None, text, range, what, times),
        pair if !pair.is_alphanumeric() => {
            textobject::textobject_pair_surround(None, text, range, what, pair, times)
        }
        _ => range,
    }
}

/// What is selected after a command that is about the selections themselves.
pub(super) fn changed(
    command: Command,
    rope: &Rope,
    selection: &Selection,
    times: usize,
) -> Option<Selection> {
    let text = rope.slice(..);
    let all = selection.clone();
    Some(match command {
        Command::SelectAll => Selection::single(0, text.len_chars()),
        Command::ExtendLineBelow => all.transform(|range| {
            let (first, last) = range.line_range(text);
            let (start, end) = whole(text, first, last);
            let already = range.from() == start && range.to() == end;
            let last = last + times - usize::from(!already);
            Range::new(start, whole(text, first, last).1)
        }),
        Command::ExtendToLineBounds => all.transform(|range| {
            let (first, last) = range.line_range(text);
            let (start, end) = whole(text, first, last);
            Range::new(start, end).with_direction(range.direction())
        }),
        Command::ShrinkToLineBounds => all.transform(|range| shrunk(text, range)),
        Command::SplitSelectionOnNewline => selection::split_on_newline(text, selection),
        Command::MergeSelections => all.merge_ranges(),
        Command::MergeConsecutiveSelections => all.merge_consecutive_ranges(),
        Command::KeepPrimarySelection => all.into_single(),
        Command::RemovePrimarySelection if all.len() > 1 => {
            let main = all.primary_index();
            all.remove(main)
        }
        Command::CopySelectionOnNextLine => copied(text, selection, times, true),
        Command::CopySelectionOnPrevLine => copied(text, selection, times, false),
        Command::CollapseSelection => all.transform(|range| Range::point(range.cursor(text))),
        Command::FlipSelections => all.transform(|range| range.flip()),
        Command::EnsureSelectionsForward => {
            all.transform(|range| range.with_direction(Direction::Forward))
        }
        Command::TrimSelections => trimmed(text, selection),
        Command::RotateSelectionsForward => {
            let main = (all.primary_index() + times) % all.len();
            Selection::new(all.ranges().into(), main)
        }
        Command::RotateSelectionsBackward => {
            let back = times % all.len();
            let main = (all.primary_index() + all.len() - back) % all.len();
            Selection::new(all.ranges().into(), main)
        }
        _ => return None,
    })
}

/// Where these lines start and end.
fn whole(text: RopeSlice, first: usize, last: usize) -> (usize, usize) {
    let lines = text.len_lines();
    (
        text.line_to_char(first),
        text.line_to_char((last + 1).min(lines)),
    )
}

fn shrunk(text: RopeSlice, range: Range) -> Range {
    let (first, last) = range.line_range(text);
    if first == last {
        return range;
    }
    let (mut start, mut end) = whole(text, first, last);
    if start != range.from() {
        start = whole(text, first, first).1;
    }
    if end != range.to() {
        end = text.line_to_char(last);
    }
    Range::new(start, end).with_direction(range.direction())
}

fn trimmed(text: RopeSlice, selection: &Selection) -> Selection {
    let space = |character: char| character.is_whitespace();
    let ranges: SmallVec<[Range; 1]> = selection
        .iter()
        .filter(|range| !range.slice(text).chars().all(space))
        .map(|range| {
            let start = movement::skip_while(text, range.from(), space);
            let end = movement::backwards_skip_while(text, range.to(), space);
            Range::new(
                start.unwrap_or_else(|| range.from()),
                end.unwrap_or_else(|| range.to()),
            )
            .with_direction(range.direction())
        })
        .collect();
    if ranges.is_empty() {
        return Selection::point(selection.primary().cursor(text));
    }
    let main = selection.primary();
    let main = ranges.iter().position(|range| range.overlaps(&main));
    let main = main.unwrap_or(ranges.len() - 1);
    Selection::new(ranges, main)
}

/// The same columns on further lines, where they are long enough.
fn copied(text: RopeSlice, selection: &Selection, times: usize, below: bool) -> Selection {
    let mut ranges: SmallVec<[Range; 1]> = selection.ranges().into();
    let mut main = selection.primary_index();
    for range in selection {
        let (head, anchor) = if range.anchor < range.head {
            (prev_grapheme_boundary(text, range.head), range.anchor)
        } else {
            (range.head, prev_grapheme_boundary(text, range.anchor))
        };
        let (head, anchor) = (coords_at_pos(text, head), coords_at_pos(text, anchor));
        let height = head.row.abs_diff(anchor.row) + 1;
        let on = |at: Position, offset: usize| {
            let row = if below {
                Some(at.row + offset).filter(|row| *row < text.len_lines())
            } else {
                at.row.checked_sub(offset)
            };
            let place = pos_at_coords(text, Position::new(row?, at.col), true);
            Some((place, coords_at_pos(text, place).col == at.col))
        };
        let further =
            (1..).map_while(|step| on(anchor, step * height).zip(on(head, step * height)));
        let further = further.filter(|((_, one), (_, other))| *one && *other);
        for ((anchor, _), (head, _)) in further.take(times) {
            if *range == selection.primary() {
                main = ranges.len();
            }
            ranges.push(Range::point(anchor).put_cursor(text, head, true));
        }
    }
    Selection::new(ranges, main)
}

/// What is selected once a question is answered with this expression.
pub(super) fn answered(
    question: Question,
    text: RopeSlice,
    selection: &Selection,
    expression: &Regex,
    extend: bool,
) -> Option<Selection> {
    match question {
        Question::Search => found(text, selection, expression, true, extend),
        Question::SearchBack => found(text, selection, expression, false, extend),
        Question::Select => selection::select_on_matches(text, selection, expression),
        Question::Split => Some(selection::split_on_matches(text, selection, expression)),
        Question::Keep => selection::keep_or_remove_matches(text, selection, expression, false),
        Question::Remove => selection::keep_or_remove_matches(text, selection, expression, true),
    }
}

/// The next match, from the other end of the text if there is none before that.
pub(super) fn found(
    text: RopeSlice,
    selection: &Selection,
    expression: &Regex,
    forward: bool,
    extend: bool,
) -> Option<Selection> {
    let main = selection.primary();
    let found = if forward {
        let start = text.char_to_byte(main.to());
        let ahead = expression.find(text.regex_input_at_bytes(start..));
        ahead.or_else(|| expression.find(text.regex_input()))
    } else {
        let start = text.char_to_byte(main.from());
        let last = |range| expression.find_iter(range).last();
        last(text.regex_input_at_bytes(..start)).or_else(|| last(text.regex_input()))
    }?;
    let found = Range::new(
        text.byte_to_char(found.start()),
        text.byte_to_char(found.end()),
    );
    // An empty match is no place to go to.
    let found = Some(found).filter(|found| !found.is_empty())?;
    let found = found.with_direction(main.direction());
    Some(if extend {
        selection.clone().push(found)
    } else {
        selection.clone().replace(selection.primary_index(), found)
    })
}
