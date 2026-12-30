//! Rows that go to their new places together, and the light behind the open one.
//!
//! The list knows only where a row is in the end. How far each still is from there is kept here,
//! with its speed, so that the next change goes on from what is on the screen. While anything is
//! on its way, the list is drawn as [`super::stage`] says.

use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

use gpui::base::SelectionKey;
use gpui::component::IndexPath;
use gpui::{Pixels, SpringState, px};

use super::{Row, Rows};
use crate::motion::{LONG, SHORT, at_rest, sprung};

/// What comes from further away than this is simply there, unless the whole list is laid out anew.
const FAR: Pixels = px(200.);
/// When more than this leaves at once, or all of it, something else is listed.
const FEW: usize = 8;

/// Things on the way to their places since a moment.
struct Way<K> {
    began: Instant,
    off: HashMap<K, SpringState>,
}

impl<K: Eq + Hash> Way<K> {
    fn new(began: Instant, off: impl IntoIterator<Item = (K, SpringState)>) -> Self {
        Self {
            began,
            off: off.into_iter().collect(),
        }
    }

    fn off(&self, thing: &K, now: Instant) -> SpringState {
        self.off.get(thing).map_or_else(at_rest, |off| {
            sprung(*off, now.saturating_duration_since(self.began))
        })
    }

    fn is_over(&self, now: Instant) -> bool {
        self.off.is_empty() || now.saturating_duration_since(self.began) >= LONG
    }
}

impl<K: Eq + Hash> Default for Way<K> {
    fn default() -> Self {
        Self::new(Instant::now(), None)
    }
}

/// A row that is no longer listed, and where in the window it was.
struct Gone {
    row: Row,
    top: Pixels,
    since: Instant,
}

#[derive(Default)]
pub struct Glide {
    rows: Way<SelectionKey>,
    headings: Way<String>,
    /// From the open row, and not from the top.
    light: Way<()>,
    /// All rows together, when the headings go to their margin or leave it.
    across: Way<()>,
    fresh: HashMap<SelectionKey, Instant>,
    /// Rows whose mail was unread until then.
    read: HashMap<SelectionKey, Instant>,
    gone: Vec<Gone>,
    /// All rows together, after the list was scrolled to one of them.
    whole: Way<()>,
    follow: Option<Follow>,
    /// How far the list was scrolled when these were drawn for the first time.
    scrolled: Option<(Follow, Pixels)>,
}

/// What does not jump when the list is scrolled to the chosen row.
#[derive(Clone, Copy)]
pub(super) enum Follow {
    Light,
    All,
}

/// Where everything was on the screen, and how fast it moved.
#[derive(Default)]
pub(super) struct Before {
    rows: HashMap<SelectionKey, (Row, SpringState)>,
    headings: HashMap<String, SpringState>,
    light: Option<SpringState>,
    across: SpringState,
    far: Pixels,
}

impl Before {
    /// Everything goes to its new place, however far that is.
    pub(super) const fn all(mut self) -> Self {
        self.far = Pixels::MAX;
        self
    }
}

fn added(place: Pixels, off: SpringState) -> SpringState {
    SpringState {
        position: place.as_f32() + off.position,
        velocity: off.velocity,
    }
}

fn both(one: SpringState, other: SpringState) -> SpringState {
    SpringState {
        position: one.position + other.position,
        velocity: one.velocity + other.velocity,
    }
}

/// What is left of the way from `before` to `place`, if there is any and it is short enough.
fn left(before: SpringState, place: Pixels, far: Pixels) -> Option<SpringState> {
    let off = added(-place, before);
    (off.position.abs() >= 1. && off.position.abs() <= far.as_f32()).then_some(off)
}

fn progress(since: Instant, now: Instant, whole: Duration) -> f32 {
    let since = now.saturating_duration_since(since);
    (since.as_secs_f32() / whole.as_secs_f32()).min(1.)
}

impl Rows {
    /// Where a row is in the end, from the top of the first heading.
    pub(super) fn top(&self, index: IndexPath) -> Pixels {
        let above: usize = (0..index.section)
            .map(|section| self.section(section).len())
            .sum();
        let headings = if self.has_headings() {
            index.section + 1
        } else {
            0
        };
        self.shape.heading() * headings + self.shape.row() * (above + index.row)
    }

    /// The end of the last row.
    pub(super) fn height(&self) -> Pixels {
        let last = self.sections() - 1;
        self.top(IndexPath::new(self.section(last).len()).section(last))
    }

    /// How far a list of this height can be scrolled at most.
    pub(super) fn end(&self, height: Pixels) -> Pixels {
        (height - self.height()).min(px(0.))
    }

    pub(super) fn places(&self) -> impl Iterator<Item = IndexPath> {
        (0..self.sections()).flat_map(|section| {
            (0..self.section(section).len()).map(move |row| IndexPath::new(row).section(section))
        })
    }

    /// The rows in sight now and in a window more on both sides, from which others may come. What
    /// is drawn does not depend on how many are listed.
    pub(super) fn near(
        &self,
        offset: Pixels,
        height: Pixels,
        now: Instant,
    ) -> impl Iterator<Item = IndexPath> {
        let top = -offset - px(self.glide.whole.off(&(), now).position) - height;
        let row = self.shape.row();
        (0..self.sections()).flat_map(move |section| {
            let first = self.top(IndexPath::new(0).section(section));
            let count = self.section(section).len();
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "A place in a list, which is none when it is before the first."
            )]
            let place = |y: Pixels| (((y - first) / row).max(0.) as usize).min(count);
            (place(top)..place(top + height * 3. + row))
                .map(move |row| IndexPath::new(row).section(section))
        })
    }

    fn off(&self, index: IndexPath, now: Instant) -> SpringState {
        let whole = self.glide.whole.off(&(), now);
        self.row(index).map_or(whole, |row| {
            both(self.glide.rows.off(&row.key(), now), whole)
        })
    }

    fn heading_off(&self, name: &String, now: Instant) -> SpringState {
        let off = self.glide.headings.off(name, now);
        both(off, self.glide.whole.off(&(), now))
    }

    /// Where a row is now.
    pub(super) fn row_now(&self, index: IndexPath, now: Instant) -> Pixels {
        self.top(index) + px(self.off(index, now).position)
    }

    /// Where a heading is now.
    pub(super) fn heading_now(&self, section: usize, now: Instant) -> Option<Pixels> {
        let name = self.heading(section)?;
        let place = self.top(IndexPath::new(0).section(section)) - self.shape.heading();
        Some(place + px(self.heading_off(&name, now).position))
    }

    /// The list is going to be scrolled to one of its rows, all of which go there.
    pub(super) const fn follow_all(&mut self) {
        self.glide.follow = Some(Follow::All);
    }

    fn light(&self, now: Instant) -> Option<SpringState> {
        let index = self.place(self.open.as_ref()?)?;
        let row = added(self.top(index), self.off(index, now));
        Some(both(row, self.glide.light.off(&(), now)))
    }

    /// Where the light is now.
    pub(super) fn light_now(&self, now: Instant) -> Option<Pixels> {
        self.light(now).map(|light| px(light.position))
    }

    /// How far all rows are to the right of where they belong.
    pub(super) fn across_now(&self, now: Instant) -> Pixels {
        px(self.glide.across.off(&(), now).position)
    }

    /// Take down where everything is while the list is scrolled to `offset`.
    pub(super) fn before(&self, offset: Pixels, height: Pixels, now: Instant) -> Before {
        if self.searching {
            return Before::default();
        }
        let rows = self.near(offset, height, now).filter_map(|index| {
            let place = added(self.top(index) + offset, self.off(index, now));
            let row = self.row(index)?;
            Some((row.key(), (row.clone(), place)))
        });
        let headings = (0..self.sections()).filter_map(|section| {
            let name = self.heading(section)?;
            let place = self.top(IndexPath::new(0).section(section)) - self.shape.heading();
            let off = self.heading_off(&name, now);
            Some((name, added(place + offset, off)))
        });
        Before {
            rows: rows.collect(),
            headings: headings.collect(),
            light: self.light(now).map(|light| added(offset, light)),
            across: added(self.indent(), self.glide.across.off(&(), now)),
            far: if self.glide.rows.is_over(now) {
                FAR
            } else {
                height
            },
        }
    }

    /// Let everything go from where it was to where it is now.
    pub(super) fn go_from(&mut self, before: Before, offset: Pixels, height: Pixels, now: Instant) {
        let mut glide = std::mem::take(&mut self.glide);
        glide.whole = Way::default();
        if before.rows.is_empty() || self.searching {
            return;
        }
        glide.fresh.retain(|_, came| *came + LONG > now);
        glide.read.retain(|_, read| *read + LONG > now);
        glide.gone.retain(|gone| gone.since + SHORT > now);
        glide.rows = Way::new(now, None);
        let mut left_over = before.rows;
        let mut stayed = false;
        for index in self.near(offset, height, now) {
            let Some(row) = self.row(index) else {
                continue;
            };
            let key = row.key();
            if let Some((old, place)) = left_over.remove(&key) {
                stayed = true;
                if let Some(off) = left(place, self.top(index) + offset, before.far) {
                    glide.rows.off.insert(key.clone(), off);
                }
                if old.unread > 0 && row.unread == 0 {
                    glide.read.insert(key, now);
                }
            } else {
                glide.fresh.insert(key, now);
            }
        }
        let headings = (0..self.sections()).filter_map(|section| {
            let name = self.heading(section)?;
            let place = self.top(IndexPath::new(0).section(section)) - self.shape.heading();
            let off = left(*before.headings.get(&name)?, place + offset, before.far)?;
            Some((name, off))
        });
        glide.headings = Way::new(now, headings);
        let across = left(before.across, self.indent(), px(f32::MAX));
        glide.across = Way::new(now, across.map(|off| ((), off)));
        let far = before.far;
        let light = before.light;
        left_over.retain(|_, (_, place)| {
            place.position > -self.shape.row().as_f32() && place.position < height.as_f32()
        });
        if !left_over.is_empty() {
            // Some may only have gone out of sight.
            for section in 0..self.sections() {
                for row in self.section(section) {
                    left_over.remove(&row.key());
                }
            }
        }
        let mut gone: Vec<_> = left_over
            .into_iter()
            .map(|(_, (row, place))| Gone {
                row,
                top: px(place.position),
                since: now,
            })
            .collect();
        if stayed && gone.len() <= FEW {
            glide.gone.append(&mut gone);
        }
        self.glide = glide;
        self.glide.light = Way::default();
        self.light_from(light, offset, far, now);
    }

    /// Let the light go to the open row from where it was.
    fn light_from(
        &mut self,
        before: Option<SpringState>,
        offset: Pixels,
        far: Pixels,
        now: Instant,
    ) {
        let way = before.zip(self.light(now)).and_then(|(before, light)| {
            let mut off = left(before, px(light.position) + offset, far)?;
            off.velocity -= light.velocity;
            Some(((), off))
        });
        self.glide.light = Way::new(now, way);
    }

    /// This is the message that is being read now.
    pub fn light_up(&mut self, open: Option<&Row>, still: bool) {
        let is = |row: &Row| (row.id, row.conversation);
        if open.map(is) == self.open.as_ref().map(is) {
            return;
        }
        let now = Instant::now();
        let before = self.light(now).filter(|_| !still);
        self.glide.light = Way::default();
        self.open = open.cloned();
        self.light_from(before, px(0.), FAR, now);
        self.glide.follow.get_or_insert(Follow::Light);
    }

    /// Kit scrolls to the chosen row only while it draws the list. Whatever has just set out then
    /// goes on from where it was in the window, and not from where that has gone.
    pub(super) fn follow(&mut self, offset: Pixels, now: Instant) {
        let glide = &mut self.glide;
        if let Some((what, scrolled)) = glide.scrolled.take()
            && scrolled != offset
        {
            let off = (scrolled - offset).as_f32();
            let way = match what {
                Follow::Light => &mut glide.light,
                Follow::All => {
                    glide.whole = Way::new(now, Some(((), at_rest())));
                    &mut glide.whole
                }
            };
            if let Some(way) = way.off.get_mut(&()) {
                way.position += off;
            }
        }
        glide.scrolled = glide.follow.take().map(|what| (what, offset));
    }

    /// Whether another frame is needed.
    pub(super) fn is_gliding(&self, now: Instant) -> bool {
        let glide = &self.glide;
        !glide.rows.is_over(now)
            || !glide.headings.is_over(now)
            || !glide.light.is_over(now)
            || !glide.across.is_over(now)
            || !glide.whole.is_over(now)
            || glide.fresh.values().any(|came| *came + LONG > now)
            || glide.read.values().any(|read| *read + LONG > now)
            || glide.gone.iter().any(|gone| gone.since + SHORT > now)
    }

    /// Rows that are leaving, where they were in the window, and how far each has got.
    pub(super) fn leaving(&self, now: Instant) -> impl Iterator<Item = (&Row, Pixels, f32)> {
        self.glide
            .gone
            .iter()
            .map(move |gone| (&gone.row, gone.top, progress(gone.since, now, SHORT)))
            .filter(|(_, _, progress)| *progress < 1.)
    }

    /// How much of a row can be seen that was not there before. Others first make room for it.
    pub(super) fn presence(&self, row: &Row, now: Instant) -> f32 {
        let came = self.glide.fresh.get(&row.key());
        came.map_or(1., |came| progress(*came, now, LONG).powi(2))
    }

    /// How much is left of the dot beside unread mail. It melts away once the mail is read.
    pub(super) fn dot(&self, row: &Row, now: Instant) -> f32 {
        if row.unread > 0 {
            return 1.;
        }
        let read = self.glide.read.get(&row.key());
        read.map_or(0., |read| 1. - progress(*read, now, LONG))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Shape, tests::row};
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);
    const HEIGHT: Pixels = px(1000.);
    const ROW: f32 = 58.;

    fn listed(ids: &[i64]) -> Rows {
        Rows {
            items: ids.iter().map(|id| row("a", *id, None)).collect(),
            ..Rows::default()
        }
    }

    fn change(rows: &mut Rows, ids: &[i64], now: Instant) {
        let before = rows.before(px(0.), HEIGHT, now);
        rows.items = listed(ids).items;
        rows.go_from(before, px(0.), HEIGHT, now);
    }

    fn seen(rows: &Rows, id: i64, now: Instant) -> f32 {
        let index = rows.place(&row("a", id, None)).expect("a row");
        rows.row_now(index, now).as_f32()
    }

    #[test]
    fn rows_close_a_gap_from_where_they_were_and_then_rest() {
        let (mut rows, start) = (listed(&[1, 2, 3, 4]), Instant::now());
        change(&mut rows, &[1, 3, 4], start);
        assert!((seen(&rows, 1, start) - 0.).abs() < 0.1);
        assert!((seen(&rows, 3, start) - (ROW + ROW)).abs() < 0.1);
        assert!(seen(&rows, 3, start + FRAME * 4) < 2. * ROW);
        assert!(rows.is_gliding(start + FRAME * 3));
        assert!(!rows.is_gliding(start + LONG));
        assert!((seen(&rows, 3, start + LONG) - ROW).abs() < 0.1);
    }

    #[test]
    fn a_row_that_leaves_is_seen_to_go_and_then_forgotten() {
        let (mut rows, start) = (listed(&[1, 2, 3, 4]), Instant::now());
        change(&mut rows, &[1, 3, 4], start);
        let leaving = |rows: &Rows, now| -> Vec<_> {
            rows.leaving(now)
                .map(|(row, top, _)| (row.id, top.as_f32()))
                .collect()
        };
        assert_eq!(leaving(&rows, start), [(2, ROW)]);
        // The next one goes at once and does not wait for the first.
        let next = start + FRAME * 2;
        let third = seen(&rows, 3, next);
        change(&mut rows, &[1, 4], next);
        assert_eq!(leaving(&rows, next), [(2, ROW), (3, third)]);
        assert_eq!(leaving(&rows, next + SHORT), []);
        // A new list is not a list that all has left.
        change(&mut rows, &(20..40).collect::<Vec<_>>(), next + LONG);
        change(&mut rows, &[1], next + LONG);
        assert_eq!(leaving(&rows, next + LONG), []);
    }

    #[test]
    fn only_rows_around_the_window_take_part() {
        let ids: Vec<_> = (0..10_000).collect();
        let (mut rows, now) = (listed(&ids), Instant::now());
        let (offset, height) = (px(-ROW * 5000.), px(ROW * 10.));
        let near: Vec<_> = rows.near(offset, height, now).map(|at| at.row).collect();
        assert_eq!((near[0], near[near.len() - 1]), (4990, 5020));
        // One in sight is not gone when others that came before it push it far down.
        let before = rows.before(offset, height, now);
        let more: Vec<_> = (20_000..20_100).chain(ids).collect();
        rows.items = listed(&more).items;
        rows.go_from(before, offset, height, now);
        assert_eq!(rows.leaving(now).count(), 0);
        assert_eq!(rows.glide.rows.off.len(), 0);
    }

    #[test]
    fn all_rows_go_with_a_list_that_is_scrolled_to_one_of_them() {
        let (mut rows, now) = (listed(&(0..100).collect::<Vec<_>>()), Instant::now());
        rows.follow_all();
        rows.follow(px(0.), now);
        rows.follow(px(-100.), now);
        // In the window each is where it was, and from there it goes on.
        assert!((seen(&rows, 0, now) - 100.).abs() < 0.1);
        assert!(rows.is_gliding(now));
        assert!(seen(&rows, 0, now + LONG).abs() < 0.1);
    }

    #[test]
    fn a_second_change_goes_on_from_what_is_on_the_screen() {
        let (mut rows, start) = (listed(&[1, 2, 3, 4]), Instant::now());
        change(&mut rows, &[1, 3, 4], start);
        let next = start + FRAME * 3;
        let place = seen(&rows, 4, next);
        let speed = place - seen(&rows, 4, next + Duration::from_millis(1));
        change(&mut rows, &[3, 4], next);
        assert!((seen(&rows, 4, next) - place).abs() < 0.1);
        let after = place - seen(&rows, 4, next + Duration::from_millis(1));
        assert!(after >= speed * 0.9, "{after} after {speed}");
    }

    #[test]
    fn the_light_stays_when_the_next_row_comes_to_it() {
        let (mut rows, start) = (listed(&[1, 2, 3, 4]), Instant::now());
        rows.light_up(Some(&row("a", 2, None)), false);
        let before = rows.before(px(0.), HEIGHT, start);
        rows.light_up(Some(&row("a", 3, None)), false);
        rows.items = listed(&[1, 3, 4]).items;
        rows.go_from(before, px(0.), HEIGHT, start);
        for frame in 0..20 {
            let light = rows.light_now(start + FRAME * frame).expect("a light");
            assert!((light.as_f32() - ROW).abs() < 1., "{light:?}");
        }
    }

    #[test]
    fn what_comes_from_far_or_was_not_there_does_not_fly_in() {
        let (mut rows, start) = (listed(&[1, 2, 3, 4, 5, 6]), Instant::now());
        change(&mut rows, &[6, 1, 2, 7], start);
        assert!((seen(&rows, 6, start) - 0.).abs() < 0.1);
        assert!((seen(&rows, 7, start) - (ROW + ROW + ROW)).abs() < 0.1);
        let new = row("a", 7, None);
        assert!(rows.presence(&new, start) < 0.1);
        assert!((rows.presence(&new, start + LONG) - 1.).abs() < f32::EPSILON);
    }

    #[test]
    fn a_list_laid_out_anew_starts_from_the_old_places_of_all_its_rows() {
        let (mut rows, start) = (listed(&(1..=12).collect::<Vec<_>>()), Instant::now());
        rows.set_dates();
        rows.shape = Shape::Wide;
        let places = |rows: &Rows, now| -> Vec<_> {
            rows.places()
                .map(|index| rows.row_now(index, now))
                .collect()
        };
        let old = places(&rows, start);
        let before = rows.before(px(0.), HEIGHT, start).all();
        rows.shape = Shape::Two;
        let indent = Shape::Wide.indent();
        rows.go_from(before, px(0.), HEIGHT, start);
        assert_eq!(places(&rows, start), old);
        assert_eq!(rows.across_now(start), indent);
        assert_eq!(rows.heading_now(0, start), Some(px(0.)));
        // Reading marks the mail as read while they are still on their way.
        let next = start + FRAME * 2;
        let old = places(&rows, next);
        let before = rows.before(px(0.), HEIGHT, next);
        rows.go_from(before, px(0.), HEIGHT, next);
        assert_eq!(places(&rows, next), old);
        assert!(!rows.is_gliding(next + LONG));
    }
}
