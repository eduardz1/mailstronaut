//! Typing: where it begins, what is selected after it, and doing the same again.

use helix_core::{Range, Rope, Selection, SmallVec, Transaction, line_ending::line_end_char_index};

use super::{Command, Helix, Step, change, page::Page, select};
use crate::{
    Mode,
    typing::{Typed, typed},
};

/// What was selected before typing began.
pub(super) struct Session {
    command: Command,
    times: usize,
    text: Rope,
    /// The cursors, in the order of the text.
    places: Vec<usize>,
    /// What stays selected, and whether the typing is behind it. Only where it began at a selection.
    around: Option<(Selection, bool)>,
}

/// Typing.
impl Helix {
    /// Go where typing begins.
    pub(super) fn begin(&mut self, command: Command, page: &Page, times: usize) -> Step {
        if command == Command::ChangeSelection {
            self.yank(page);
        }
        let (step, around) = Self::opening(command, page, times);
        let change = step.change.unwrap_or_else(|| Transaction::new(&page.rope));
        let selection = step.selection.or_else(|| change.selection().cloned());
        let selection = selection.unwrap_or_else(|| page.selection.clone().map(change.changes()));
        let mut text = page.rope.clone();
        change.apply(&mut text);
        self.mode = Mode::Insert;
        self.session = Some(Session {
            command,
            times,
            text,
            places: selection.iter().map(|range| range.head).collect(),
            around,
        });
        Step {
            change: Some(change),
            selection: Some(selection),
            then: None,
        }
    }

    fn opening(command: Command, page: &Page, times: usize) -> (Step, Option<(Selection, bool)>) {
        let (rope, selection) = (&page.rope, &page.selection);
        let text = rope.slice(..);
        let points = |place: &dyn Fn(Range) -> usize| {
            let points = selection.iter().map(|range| Range::point(place(*range)));
            Step::from(Selection::new(points.collect(), selection.primary_index()))
        };
        let step = match command {
            Command::InsertMode => {
                let around = Some((selection.clone(), false));
                return (points(&|range| range.from()), around);
            }
            Command::AppendMode => {
                let around = Some((selection.clone(), true));
                return (points(&|range| range.to()), around);
            }
            Command::InsertAtLineStart => {
                let first = Command::GotoFirstNonwhitespace;
                points(&|range| {
                    let start = text.line_to_char(range.cursor_line(text));
                    let first = select::moved(first, text, range, None, false);
                    first.map_or(start, |range| range.cursor(text))
                })
            }
            Command::InsertAtLineEnd => {
                points(&|range| line_end_char_index(&text, range.cursor_line(text)))
            }
            Command::OpenBelow | Command::OpenAbove => {
                let below = command == Command::OpenBelow;
                change::opened(rope, selection, times, below).into()
            }
            _ => {
                // Whole lines leave an empty one to type in.
                let lines = selection.iter().all(|range| {
                    let end = range.to();
                    end > range.from()
                        && text.char(end - 1) == '\n'
                        && text.line_to_char(text.char_to_line(range.from())) == range.from()
                        && range.slice(text).len_lines() > 1
                });
                let gone = Transaction::change_by_selection(rope, selection, |range| {
                    let end = range.to() - usize::from(lines);
                    (range.from(), end, None)
                });
                let points = selection.iter().map(|range| Range::point(range.from()));
                let points = Selection::new(points.collect(), selection.primary_index());
                let points = points.map(gone.changes());
                gone.with_selection(points).into()
            }
        };
        (step, None)
    }

    /// Stop typing or selecting.
    pub(super) fn rest(&mut self, page: &Page) -> Step {
        let was = std::mem::take(&mut self.mode);
        let Some(session) = self.session.take().filter(|_| was == Mode::Insert) else {
            return Step::default();
        };
        let typed = session.typed(page);
        let kept = typed.as_ref().and_then(|typed| session.kept(typed, page));
        if let Some(typed) = typed {
            self.again = Some((session.command, session.times, typed));
        }
        kept.unwrap_or_else(|| page.selection.clone()).into()
    }

    /// Begin as the last time, type the same and stop.
    pub(super) fn repeat(&mut self, page: &Page) -> Step {
        let Some((command, times, typed)) = self.again.clone() else {
            return Step::default();
        };
        let begun = self.begin(command, page, times);
        self.mode = Mode::Normal;
        let session = self.session.take();
        let (Some(first), Some(session)) = (begun.change, session) else {
            return Step::default();
        };
        let points = session.places.iter().map(|place| Range::point(*place));
        let points = Selection::new(points.collect(), 0);
        let all = session.text.len_chars();
        // Cursors that are close to each other cannot delete the same letter twice.
        let mut last = 0;
        let typing = Transaction::change_by_selection(&session.text, &points, |range| {
            let place = range.head;
            let from = place.saturating_sub(typed.before).max(last);
            last = (place + typed.after).min(all).max(from);
            (from, last, Some(typed.text.as_str().into()))
        });
        let (mut added, mut gone) = (0, 0);
        let ends = typing.changes_iter().map(|(from, to, text)| {
            added += text.map_or(0, |text| text.chars().count());
            let end = from + added - gone;
            gone += to - from;
            Range::point(end)
        });
        let ends: SmallVec<[Range; 1]> = ends.collect();
        let mut rope = session.text.clone();
        typing.apply(&mut rope);
        let selection = if ends.is_empty() {
            points
        } else {
            let main = page.selection.primary_index().min(ends.len() - 1);
            Selection::new(ends, main)
        };
        let after = Page { rope, selection };
        let kept = session.kept(&typed, &after).unwrap_or(after.selection);
        Step {
            change: Some(first.compose(typing)),
            selection: Some(kept),
            then: None,
        }
    }
}

impl Session {
    /// What was typed at each cursor.
    fn typed(&self, page: &Page) -> Option<Typed> {
        let places: Vec<_> = self
            .places
            .iter()
            .map(|place| self.text.char_to_byte(*place))
            .collect();
        let end = page.rope.char_to_byte(page.selection.iter().next()?.head);
        typed(&self.text.to_string(), &page.rope.to_string(), &places, end)
    }

    /// The selections that typing began at, where they are now.
    fn kept(&self, typed: &Typed, page: &Page) -> Option<Selection> {
        let (around, behind) = self.around.as_ref()?;
        let length = typed.text.chars().count();
        let all = self.text.len_chars() + length * around.len();
        if typed.before + typed.after > 0 || page.rope.len_chars() != all {
            return None;
        }
        let ranges = around.iter().enumerate().map(|(before, range)| {
            let more = before * length;
            if *behind {
                Range::new(range.from() + more, range.to() + more + length)
            } else {
                Range::new(range.to() + more + length, range.from() + more + length)
            }
        });
        Some(Selection::new(ranges.collect(), around.primary_index()))
    }
}
