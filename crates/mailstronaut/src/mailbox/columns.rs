//! The list as wide as it is given: one column of it scrolls down, and where several fit they
//! stand side by side and turn like pages, a column at a time.
//!
//! `ListState` keeps the rows, the selection and the focus in both, so everything that asks the
//! list something gets the same answer.

mod bar;

use std::collections::HashSet;

use gpui::base::{
    SelectionKey,
    actions::{
        Confirm, ExtendSelectionDown, ExtendSelectionUp, SelectDown, SelectLeft, SelectRight,
        SelectUp,
    },
};
use gpui::component::{
    ActiveTheme as _, IndexPath,
    input::SelectAll,
    list::{List, ListDelegate as _, ListState},
    scroll::Scrollbar,
};
use gpui::{
    AnyElement, Bounds, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Role, ScrollStrategy, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, prelude::FluentBuilder as _, px,
};

use bar::{Bar, Travel};

use super::{
    Row, Rows, SECTION_HEIGHT,
    pour::{Column, Pour, Slot},
};
use crate::workspace::Panes;

/// A subject still says something in a column of this width.
pub const COLUMN: Pixels = px(340.);

/// Below the last row.
const FOOT: Pixels = px(8.);

/// How far one scrolls for the next column: a notch of a wheel.
const TURN: Pixels = px(120.);

/// What was drawn last, which keys and the wheel go on from.
struct Drawn {
    pour: Pour,
    count: usize,
    columns: Vec<Column>,
}

impl Drawn {
    fn top(&self) -> usize {
        self.columns.first().map_or(0, |column| column.start)
    }

    fn end(&self) -> usize {
        self.columns.last().map_or(0, |column| column.end)
    }
}

pub struct Columns {
    list: Entity<ListState<Rows>>,
    /// The conversation the first column begins with, and where it was. `None` stays at the
    /// start, where new mail arrives.
    top: Option<(Row, usize)>,
    /// The highlighted conversation is kept in sight until one scrolls away from it.
    follows: bool,
    lead: Option<SelectionKey>,
    drawn: Option<Drawn>,
    scrolled: Pixels,
    bar: Bar,
    /// An open message stands to the right of the last column.
    pub beside_message: bool,
}

impl Columns {
    pub fn new(list: Entity<ListState<Rows>>, cx: &mut Context<Self>) -> Self {
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        Self {
            list,
            top: None,
            follows: false,
            lead: None,
            drawn: None,
            scrolled: px(0.),
            bar: Bar::default(),
            beside_message: false,
        }
    }

    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.top = None;
        self.follows = false;
        cx.notify();
    }

    /// How many columns stand side by side, which is one while there is nothing to show.
    fn count(&self, width: Pixels, cx: &Context<Self>) -> usize {
        let rows = self.list.read(cx).delegate();
        // Half a point is lost to the lines between the panes.
        let count = ((width + px(2.)) / COLUMN).floor().max(1.);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "A window holds a handful of columns."
        )]
        if rows.lengths().all(|rows| rows == 0) {
            1
        } else {
            count as usize
        }
    }

    fn draw(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = bounds.size;
        let compact = Panes::of(window).short;
        self.list
            .update(cx, |list, _| super::set_compact(list, compact));
        let lead = self.lead(cx);
        let key = lead.and_then(|place| self.list.read(cx).delegate().row(place).map(Row::key));
        if key != self.lead {
            self.follows = key.is_some();
            self.lead = key;
        }
        let count = self.count(size.width, cx);
        if count == 1 {
            self.leave_columns(window, cx);
            return List::new(&self.list).size_full().into_any_element();
        }
        if self.drawn.is_none() && !self.follows {
            let list = self.list.read(cx);
            let seen = list.delegate().anchor(list.scroll_handle().offset().y);
            self.top = seen.map(|(row, _)| (row, 0));
        }
        let least = self.list.read(cx).delegate().row_height();
        let room = (size.height - SECTION_HEIGHT - FOOT).max(least);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "A window holds some dozens of rows."
        )]
        let slots = (room / least).floor() as usize;
        // Rows share what is left over, so that none is cut off.
        let height = (room / f32::from(u16::try_from(slots).unwrap_or(u16::MAX))).min(least * 1.4);
        let pour = Pour::new(self.list.read(cx).delegate().lengths(), slots);
        let last_top = pour.last_top(count);
        if let Some(wanted) = self.bar.0.take().wanted {
            self.follows = false;
            self.top = self.anchor(&pour, wanted, cx);
        }
        let mut top = self.top(&pour, cx).min(last_top);
        if self.follows
            && let Some(lead) = lead.and_then(|lead| pour.number(lead))
        {
            top = pour.reveal(top, count, lead);
        }
        self.bar.0.set(Travel {
            bounds,
            rows: pour.rows(),
            top,
            last_top,
            wanted: None,
        });
        let columns = pour.columns(top, count);
        let drawn = Drawn {
            pour,
            count,
            columns,
        };
        if drawn.pour.rows() < drawn.end() + count * slots {
            self.list.update(cx, |list, cx| {
                if list.delegate().has_more(cx) {
                    list.delegate_mut().load_more(window, cx);
                }
            });
        }
        let page = self.page(&drawn, height, window, cx);
        self.drawn = Some(drawn);
        page
    }

    /// Go on in one column where the several were.
    fn leave_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drawn) = self.drawn.take() else {
            return;
        };
        let lead = self.lead(cx).filter(|_| self.follows);
        if let Some(place) = lead.or_else(|| drawn.pour.place(drawn.top())) {
            let strategy = if lead.is_some() {
                ScrollStrategy::Center
            } else {
                ScrollStrategy::Top
            };
            self.list.update(cx, |list, cx| {
                list.scroll_to_item(place, strategy, window, cx);
            });
        }
    }

    fn lead(&self, cx: &Context<Self>) -> Option<IndexPath> {
        self.list.read(cx).selected_index()
    }

    /// Where the first column begins now. Mail that arrived or left above it does not matter.
    fn top(&mut self, pour: &Pour, cx: &Context<Self>) -> usize {
        let Some((row, number)) = &mut self.top else {
            return 0;
        };
        let rows = self.list.read(cx).delegate();
        let still = pour
            .place(*number)
            .and_then(|place| rows.row(place))
            .is_some_and(|other| other.same_group(row));
        if !still && let Some(found) = rows.place(row).and_then(|place| pour.number(place)) {
            *number = found;
        }
        *number
    }

    fn go_to(&mut self, top: usize, cx: &mut Context<Self>) {
        self.top = self.drawn.as_ref().and_then(|drawn| {
            let top = top.min(drawn.pour.last_top(drawn.count));
            self.anchor(&drawn.pour, top, cx)
        });
        cx.notify();
    }

    fn anchor(&self, pour: &Pour, top: usize, cx: &Context<Self>) -> Option<(Row, usize)> {
        let place = pour.place(top).filter(|_| top > 0)?;
        Some((self.list.read(cx).delegate().row(place)?.clone(), top))
    }

    fn scroll(&mut self, by: Pixels, cx: &mut Context<Self>) {
        self.scrolled += by;
        while self.scrolled.abs() >= TURN {
            let back = self.scrolled > px(0.);
            self.scrolled -= if back { TURN } else { -TURN };
            let Some(drawn) = &mut self.drawn else { return };
            let top = if back {
                drawn.pour.before(drawn.top())
            } else if drawn.end() < drawn.pour.rows() {
                drawn.columns[0].end
            } else {
                self.scrolled = px(0.);
                return;
            };
            drawn.columns = drawn.pour.columns(top, drawn.count);
            self.follows = false;
            self.go_to(top, cx);
        }
    }

    /// Highlight a conversation and bring it into sight.
    fn choose(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.drawn.as_ref().and_then(|drawn| {
            drawn
                .pour
                .place(row.min(drawn.pour.rows().saturating_sub(1)))
        }) else {
            return;
        };
        self.list.update(cx, |list, cx| {
            list.set_selected_index(Some(place), window, cx);
        });
        self.show(row, cx);
    }

    fn show(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(drawn) = &self.drawn {
            let top = drawn.pour.reveal(drawn.top(), drawn.count, row);
            self.go_to(top, cx);
        }
        self.follows = true;
    }

    /// The highlighted conversation, or the first in sight if there is none.
    fn from(&self, cx: &Context<Self>) -> Result<usize, usize> {
        let drawn = self.drawn.as_ref().ok_or(0_usize)?;
        self.lead(cx)
            .and_then(|lead| drawn.pour.number(lead))
            .ok_or_else(|| drawn.top())
    }

    fn up_or_down(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let row = match self.from(cx) {
            Ok(lead) if down => lead + 1,
            Ok(lead) => lead.saturating_sub(1),
            Err(first) => first,
        };
        self.choose(row, window, cx);
    }

    /// The conversation at the same height in the column beside. False if there is none.
    fn sideways(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let lead = match self.from(cx) {
            Ok(lead) => lead,
            Err(first) => {
                self.choose(first, window, cx);
                return true;
            }
        };
        let Some(drawn) = &self.drawn else {
            return false;
        };
        let here = drawn
            .columns
            .iter()
            .position(|column| (column.start..column.end).contains(&lead));
        let Some(here) = here else { return false };
        let column = &drawn.columns[here];
        let beside = if right {
            let last = here + 1 == drawn.columns.len();
            if last && self.beside_message {
                return false;
            }
            drawn.pour.column(column.end)
        } else if column.start == 0 {
            return false;
        } else if let Some(before) = here.checked_sub(1) {
            drawn.pour.column(drawn.columns[before].start)
        } else {
            drawn.pour.column(drawn.pour.before(column.start))
        };
        let Some(beside) = beside else { return false };
        let place = drawn.pour.place(lead).map(Slot::Row);
        let slot = column.slots.iter().position(|slot| Some(*slot) == place);
        let row = beside
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                Slot::Row(place) => Some((index, *place)),
                Slot::Heading(_) => None,
            })
            .take_while(|(index, _)| *index <= slot.unwrap_or(0).max(1))
            .last()
            .and_then(|(_, place)| drawn.pour.number(place));
        self.choose(row.unwrap_or(beside.start), window, cx);
        true
    }

    fn chosen(&self, cx: &Context<Self>) -> Vec<usize> {
        let places = self.list.read(cx).selected_indices(cx);
        self.drawn.as_ref().map_or_else(Vec::new, |drawn| {
            places
                .into_iter()
                .filter_map(|place| drawn.pour.number(place))
                .collect()
        })
    }

    /// The first of these is where the next range starts, and the keyboard goes on from the last.
    fn choose_all(
        &self,
        rows: impl IntoIterator<Item = usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drawn) = &self.drawn else { return };
        let places: Vec<_> = rows
            .into_iter()
            .filter_map(|row| drawn.pour.place(row))
            .collect();
        self.list.update(cx, |list, cx| {
            list.set_selected_indices(places, window, cx);
        });
    }

    /// Choose everything from where the range began to this conversation.
    fn extend(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.chosen(cx);
        let lead = self.from(cx).ok();
        let began = if chosen.first() == lead.as_ref() {
            chosen.last()
        } else {
            chosen.first()
        };
        let began = began.copied().unwrap_or(to);
        if to >= began {
            self.choose_all(began..=to, window, cx);
        } else {
            self.choose_all((to..=began).rev(), window, cx);
        }
        self.show(to, cx);
    }

    fn extend_by_key(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.drawn.as_ref().map_or(0, |drawn| drawn.pour.rows());
        match self.from(cx) {
            Ok(lead) if down && lead + 1 < rows => self.extend(lead + 1, window, cx),
            Ok(lead) if !down && lead > 0 => self.extend(lead - 1, window, cx),
            Ok(_) => {}
            Err(first) => self.choose(first, window, cx),
        }
    }

    /// As in Kit's own list: Ctrl adds or takes away one, Shift chooses up to here.
    fn click(
        &mut self,
        row: usize,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = event.modifiers();
        if keys.shift {
            self.extend(row, window, cx);
        } else if keys.secondary(cx) {
            let mut chosen = self.chosen(cx);
            if let Some(place) = chosen.iter().position(|other| *other == row) {
                chosen.remove(place);
            } else {
                chosen.push(row);
            }
            self.choose_all(chosen, window, cx);
        } else {
            self.choose(row, window, cx);
        }
    }

    fn open_lead(&self, window: &Window, cx: &mut Context<Self>) {
        let rows = self.list.read(cx).delegate();
        let row = self.lead(cx).and_then(|place| rows.row(place)).cloned();
        if let (Some(row), Some(open)) = (row, rows.on_open.clone()) {
            // It is the workspace that opens, and it may ask this list something.
            window.defer(cx, move |window, cx| open(&row, window, cx));
        }
    }

    fn page(
        &self,
        drawn: &Drawn,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen: HashSet<_> = self
            .list
            .read(cx)
            .selected_indices(cx)
            .into_iter()
            .filter_map(|place| drawn.pour.number(place))
            .collect();
        let empty = drawn.count - drawn.columns.len();
        let columns: Vec<_> = drawn
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| self.column(index, column, drawn, &chosen, height, window, cx))
            .collect();
        Self::keys(div(), cx)
            .id("mail-columns")
            .key_context("List")
            .track_focus(&self.list.focus_handle(cx))
            .role(Role::List)
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                let by = event.delta.pixel_delta(TURN / 3.);
                this.scroll(if by.x.abs() > by.y.abs() { by.x } else { by.y }, cx);
            }))
            .children(columns)
            .children((0..empty).map(|_| div().flex_1()))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::horizontal(&self.bar)),
            )
            .into_any_element()
    }

    fn keys(view: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        view.on_action(cx.listener(|this, _: &SelectUp, window, cx| {
            this.up_or_down(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectDown, window, cx| {
            this.up_or_down(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
            this.sideways(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
            if !this.sideways(true, window, cx) {
                cx.propagate();
            }
        }))
        .on_action(cx.listener(|this, _: &ExtendSelectionUp, window, cx| {
            this.extend_by_key(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ExtendSelectionDown, window, cx| {
            this.extend_by_key(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
            let rows = this.drawn.as_ref().map_or(0, |drawn| drawn.pour.rows());
            this.choose_all(0..rows, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Confirm, window, cx| {
            this.open_lead(window, cx);
        }))
    }

    #[expect(clippy::too_many_arguments, reason = "It is a part of `page`.")]
    fn column(
        &self,
        index: usize,
        column: &Column,
        drawn: &Drawn,
        chosen: &HashSet<usize>,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slots: Vec<_> = column
            .slots
            .iter()
            .map(|slot| match slot {
                Slot::Heading(section) => div()
                    .h(height)
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(self.list.read(cx).delegate().heading(*section, cx))
                    .into_any_element(),
                Slot::Row(place) => {
                    let number = drawn.pour.number(*place).unwrap_or(0);
                    let chosen = chosen.contains(&number);
                    self.row(*place, number, chosen, height, window, cx)
                }
            })
            .collect();
        div()
            .id(("mail-column", index))
            .flex_1()
            .min_w_0()
            .h_full()
            .when(index > 0, |view| {
                view.border_l_1().border_color(cx.theme().border)
            })
            .child(self.list.read(cx).delegate().heading(column.section, cx))
            .children(slots)
            .into_any_element()
    }

    fn row(
        &self,
        place: IndexPath,
        number: usize,
        chosen: bool,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = self.list.update(cx, |list, cx| {
            list.delegate_mut().render_item(place, window, cx)
        });
        div()
            .id(("mail-column-row", number))
            .children(item.map(|item| {
                item.h(height)
                    .selected(chosen)
                    .aria_selected(chosen)
                    .aria_position_in_set(number + 1)
            }))
            .on_click(cx.listener(move |this, event, window, cx| {
                this.click(number, event, window, cx);
            }))
            .into_any_element()
    }
}

impl Render for Columns {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // How many columns there are depends on the room they get, which is only known when the
        // window has been laid out.
        let this = cx.entity();
        canvas(
            move |bounds, window, cx| {
                let mut list = this.update(cx, |this, cx| this.draw(bounds, window, cx));
                list.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                list
            },
            |_, mut list, window, cx| list.paint(window, cx),
        )
        .size_full()
    }
}
