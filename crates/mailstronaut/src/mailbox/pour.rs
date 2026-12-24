//! The list poured into columns, as text is in a newspaper.
//!
//! A column has a heading and as many slots as fit below it. A slot is a conversation, or the
//! heading of a section that starts further down. Only the columns in sight are worked out, from
//! the conversation at the top of the first one, so it does not matter how long the list is.

use gpui::component::IndexPath;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Slot {
    Heading(usize),
    Row(IndexPath),
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Column {
    /// What its heading names.
    pub section: usize,
    /// Its first conversation, counted from the start of the list.
    pub start: usize,
    pub slots: Vec<Slot>,
    /// The conversation the next column begins with.
    pub end: usize,
}

/// The sections of a list and how much of it a column holds.
pub(super) struct Pour {
    /// Where each section ends, counted in conversations.
    ends: Vec<usize>,
    slots: usize,
}

impl Pour {
    pub fn new(sections: impl IntoIterator<Item = usize>, slots: usize) -> Self {
        let ends = sections
            .into_iter()
            .scan(0, |end, rows| {
                *end += rows;
                Some(*end)
            })
            .collect();
        Self {
            ends,
            slots: slots.max(1),
        }
    }

    pub fn rows(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }

    fn start_of(&self, section: usize) -> usize {
        section.checked_sub(1).map_or(0, |before| self.ends[before])
    }

    pub fn number(&self, place: IndexPath) -> Option<usize> {
        let end = *self.ends.get(place.section)?;
        Some(self.start_of(place.section) + place.row).filter(|row| *row < end)
    }

    pub fn place(&self, row: usize) -> Option<IndexPath> {
        let section = self.ends.partition_point(|end| *end <= row);
        (section < self.ends.len())
            .then(|| IndexPath::new(row - self.start_of(section)).section(section))
    }

    /// The column that begins with this conversation. A section starts in what is left of a
    /// column only with two of its conversations, or all it has: a heading alone at the bottom
    /// would say nothing.
    pub fn column(&self, start: usize) -> Option<Column> {
        let first = self.place(start)?;
        let mut slots = Vec::with_capacity(self.slots);
        let mut end = start;
        while let Some(place) = self.place(end) {
            let left = self.slots - slots.len();
            let rows = self.ends[place.section] - end;
            if end > start {
                if left < 1 + rows.min(2) {
                    break;
                }
                slots.push(Slot::Heading(place.section));
            }
            let rows = rows.min(self.slots - slots.len());
            slots.extend((0..rows).map(|row| Slot::Row(place.row(place.row + row))));
            end += rows;
            if slots.len() == self.slots {
                break;
            }
        }
        Some(Column {
            section: first.section,
            start,
            slots,
            end,
        })
    }

    pub fn columns(&self, top: usize, count: usize) -> Vec<Column> {
        let mut next = top;
        std::iter::from_fn(|| {
            let column = self.column(next)?;
            next = column.end;
            Some(column)
        })
        .take(count)
        .collect()
    }

    /// Where the column before this conversation begins. It leaves none out.
    pub fn before(&self, row: usize) -> usize {
        (row.saturating_sub(self.slots)..row)
            .find(|start| self.column(*start).is_some_and(|column| column.end >= row))
            .unwrap_or(0)
    }

    /// The furthest one can go: from here on the columns show the end of the list.
    pub fn last_top(&self, count: usize) -> usize {
        (0..count).fold(self.rows(), |row, _| self.before(row))
    }

    /// The nearest place to `top` from where the columns show this conversation.
    pub fn reveal(&self, mut top: usize, count: usize, row: usize) -> usize {
        while row < top {
            top = self.before(top);
        }
        while let columns = self.columns(top, count)
            && let (Some(first), Some(last)) = (columns.first(), columns.last())
            && last.end <= row
        {
            top = first.end;
        }
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn row(section: usize, row: usize) -> Slot {
        Slot::Row(IndexPath {
            section,
            row,
            column: 0,
        })
    }

    #[test]
    fn a_section_starts_below_another_only_with_something_under_its_heading() {
        // Four that need attention, one from today, twenty from yesterday.
        let pour = Pour::new([4, 1, 20], 8);
        let columns = pour.columns(0, 4);
        assert_eq!(
            columns[0].slots,
            [
                row(0, 0),
                row(0, 1),
                row(0, 2),
                row(0, 3),
                Slot::Heading(1),
                row(1, 0)
            ],
            "two slots are too few for Yesterday"
        );
        assert_eq!((columns[1].section, columns[1].start), (2, 5));
        assert_eq!(columns[1].slots.len(), 8);
        assert_eq!((columns[2].section, columns[2].start), (2, 13));
        assert_eq!(columns.len(), 4);
        assert_eq!(columns[3].end, pour.rows());
    }

    #[test]
    fn going_back_leaves_no_conversation_out_and_ends_at_the_start() {
        let pour = Pour::new([3, 1, 7, 40, 2], 6);
        for top in 1..pour.rows() {
            let before = pour.before(top);
            assert!(before < top);
            assert!(pour.column(before).is_some_and(|column| column.end >= top));
        }
        assert_eq!(pour.before(0), 0);
        let last = pour.last_top(3);
        let end = pour.columns(last, 3).last().map(|column| column.end);
        assert_eq!(end, Some(pour.rows()));
        assert_eq!(Pour::new([2], 6).last_top(3), 0);
    }

    #[test]
    fn a_chosen_conversation_is_brought_into_sight_and_nothing_moves_otherwise() {
        let pour = Pour::new([100_000], 5);
        assert_eq!(pour.reveal(10, 4, 29), 10);
        assert_eq!(pour.reveal(10, 4, 30), 15);
        assert_eq!(pour.reveal(10, 4, 9), 5);
        let place = pour.place(99_999).expect("the last one");
        assert_eq!(pour.number(place), Some(99_999));
        assert_eq!(pour.place(100_000), None);
    }
}
