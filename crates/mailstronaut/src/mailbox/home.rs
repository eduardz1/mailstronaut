//! Where the list goes back to.
//!
//! An open message can leave the list little room, which is then scrolled to keep the row of that
//! message in sight. The user has not asked for that, so once there is room again the list shows
//! what it did before, unless it was scrolled by hand meanwhile.

use std::collections::HashMap;

use gpui::component::list::ListState;
use gpui::{Pixels, px};

use super::{Row, Rows};

/// Where the list is now, as it was not the user who scrolled it there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Now {
    /// Kit scrolls while it draws the list, which it has yet to do.
    Unknown,
    Drawing,
    At(Pixels),
}

pub struct Home {
    /// The first row in sight and how much of it was not. None is the beginning of the list.
    first: Option<(Row, Pixels)>,
    now: Now,
}

/// The list is about to be scrolled to a message that is opened in the place of another. For the
/// first one, [`super::reshape`] sees to this.
pub fn follow_open(list: &mut ListState<Rows>) {
    let offset = list.scroll_handle().offset().y;
    let rows = list.delegate_mut();
    if rows.opened.is_some() {
        rows.leave_home(offset);
    }
}

impl Rows {
    /// Whether the list is where it was put, and not where the user scrolled it.
    pub(super) fn is_away(&self, offset: Pixels) -> bool {
        self.home.as_ref().is_some_and(|home| match home.now {
            Now::At(at) => (at - offset).abs() < px(1.),
            Now::Unknown | Now::Drawing => true,
        })
    }

    /// The list is about to be scrolled for the sake of the open row.
    pub(super) fn leave_home(&mut self, offset: Pixels) {
        let first = if self.is_away(offset) {
            self.home.take().and_then(|home| home.first)
        } else {
            self.anchor(offset)
        };
        let now = Now::Unknown;
        self.home = Some(Home { first, now });
    }

    /// How far the list is scrolled at home, if it is away and home is still listed.
    pub(super) fn way_home(&self, offset: Pixels) -> Option<Pixels> {
        let home = self.home.as_ref().filter(|_| self.is_away(offset))?;
        home.first.clone().map_or(Some(px(0.)), |first| {
            self.anchored_offset(first, &HashMap::new())
        })
    }

    /// Called before each time the list is drawn. Whether that has to happen once more.
    pub(super) fn note_offset(&mut self, offset: Pixels) -> bool {
        let Some(home) = &mut self.home else {
            return false;
        };
        home.now = match home.now {
            Now::Unknown => Now::Drawing,
            Now::Drawing => Now::At(offset),
            at @ Now::At(_) => at,
        };
        home.now == Now::Drawing
    }

    /// Other mail is listed, for which the list was scrolled from one place to the other.
    pub(super) fn move_home(&mut self, from: Pixels, to: Pixels, aliases: &HashMap<i64, i64>) {
        if !self.is_away(from) {
            self.home = None;
        }
        if let Some(home) = &mut self.home {
            home.first = home
                .first
                .take()
                .map(|(row, hidden)| (row.resolve_merge(aliases), hidden));
            if let Now::At(at) = &mut home.now {
                *at = to;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Shape, tests::row};
    use super::*;

    fn listed() -> Rows {
        Rows {
            items: (0..40).map(|id| row("a", id, None)).collect(),
            ..Rows::default()
        }
    }

    /// The list is scrolled to `offset` for the open row, and drawn.
    fn put(rows: &mut Rows, from: Pixels, offset: Pixels) {
        rows.leave_home(from);
        assert!(rows.note_offset(from));
        assert!(!rows.note_offset(offset));
    }

    #[test]
    fn a_list_goes_back_to_its_beginning_through_any_number_of_places() {
        let mut rows = listed();
        put(&mut rows, px(0.), px(-200.));
        rows.shape = Shape::Wide;
        put(&mut rows, px(-200.), px(-90.));
        assert_eq!(rows.way_home(px(-90.)), Some(px(0.)));
    }

    #[test]
    fn a_list_goes_back_to_the_row_it_began_with() {
        let mut rows = listed();
        let from = -Shape::Two.row() * 3. - px(20.);
        put(&mut rows, from, px(-700.));
        rows.shape = Shape::Wide;
        let wide = -Shape::Wide.row() * 3. - px(20.);
        assert_eq!(rows.way_home(px(-700.)), Some(wide));
        rows.shape = Shape::Two;
        assert_eq!(rows.way_home(px(-700.)), Some(from));
        rows.items.retain(|row| row.id != 3);
        assert_eq!(rows.way_home(px(-700.)), None, "that row has gone");
    }

    #[test]
    fn a_list_scrolled_by_hand_stays_where_it_is() {
        let mut rows = listed();
        put(&mut rows, px(0.), px(-200.));
        assert_eq!(rows.way_home(px(-260.)), None);
        put(&mut rows, px(-290.), px(-400.));
        assert_eq!(rows.way_home(px(-400.)), Some(px(-290.)));
    }

    #[test]
    fn new_mail_does_not_make_the_list_forget() {
        let mut rows = listed();
        put(&mut rows, px(0.), px(-200.));
        rows.move_home(px(-200.), px(-258.), &HashMap::new());
        assert_eq!(rows.way_home(px(-258.)), Some(px(0.)));
        rows.move_home(px(-300.), px(-358.), &HashMap::new());
        assert_eq!(rows.way_home(px(-358.)), None, "scrolled by hand before");
    }
}
