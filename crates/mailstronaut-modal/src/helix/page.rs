//! Between the text field and Helix: one counts in bytes and the other in characters.

use helix_core::{Range, Rope, Selection, SmallVec, Transaction};

use crate::{Edit, Mode, Selections};

/// The text and what is selected, as Helix has them: in characters, and in the order of the text.
pub(super) struct Page {
    pub(super) rope: Rope,
    pub(super) selection: Selection,
}

impl Page {
    pub(super) fn read(text: &str, selections: &Selections, typing: bool) -> Self {
        let rope = Rope::from_str(text);
        let place = |byte: usize| rope.byte_to_char(byte.min(rope.len_bytes()));
        let ranges: SmallVec<[Range; 1]> = selections
            .iter()
            .map(|(range, reversed)| {
                let (start, end) = (place(range.start), place(range.end));
                if *reversed {
                    Range::new(end, start)
                } else {
                    Range::new(start, end)
                }
            })
            .collect();
        let mut selection = if ranges.is_empty() {
            Selection::point(0)
        } else {
            Selection::new(ranges, 0)
        };
        if !typing {
            selection = selection.ensure_invariants(rope.slice(..));
        }
        Self { rope, selection }
    }

    /// The change with what is selected after it, and the text after it.
    pub(super) fn edit(
        &self,
        change: &Transaction,
        selection: &Selection,
        mode: Mode,
    ) -> (Edit, Rope) {
        let byte = |place| self.rope.char_to_byte(place);
        let changes = change.changes_iter();
        let changes = changes.map(|(from, to, text)| {
            let text = text.map_or_else(String::new, |text| text.to_string());
            (byte(from)..byte(to), text)
        });
        let mut after = self.rope.clone();
        change.apply(&mut after);
        let edit = Edit {
            changes: changes.collect(),
            selections: written(&after, selection, mode),
        };
        (edit, after)
    }
}

/// The selections as the text field has them. A cursor alone is a place there: the field moves it
/// from line to line without forgetting the column it came from.
pub(super) fn written(rope: &Rope, selection: &Selection, mode: Mode) -> Selections {
    let text = rope.slice(..);
    let byte = |place| rope.char_to_byte(place);
    let one = |range: &Range| match mode {
        Mode::Insert | Mode::Replace => (byte(range.head)..byte(range.head), false),
        Mode::Normal if range.is_single_grapheme(text) => {
            (byte(range.from())..byte(range.from()), false)
        }
        _ => (
            byte(range.from())..byte(range.to()),
            range.head < range.anchor,
        ),
    };
    let main = selection.primary_index();
    let others = selection.iter().enumerate();
    let others = others.filter(|(place, _)| *place != main);
    std::iter::once(one(&selection.primary()))
        .chain(others.map(|(_, range)| one(range)))
        .collect()
}
