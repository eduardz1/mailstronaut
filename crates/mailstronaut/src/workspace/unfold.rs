//! How a conversation gets from one open message to another.
//!
//! The line that was chosen grows into the sheet of its message, the sheet that was open shrinks to a
//! line, and what is around them makes room. Everything is laid out where it belongs from the first
//! frame on, and drawn on its way there from the part of the window that it had. That also covers
//! the way that the page is scrolled for the new message.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Instant};

use gpui::component::ActiveTheme as _;
use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement as _, Pixels, Style, Styled as _, Window, div, fill,
    outline, point, px, relative,
};

use crate::motion::{LONG, between, part, settle};

/// A part of the page of a conversation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Piece {
    Subject,
    /// The line that stands for several messages.
    Folded,
    /// By its number, as a line or as the open sheet.
    Message(i64),
    Answers,
    /// What marks the open message where the conversation is a list beside it.
    Mark,
}

type Places = HashMap<Piece, Bounds<Pixels>>;

#[derive(Default)]
pub(super) struct Unfold {
    /// When it began, and where everything was.
    from: Option<(Instant, Places)>,
    /// Where everything was drawn last.
    drawn: Rc<RefCell<Places>>,
}

impl Unfold {
    /// From the next frame on everything goes from where it was drawn last to its new place.
    pub(super) fn set_out(&mut self) {
        self.from = Some((Instant::now(), self.drawn.take()));
    }

    /// Another conversation is there at once.
    pub(super) fn forget(&mut self) {
        self.from = None;
        self.drawn.take();
    }

    /// Whether anything is on its way. Then the sheets get their edges here, as only a part of
    /// each may be seen.
    pub(super) fn moves(&self) -> bool {
        let from = self.from.as_ref();
        from.is_some_and(|(since, _)| since.elapsed() < LONG)
    }

    /// Draw a part of the page on its way to its place. One that is `new` gets clear there.
    pub(super) fn draw(&self, piece: Piece, new: bool, element: impl IntoElement) -> AnyElement {
        let from = self.from.as_ref().and_then(|(since, places)| {
            let gone = since.elapsed().as_secs_f32() / LONG.as_secs_f32();
            (gone < 1.).then(|| (start(piece, places), settle(gone)))
        });
        let element = match from {
            Some((from, gone)) if new || from.is_none() => {
                let clear = if from.is_some() {
                    0.6f32.mul_add(gone, 0.4)
                } else {
                    // Until then the others can still be where it will stand.
                    part(gone, 0.8, 1.)
                };
                let part = div().w_full().opacity(clear);
                part.child(element).into_any_element()
            }
            _ => element.into_any_element(),
        };
        Piecemeal {
            piece,
            from,
            drawn: self.drawn.clone(),
            element,
        }
        .into_any_element()
    }
}

/// Messages that were one line come out of it.
fn start(piece: Piece, places: &Places) -> Option<Bounds<Pixels>> {
    let place = places.get(&piece);
    let folded = || matches!(piece, Piece::Message(_)).then(|| places.get(&Piece::Folded));
    place.or_else(|| folded().flatten()).copied()
}

/// The part of a place that can be seen, or the edge beyond which it is. A long letter would
/// otherwise cross the page within a frame or two.
fn seen(place: Bounds<Pixels>, page: Bounds<Pixels>) -> Bounds<Pixels> {
    let within = |y: Pixels| y.clamp(page.top(), page.bottom());
    Bounds::from_corners(
        point(place.left(), within(place.top())),
        point(place.right(), within(place.bottom())),
    )
}

struct Piecemeal {
    piece: Piece,
    /// Where it comes from, if it was there before, and how much of the way is done.
    from: Option<(Option<Bounds<Pixels>>, f32)>,
    drawn: Rc<RefCell<Places>>,
    element: AnyElement,
}

impl Element for Piecemeal {
    type RequestLayoutState = ();
    /// Where it is on its way.
    type PrepaintState = Option<Bounds<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let inside = self.element.request_layout(window, cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if self.piece == Piece::Mark {
            style.size.height = relative(1.).into();
        }
        (window.request_layout(style, [inside], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let now = self.from.map(|(from, gone)| {
            window.request_animation_frame();
            let page = window.content_mask().bounds;
            let from = from.unwrap_or(bounds);
            between(seen(from, page), seen(bounds, page), gone)
        });
        let place = now.unwrap_or(bounds);
        self.drawn.borrow_mut().insert(self.piece, place);
        let Some(now) = now else {
            self.element.prepaint(window, cx);
            return None;
        };
        window.with_content_mask(Some(ContentMask { bounds: now }), |window| {
            window.with_element_offset(now.origin - bounds.origin, |window| {
                self.element.prepaint(window, cx);
            });
        });
        Some(now)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        now: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(now) = *now else {
            self.element.paint(window, cx);
            return;
        };
        let sheet = matches!(self.piece, Piece::Message(_)) && now.size.height > px(1.);
        let radius = cx.theme().radius_lg;
        if sheet {
            window.paint_quad(fill(now, cx.theme().background).corner_radii(radius));
        }
        window.with_content_mask(Some(ContentMask { bounds: now }), |window| {
            self.element.paint(window, cx);
        });
        if sheet {
            let edge = outline(now, cx.theme().border, gpui::BorderStyle::Solid);
            window.paint_quad(edge.corner_radii(radius));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn place(top: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(top)), size(px(600.), px(height)))
    }

    #[test]
    fn parts_set_out_from_where_they_were_drawn_last() {
        let mut unfold = Unfold::default();
        unfold
            .drawn
            .borrow_mut()
            .insert(Piece::Message(1), place(10., 48.));
        unfold
            .drawn
            .borrow_mut()
            .insert(Piece::Folded, place(60., 24.));
        unfold.set_out();
        let (_, places) = unfold.from.as_ref().expect("on their way");
        assert_eq!(start(Piece::Message(1), places), Some(place(10., 48.)));
        assert_eq!(
            start(Piece::Message(2), places),
            Some(place(60., 24.)),
            "it was in the line that stood for several"
        );
        assert_eq!(start(Piece::Answers, places), None);
        unfold.forget();
        assert!(unfold.from.is_none());
    }

    #[test]
    fn neighbours_never_lie_on_each_other() {
        let page = place(0., 800.);
        // The first of three was open, and now the last is.
        let before = [place(-900., 2900.), place(2010., 48.), place(2068., 48.)];
        let after = [place(-58., 48.), place(0., 48.), place(58., 4000.)];
        for step in 0_u8..=10 {
            let gone = f32::from(step) / 10.;
            let now: Vec<_> = before
                .iter()
                .zip(after)
                .map(|(from, to)| between(seen(*from, page), seen(to, page), gone))
                .collect();
            for pair in now.windows(2) {
                assert!(pair[0].bottom() <= pair[1].top() + px(0.01), "{now:?}");
            }
        }
    }
}
