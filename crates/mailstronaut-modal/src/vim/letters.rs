//! Letters that are several characters, such as an emoji with its colour. `modalkit` knows only
//! characters and would take such a letter apart, so it gets another character for each of them.

use std::cell::RefCell;

use helix_core::unicode::segmentation::UnicodeSegmentation as _;

use crate::{Edit, Selections};

/// Characters that no text has, one for each of the letters that were met.
const OTHERS: std::ops::RangeInclusive<char> = '\u{f0000}'..='\u{ffffd}';

#[derive(Default)]
pub(super) struct Letters(RefCell<Vec<String>>);

impl Letters {
    /// The text with a character for each letter.
    pub(super) fn hide(&self, text: &str) -> String {
        if text.is_ascii() {
            return text.to_owned();
        }
        let mut known = self.0.borrow_mut();
        let mut hidden = String::with_capacity(text.len());
        for letter in text.graphemes(true) {
            let mut characters = letter.chars();
            let first = characters.next();
            if characters.next().is_none() && first.is_none_or(|first| !OTHERS.contains(&first)) {
                hidden.push_str(letter);
                continue;
            }
            let place = known.iter().position(|known| known == letter);
            let place = place.unwrap_or_else(|| {
                known.push(letter.to_owned());
                known.len() - 1
            });
            match OTHERS.clone().nth(place) {
                Some(other) => hidden.push(other),
                None => hidden.push_str(letter),
            }
        }
        hidden
    }

    /// The text as it was.
    pub(super) fn show(&self, hidden: &str) -> String {
        let known = self.0.borrow();
        let mut text = String::with_capacity(hidden.len());
        for character in hidden.chars() {
            let place = u32::from(character).checked_sub(u32::from(*OTHERS.start()));
            let place = place.and_then(|place| usize::try_from(place).ok());
            match place.and_then(|place| known.get(place)) {
                Some(letter) => text.push_str(letter),
                None => text.push(character),
            }
        }
        text
    }

    pub(super) fn hide_places(&self, text: &str, selections: &Selections) -> Selections {
        let place = |at| self.hide(text.get(..at).unwrap_or(text)).len();
        places(selections, place)
    }

    /// The edit of a hidden text, for the text as it was.
    pub(super) fn show_edit(&self, hidden: &str, edit: Edit) -> Edit {
        let mut after = hidden.to_owned();
        for (range, text) in edit.changes.iter().rev() {
            after.replace_range(range.clone(), text);
        }
        let place = |hidden: &str, at: usize| self.show(&hidden[..at]).len();
        let changes = edit.changes.into_iter().map(|(range, text)| {
            let range = place(hidden, range.start)..place(hidden, range.end);
            (range, self.show(&text))
        });
        Edit {
            changes: changes.collect(),
            selections: places(&edit.selections, |at| place(&after, at)),
        }
    }
}

fn places(selections: &Selections, place: impl Fn(usize) -> usize) -> Selections {
    let one = |(range, reversed): &(std::ops::Range<usize>, bool)| {
        (place(range.start)..place(range.end), *reversed)
    };
    selections.iter().map(one).collect()
}
