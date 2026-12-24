//! How an open message comes and goes.
//!
//! It is a sheet that slides over the list and off it again. The list has its new shape from the
//! first frame on and takes the pointer and the keys; only the sheet is still on its way.

use std::time::Instant;

use gpui::base::StyledExt as _;
use gpui::component::{ActiveTheme as _, label::Label};
use gpui::{
    AnyElement, App, Bounds, Context, Corners, Div, IntoElement, ParentElement as _, Pixels, Point,
    Styled, Window, canvas, div, point, px, relative, size,
};

use super::{FACTS, Layout, Opened, Workspace};
use crate::{
    faces,
    mailbox::{Row, Seen},
    motion::{LONG, SHORT, arrive, settle},
};

/// What of the open message is seen to come.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// All of it, with its pane.
    Pane,
    /// Its head. The list beside it shows which one it is.
    Head,
    /// Nothing: it is another message of the same conversation.
    Within,
    /// The next one or the one before, where the list is out of sight: from below or from above.
    Page(Pixels),
}

/// A message that was closed.
struct Parting {
    row: Row,
    since: Instant,
    layout: Layout,
    /// Where its page was in the window, without the facts beside it.
    page: Bounds<Pixels>,
    /// How far it was scrolled.
    scrolled: Pixels,
    /// The sheet of the message, where that has more on it than the letter.
    sheet: Option<Bounds<Pixels>>,
}

pub(super) struct Entrance {
    /// The opening that is seen to come, by its number.
    coming: Option<(u64, Way)>,
    /// When anything was last opened.
    opened: Option<Instant>,
    /// The list as it was before there was a message beside it or below it.
    list: Option<Seen>,
    parting: Option<Parting>,
}

impl Entrance {
    pub(super) const fn new() -> Self {
        Self {
            coming: None,
            opened: None,
            list: None,
            parting: None,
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

    /// How much of the way the pane still has to go.
    fn left(&self) -> Option<f32> {
        let gone = self.opened?.elapsed();
        let moving = gone < LONG && matches!(self.coming, Some((_, Way::Pane)));
        moving.then(|| 1. - settle(gone.as_secs_f32() / LONG.as_secs_f32()))
    }
}

impl Workspace {
    /// This message is about to take the place of the open one, if there is one.
    pub(super) fn enter(&mut self, row: &Row, window: &Window, cx: &mut Context<Self>) {
        let open = self.selected.as_ref();
        let way = if open.is_none() {
            Way::Pane
        } else if open.is_some_and(|open| open.same_group(row)) {
            Way::Within
        } else if self.covers_list(Layout::of(window), cx) {
            let rows = self.list.read(cx).delegate();
            let place = |row| rows.place(row).map(|place| (place.section, place.row));
            // One that has just left the list was before the one that follows it.
            if place(row) >= self.selected.as_ref().and_then(place) {
                Way::Page(px(28.))
            } else {
                Way::Page(px(-28.))
            }
        } else {
            Way::Head
        };
        if way == Way::Pane {
            self.entrance.list = Some(Seen::now(self.list.read(cx)));
        }
        self.entrance.open(self.reading_generation, way, cx);
        // The old page would come once more with the new sheet.
        let turned = matches!(self.comes(), Some(Way::Page(_)));
        self.html_reader.update(cx, |reader, cx| {
            if turned {
                reader.hide(cx);
            } else {
                reader.leave(cx);
            }
        });
    }

    fn comes(&self) -> Option<Way> {
        let (opening, way) = self.entrance.coming?;
        (opening == self.reading_generation).then_some(way)
    }

    /// A part of the head of the open message, which comes to its place when the message was
    /// just opened. Its page is not such a part: the one before stays until this one is drawn.
    pub(super) fn coming<E: Styled + IntoElement + 'static>(
        &self,
        part: &'static str,
        element: E,
    ) -> AnyElement {
        let from = match self.comes() {
            Some(Way::Head) => px(8.),
            Some(Way::Page(from)) => from,
            Some(Way::Pane | Way::Within) | None => return element.into_any_element(),
        };
        arrive((part, self.reading_generation), from, element).into_any_element()
    }

    /// The sheet with the page and what is below it, which come as well when nothing else shows
    /// that it is another.
    pub(super) fn coming_page<E: Styled + IntoElement + 'static>(
        &self,
        part: &'static str,
        element: E,
    ) -> AnyElement {
        match self.comes() {
            Some(Way::Page(_)) => self.coming(part, element),
            _ => element.into_any_element(),
        }
    }

    /// The pane of the open message, on its way over the list if there was none before.
    pub(super) fn pane(
        &self,
        layout: Layout,
        covering: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let pane = self.reader(layout, covering, cx);
        let Some(left) = self.entrance.left() else {
            return pane;
        };
        window.request_animation_frame();
        let list = if covering {
            Some(
                self.message_list(layout, true, window, cx)
                    .into_any_element(),
            )
        } else {
            let seen = self.entrance.list.as_ref();
            seen.map(|seen| {
                seen.draw(self.list.read(cx).delegate(), cx)
                    .into_any_element()
            })
        };
        let place = div().absolute().size_full();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .children(list)
            .child(away(place, layout, left, cx).child(pane))
            .into_any_element()
    }

    /// Remember the open message as it is seen now, because it is about to be closed.
    pub(super) fn part(&mut self, window: &Window, cx: &App) {
        let page = self.page.bounds();
        let seen = self.view == super::View::Mail && page.size.height > px(0.);
        let row = self.selected.clone();
        let row = row.filter(|_| seen && !cx.reduce_motion());
        let layout = Layout::of(window);
        let scrolled = self.page.offset().y;
        self.entrance.parting = row.map(|row| Parting {
            sheet: (!layout.facts)
                .then(|| {
                    self.page
                        .bounds_for_item(self.open_place(row.id, layout, cx))
                })
                .flatten()
                .map(|place| Bounds {
                    origin: place.origin + point(layout.margin(), px(6.) + scrolled),
                    size: place.size - size(layout.margin() * 2., px(12.)),
                }),
            row,
            since: Instant::now(),
            layout,
            page,
            scrolled,
        });
    }

    /// What is still seen of a message that was closed. It is a picture that takes no click:
    /// its subject and its sheet, without what one could press.
    pub(super) fn parting(&self, window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
        let parting = self.entrance.parting.as_ref()?;
        let gone = parting.since.elapsed();
        if gone >= SHORT {
            return None;
        }
        window.request_animation_frame();
        let gone = (gone.as_secs_f32() / SHORT.as_secs_f32()).powi(2);
        let (layout, page) = (parting.layout, parting.page);
        let facts = if layout.facts { FACTS } else { px(0.) };
        let start = page.origin - point(facts, layout.head());
        let sheet = away(div().absolute().size_full(), layout, gone, cx)
            .overflow_hidden()
            .bg(crate::look::sky(cx))
            .children(self.parting_sheet(parting, start, cx))
            .children(self.parting_letter(start, cx))
            .children(self.parting_head(parting, start, cx));
        Some(
            div()
                .absolute()
                .left(start.x)
                .top(start.y)
                .w(page.size.width + facts)
                .h(page.size.height + layout.head())
                .child(sheet),
        )
    }

    /// The sheet and who wrote what is on it, where the pane starts at `start`.
    fn parting_sheet(&self, parting: &Parting, start: Point<Pixels>, cx: &App) -> Option<Div> {
        let sheet = parting.sheet?;
        let sheet = Bounds::new(sheet.origin - start, sheet.size);
        let sender = self.parting_sender(&parting.row).px_6().pt_4();
        Some(at(sheet, cx).child(sender))
    }

    fn parting_sender(&self, row: &Row) -> Div {
        let (name, address) = (&row.sender, row.address.as_deref());
        div()
            .flex()
            .gap_3()
            .child(faces::avatar(Some(&self.faces), name, address, px(38.)))
            .child(Label::new(name.clone()).font_semibold())
    }

    fn parting_letter(&self, start: Point<Pixels>, cx: &App) -> Option<Div> {
        let (letter, place, image) = self.html_reader.read(cx).parting()?;
        let from = place.origin - letter.origin;
        let sheet = Bounds::new(letter.origin - start, letter.size);
        let picture = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let place = Bounds::new(bounds.origin + from, place.size);
                _ = window.paint_image(place, place, Corners::default(), image, 0, false);
            },
        );
        Some(at(sheet, cx).child(picture.size_full()))
    }

    /// The subject, and who wrote the message if that is not on its sheet.
    fn parting_head(&self, parting: &Parting, start: Point<Pixels>, cx: &App) -> Option<Div> {
        let subject = div()
            .text_color(cx.theme().foreground)
            .child(super::reader::subject(&parting.row.subject));
        let head = div().absolute().top(parting.layout.head());
        if parting.layout.facts {
            let subject = subject.text_size(px(18.)).line_height(px(24.));
            let sender = self.parting_sender(&parting.row);
            let head = head.left_0().w(FACTS).px_4().pt_2();
            return Some(head.flex().flex_col().gap_3().child(subject).child(sender));
        }
        let sheet = parting.sheet?;
        let subject = subject.text_size(px(22.)).line_height(px(28.));
        // As far in as the page has it, and scrolled away with it.
        let left = sheet.left() - start.x - parting.layout.margin() + px(32.);
        let head = head.left(left).mt(parting.scrolled).pt_5();
        Some(head.child(subject))
    }
}

fn at(place: Bounds<Pixels>, cx: &App) -> Div {
    div()
        .absolute()
        .left(place.left())
        .top(place.top())
        .w(place.size.width)
        .h(place.size.height)
        .overflow_hidden()
        .rounded(cx.theme().radius_lg)
        .bg(cx.theme().background)
}

/// Part of the way out of its place, to the end of the window.
fn away(pane: Div, layout: Layout, part: f32, cx: &App) -> Div {
    let pane = if layout.opened == Opened::Below {
        pane.left_0().top(relative(part))
    } else {
        pane.top_0().left(relative(part))
    };
    pane.shadow(vec![crate::look::edge(cx)])
}
