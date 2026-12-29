//! How an open message comes and goes.
//!
//! It is a sheet that slides over the list and off it again. The list has its new shape from the
//! first frame on; only the sheet is still on its way. Where one message follows another, all of
//! the one before stays until the page of the next is there, so that nothing is ever half of each.

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::component::ElementExt as _;
use gpui::{
    AnyElement, App, Bounds, Context, Div, Empty, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Styled, Window, div, prelude::FluentBuilder as _, px, relative,
};

use super::{Layout, Opened, ReaderMode, View, Workspace, open::Open};
use crate::{
    mailbox::{Row, Seen},
    motion::{LONG, SHORT, arrive, settle},
};

/// From how far the next message comes to the place of the one before.
const STEP: Pixels = px(28.);

/// What of the open message is seen to come.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Way {
    /// All of it, with its pane.
    Pane,
    /// Its head. The list beside it shows which one it is.
    Head,
    /// It is another message of the same conversation, whose page [`super::unfold`] moves. Where that
    /// is a list beside the letter, the letter comes from below or from above, as in the list.
    Within(Pixels),
    /// The next one or the one before, where the list is out of sight: from below or from above.
    Page(Pixels),
}

/// A message that was closed, and where its pane was.
struct Parting {
    open: Open,
    since: Instant,
    layout: Layout,
    covering: bool,
    pane: Bounds<Pixels>,
}

pub(super) struct Entrance {
    /// The opening that is seen to come, by its number.
    coming: Option<(u64, Way)>,
    /// When anything was last opened.
    opened: Option<Instant>,
    /// The list as it was before there was a message beside it or below it.
    list: Option<Seen>,
    /// The message before the open one, which is seen until the open one can be.
    held: Option<Open>,
    parting: Option<Parting>,
    /// How much of the way the pane still has to go in this frame.
    left: Option<f32>,
    /// Where the open message is in the window.
    pane: Rc<Cell<Bounds<Pixels>>>,
}

impl Entrance {
    pub(super) fn new() -> Self {
        Self {
            coming: None,
            opened: None,
            list: None,
            held: None,
            parting: None,
            left: None,
            pane: Rc::default(),
        }
    }

    /// Whoever goes through messages quickly reads each at once: its text is never still faint
    /// when the next one is asked for.
    fn open(&mut self, opening: u64, way: Way, cx: &App) {
        let now = Instant::now();
        let last = self.opened.replace(now);
        let calm = last.is_none_or(|last| now.duration_since(last) > LONG * 2);
        self.coming = (calm && !cx.reduce_motion()).then_some((opening, way));
        self.parting = None;
    }

    /// All that comes and goes is where it ends. In a window of another shape it would begin anew.
    pub(super) fn end(&mut self) {
        self.coming = None;
        self.parting = None;
    }

    /// Take down how far the pane is, which all of a frame has to agree on.
    pub(super) fn follow(&mut self) {
        let gone = self.opened.map_or(LONG, |opened| opened.elapsed());
        let moving = gone < LONG && matches!(self.coming, Some((_, Way::Pane)));
        self.left = moving.then(|| 1. - settle(gone.as_secs_f32() / LONG.as_secs_f32()));
    }
}

impl Workspace {
    /// How this message comes if it is opened now.
    pub(super) fn way(&self, row: &Row, window: &Window, cx: &Context<Self>) -> Way {
        let Some(open) = &self.open.row else {
            return Way::Pane;
        };
        if open.same_group(row) {
            let later = row.received_at >= open.received_at;
            return Way::Within(if later { STEP } else { -STEP });
        }
        if !self.covers_list(Layout::of(window), cx) {
            return Way::Head;
        }
        let rows = self.list.read(cx).delegate();
        let place = |row| rows.place(row).map(|place| (place.section, place.row));
        // One that has just left the list was before the one that follows it.
        Way::Page(if place(row) >= place(open) {
            STEP
        } else {
            -STEP
        })
    }

    /// The open message has just taken the place of the one that was `left`.
    pub(super) fn enter(&mut self, way: Way, left: Open, window: &Window, cx: &mut Context<Self>) {
        if way == Way::Pane {
            self.entrance.list = Some(Seen::now(self.list.read(cx)));
            self.renew_before(cx);
        }
        self.entrance.open(self.open.generation, way, cx);
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::leave);
        self.entrance.held.get_or_insert(left);
        self.let_go(window, cx);
    }

    /// Stop showing the message before the open one as soon as there is something to show of
    /// this one, which then starts at its beginning.
    pub(super) fn let_go(&mut self, window: &Window, cx: &Context<Self>) {
        if self.html_reader.read(cx).holding() {
            return;
        }
        let Some(before) = self.entrance.held.take() else {
            return;
        };
        let (Some(row), before) = (&self.open.row, before.row) else {
            return;
        };
        if before.is_some_and(|before| before.same_group(row)) {
            if matches!(self.comes(), Some(Way::Within(_))) {
                self.unfold.set_out();
            }
            let place = self.open_place(row.id, Layout::of(window), cx);
            self.page.scroll_to_top_of_item(place);
        } else {
            self.unfold.forget();
            self.page.set_offset(gpui::Point::default());
            self.facts.set_offset(gpui::Point::default());
        }
    }

    /// Draw what is seen of the mail, which can still be the message before the open one.
    pub(super) fn draw_seen<T>(&mut self, draw: impl FnOnce(&Self) -> T) -> T {
        let Some(mut held) = self.entrance.held.take() else {
            return draw(self);
        };
        let drawn = self.as_if(&mut held, draw);
        self.entrance.held = Some(held);
        drawn
    }

    fn comes(&self) -> Option<Way> {
        let (opening, way) = self.entrance.coming?;
        (opening == self.open.generation).then_some(way)
    }

    /// A part of the head of the open message, which comes to its place when the message was
    /// just opened.
    pub(super) fn coming<E: Styled + IntoElement + 'static>(
        &self,
        part: &'static str,
        element: E,
    ) -> AnyElement {
        let from = match self.comes() {
            Some(Way::Head) => px(8.),
            Some(Way::Page(from)) => from,
            Some(Way::Pane | Way::Within(_)) | None => return element.into_any_element(),
        };
        arrive((part, self.open.generation), from, element).into_any_element()
    }

    /// The sheet with the page and what is below it, which come as well when nothing else shows
    /// that it is another. `alone` says that the rest of the conversation is not around it.
    pub(super) fn coming_page<E: Styled + IntoElement + 'static>(
        &self,
        part: &'static str,
        alone: bool,
        element: E,
    ) -> AnyElement {
        match self.comes() {
            Some(Way::Page(_)) => self.coming(part, element),
            Some(Way::Within(from)) if alone => {
                arrive((part, self.open.generation), from, element).into_any_element()
            }
            _ => element.into_any_element(),
        }
    }

    /// Whether the message was just opened and its page is not there yet. An empty sheet which
    /// then grows would push what is below it.
    pub(super) fn before_page(&self, cx: &App) -> bool {
        let opened = self.entrance.opened;
        opened.is_some_and(|opened| opened.elapsed() < LONG * 2)
            && self.open.mode == ReaderMode::Html
            && self.open.body.is_empty()
            && !self.html_reader.read(cx).drawn()
    }

    /// Whether the open message is on its way over the list, which is seen below it.
    pub(super) const fn enters(&self) -> bool {
        self.entrance.left.is_some()
    }

    /// The rows that such a message goes over, where the list has already left it their room.
    pub(super) fn rows_before(&self, cx: &App) -> AnyElement {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::Before);
        let seen = self.entrance.list.as_ref();
        let rows = self.list.read(cx).delegate();
        seen.map_or_else(
            || Empty.into_any_element(),
            |seen| seen.draw(rows, cx).into_any_element(),
        )
    }

    /// The pane of the open message, on its way over the list if there was none before.
    pub(super) fn pane(
        &self,
        layout: Layout,
        covering: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let place = self.entrance.pane.clone();
        let pane = div()
            .size_full()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(self.reader(layout, covering, cx));
        if self.before_page(cx) {
            // For the time when it has waited long enough.
            window.request_animation_frame();
        }
        let Some(left) = self.entrance.left else {
            return pane.into_any_element();
        };
        window.request_animation_frame();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            // The list is drawn below it, and has nothing to do with a click on it.
            .child(away(layout, left, cx).occlude().child(pane))
            .into_any_element()
    }

    /// Keep a message that was closed for as long as its pane is on its way out. `covering` says
    /// whether it had the place of the list.
    pub(super) fn part(&mut self, left: Open, covering: bool, window: &Window, cx: &App) {
        // One that was still waiting for its page has never been seen.
        let open = self.entrance.held.take().unwrap_or(left);
        let pane = self.entrance.pane.take();
        let seen = self.view == View::Mail && open.row.is_some() && pane.size.height > px(0.);
        self.entrance.parting = (seen && !cx.reduce_motion()).then(|| Parting {
            open,
            since: Instant::now(),
            layout: Layout::of(window),
            covering,
            pane,
        });
    }

    /// A message that was closed, as it was, on its way out. The list has its place already.
    pub(super) fn parting(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let mut parting = self.entrance.parting.take()?;
        let gone = parting.since.elapsed();
        if gone >= SHORT {
            return None;
        }
        window.request_animation_frame();
        let gone = (gone.as_secs_f32() / SHORT.as_secs_f32()).powi(2);
        let (layout, covering, pane) = (parting.layout, parting.covering, parting.pane);
        let reader = self.as_if(&mut parting.open, |this| this.reader(layout, covering, cx));
        self.entrance.parting = Some(parting);
        Some(
            div()
                .absolute()
                .left(pane.left())
                .top(pane.top())
                .w(pane.size.width)
                .h(pane.size.height)
                .overflow_hidden()
                .child(away(layout, gone, cx).child(reader)),
        )
    }
}

/// A pane part of the way out of its place, to the end of the window.
fn away(layout: Layout, part: f32, cx: &App) -> Div {
    div()
        .absolute()
        .size_full()
        .map(|pane| {
            if layout.opened == Opened::Below {
                pane.left_0().top(relative(part))
            } else {
                pane.top_0().left(relative(part))
            }
        })
        .shadow(vec![crate::look::edge(cx)])
}
