//! Editing text as in Helix or Vim.
//!
//! The text field of GPUI Kit has the text and its selections, and takes what is typed. Here is
//! what a key means outside of typing: Helix and Vim are asked for it, with what the field has,
//! and answer with changes to it. Nothing here knows of the window.

pub mod helix;
mod typing;
pub mod vim;

use std::ops::Range;

use helix_core::unicode::segmentation::UnicodeSegmentation as _;

/// How far one step goes in: as far as a list within a list.
const STEP: &str = "    ";

/// What is selected: ranges of bytes, and whether the cursor is at the start of one. The main one
/// is first, the others follow as they are in the text.
pub type Selections = Vec<(Range<usize>, bool)>;

/// The selections as the text field keeps them: it makes one of those that touch.
fn merged(selections: &Selections) -> Selections {
    let mut parts: Vec<_> = selections.iter().enumerate().collect();
    parts.sort_by_key(|(_, (range, _))| range.start);
    let mut main = 0;
    let mut merged = Selections::new();
    for (place, (range, reversed)) in parts {
        if let Some((last, _)) = merged
            .last_mut()
            .filter(|(last, _)| range.start <= last.end)
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push((range.clone(), *reversed));
        }
        if place == 0 {
            main = merged.len() - 1;
            merged[main].1 = *reversed;
        }
    }
    if let Some(all) = merged.get_mut(..=main) {
        all.rotate_right(1);
    }
    merged
}

/// The letter the cursor is on where keys are commands: the last one of what is selected, or the
/// first one where the cursor is at the start.
#[must_use]
pub fn under_cursor(text: &str, range: &Range<usize>, reversed: bool) -> Range<usize> {
    if !range.is_empty() && !reversed {
        let before = text.get(..range.end).unwrap_or_default();
        let last = before.graphemes(true).next_back().map_or(0, str::len);
        return range.end - last..range.end;
    }
    let after = text.get(range.start..).unwrap_or_default();
    let next = after.graphemes(true).next().map_or(0, str::len);
    range.start..range.start + next
}

/// A line so many steps further out, as far as it goes in.
fn outwards(line: &str, times: usize) -> &str {
    let mut line = line;
    for _ in 0..times {
        let spaces = line.bytes().take_while(|letter| *letter == b' ').count();
        let out = if line.starts_with('\t') {
            1
        } else {
            spaces.min(STEP.len())
        };
        if out == 0 {
            break;
        }
        line = &line[out..];
    }
    line
}

/// What typing does.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    /// Keys are commands.
    #[default]
    Normal,
    /// Keys are commands, and those that move extend the selection.
    Select,
    /// Keys are text. The field takes them by itself.
    Insert,
    /// Keys are text that goes over what is there.
    Replace,
}

/// What becomes of the text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Edit {
    /// What replaces what, as ranges of the text before, first to last and apart from each other.
    pub changes: Vec<(Range<usize>, String)>,
    /// What is selected afterwards.
    pub selections: Selections,
}

/// What a word or an expression is asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Question {
    /// Where to go.
    Search,
    /// Where to go, backwards.
    SearchBack,
    /// What to select within the selection.
    Select,
    /// Where to split the selection.
    Split,
    /// Which selections to keep.
    Keep,
    /// Which selections to drop.
    Remove,
}

/// What is left to the text field, after the edit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Then {
    /// Undo so many steps.
    Undo(usize),
    /// Do so many steps again.
    Redo(usize),
    /// Move down so many lines as they are on the screen, or up.
    Lines(isize),
    /// Move by so many halves of what is in sight, down or up.
    HalfPage(isize),
    /// Ask for a word or an expression, show what it would do, and bring the answer.
    Ask(Question),
}

/// What comes of a key.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Outcome {
    /// What the text field is to have, if that changes.
    pub edit: Option<Edit>,
    /// What to put into the clipboard.
    pub copied: Option<String>,
    /// What else is to happen.
    pub then: Option<Then>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selections_that_touch_are_one() {
        let main_in_the_middle = vec![(2..4, true), (0..2, false), (4..4, false), (6..7, false)];
        assert_eq!(merged(&main_in_the_middle), [(0..4, true), (6..7, false)]);
        let apart = vec![(6..6, false), (0..0, false), (1..1, false)];
        assert_eq!(merged(&apart), apart);
        let last = vec![(9..9, false), (0..2, false), (4..5, true)];
        assert_eq!(merged(&last), last);
    }

    #[test]
    fn the_cursor_is_on_what_one_sees_as_a_letter() {
        let text = "e\u{301}👩‍🚀";
        assert_eq!(under_cursor(text, &(0..0), false), 0..3);
        assert_eq!(under_cursor(text, &(0..text.len()), false), 3..text.len());
        assert_eq!(under_cursor(text, &(0..text.len()), true), 0..3);
        assert_eq!(under_cursor("", &(0..0), false), 0..0);
    }

    #[test]
    fn a_line_goes_out_by_spaces_or_tabs() {
        assert_eq!(outwards("      one", 1), "  one");
        assert_eq!(outwards("\t\tone", 1), "\tone");
        assert_eq!(outwards("\t  one", 9), "one");
    }
}
